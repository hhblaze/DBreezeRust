//! Read-only Win64 views of exclusively opened local files. The view and
//! every copy from it are scoped to Disk::io. A writer unmaps it before
//! changing even the length of the file. No mapped pointer escapes a read.
use super::{Disk, Handle, Views};
use crate::cache::Cache;
use std::{
    ffi::c_void,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    ptr,
    sync::{Arc, atomic::Ordering},
};

// Virtual address limits from DBreeze.Net8 CommittedMappedReadBudgetRegistry.
const TABLE_LIMIT: u64 = 64 << 30;
const ENGINE_LIMIT: u64 = 256 << 30;
const PAGE_READONLY: u32 = 2;
const FILE_MAP_READ: u32 = 4;

#[expect(unsafe_code, reason = "Win32 memoryapi.h and processthreadsapi.h ABI")]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileMappingW(
        file: RawHandle,
        security: *const c_void,
        protection: u32,
        high: u32,
        low: u32,
        name: *const u16,
    ) -> RawHandle;
    fn MapViewOfFile(
        mapping: RawHandle,
        access: u32,
        high: u32,
        low: u32,
        size: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(base: *const c_void) -> i32;
    fn GetCurrentProcess() -> RawHandle;
    fn ReadProcessMemory(
        process: RawHandle,
        address: *const c_void,
        dst: *mut c_void,
        len: usize,
        copied: *mut usize,
    ) -> i32;
}

struct Budget {
    cache: Arc<Cache>,
    bytes: u64,
}

impl Budget {
    fn reserve(cache: &Arc<Cache>, bytes: u64) -> Option<Self> {
        if !(1..=TABLE_LIMIT).contains(&bytes) {
            return None;
        }
        let mut used = cache.mapped.load(Ordering::Relaxed);
        while used <= ENGINE_LIMIT - bytes {
            match cache.mapped.compare_exchange_weak(
                used,
                used + bytes,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return Some(Self {
                        cache: cache.clone(),
                        bytes,
                    });
                }
                Err(actual) => used = actual,
            }
        }
        None
    }
}

impl Drop for Budget {
    fn drop(&mut self) {
        self.cache.mapped.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

pub(super) struct View {
    base: usize,
    budget: Budget,
}

impl View {
    fn open(disk: &Disk, len: u64) -> Option<Self> {
        let Handle::Local(file) = &disk.data else {
            return None;
        };
        let budget = Budget::reserve(&disk.cache, len)?;
        if file.metadata().ok()?.len() != len {
            return None;
        }
        // SAFETY: the live exclusive handle is locked against mutations.
        // Maximum size zero uses the file's actual size and cannot grow it.
        // Mapping and view are unnamed and read-only. OwnedHandle closes the
        // newly returned handle once. The view retains its own reference.
        #[expect(unsafe_code, reason = "create an owned read-only file view")]
        let ptr = unsafe {
            let raw = CreateFileMappingW(
                file.as_raw_handle(),
                ptr::null(),
                PAGE_READONLY,
                0,
                0,
                ptr::null(),
            );
            if raw.is_null() {
                return None;
            }
            let mapping = OwnedHandle::from_raw_handle(raw);
            MapViewOfFile(mapping.as_raw_handle(), FILE_MAP_READ, 0, 0, len as usize)
        };
        if ptr.is_null() {
            return None;
        }
        Some(Self {
            base: ptr.expose_provenance(),
            budget,
        })
    }

    fn copy(&self, off: u64, dst: &mut [u8]) -> bool {
        if off > self.budget.bytes || dst.len() as u64 > self.budget.bytes - off {
            return false;
        }
        // Use the OS copy for the current process only. Avoid dereferencing
        // file-backed memory in Rust on a failed page-in. An unsuccessful
        // or partial copy falls back to a normal positioned file read.
        let mut copied = 0;
        // SAFETY: the checked source range belongs to this live mapping,
        // dst is exclusive and sized, and the pseudo-handle is never closed.
        #[expect(unsafe_code, reason = "copy a checked range of our own mapping")]
        let ok = unsafe {
            ReadProcessMemory(
                GetCurrentProcess(),
                ptr::with_exposed_provenance(self.base + off as usize),
                dst.as_mut_ptr().cast(),
                dst.len(),
                &mut copied,
            )
        };
        ok != 0 && copied == dst.len()
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: this is the exact base returned by MapViewOfFile. No
        // reader can still hold a reference when this unique owner drops.
        #[expect(unsafe_code, reason = "release the owned view exactly once")]
        unsafe {
            UnmapViewOfFile(ptr::with_exposed_provenance(self.base));
        }
    }
}

impl Views {
    pub(super) fn mapped_read(&self, disk: &Disk, end: u64, start: u64, dst: &mut [u8]) -> bool {
        self.staged.is_none()
            && self
                .mapping
                .get_or_init(|| View::open(disk, end))
                .as_ref()
                .is_some_and(|view| view.copy(start, dst))
    }
}

impl Disk {
    pub(crate) fn cached_reads(&self) -> bool {
        self.cache.pages_enabled() && !self.is_remote()
    }

    pub(crate) fn scan_window(&self, version: &super::Snapshot) -> usize {
        version.end.min(64 * 1024) as usize
    }

    // A point lookup into a large file rarely hits a cached page. Read a
    // small window starting at the record, even if it straddles two pages.
    // A historical version with any frozen pages uses the page path.
    pub(crate) fn preview(&self, version: &super::Snapshot, pos: u64, buf: &mut [u8]) -> usize {
        if !self.cache.prefer_preview(version.end) {
            return 0;
        }
        self.read_window(version, pos, buf)
    }

    pub(crate) fn read_window(&self, version: &super::Snapshot, pos: u64, buf: &mut [u8]) -> usize {
        if pos >= version.end {
            return 0;
        }
        let Ok(views) = self.io.read() else { return 0 };
        let n = buf.len().min((version.end - pos) as usize);
        if version.frozen.get().is_none()
            && views.mapped_read(self, version.end, pos, &mut buf[..n])
        {
            n
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Result,
        storage::{Patches, Readers, spill::CHUNK, stream::Stream},
    };

    #[test]
    fn virtual_address_budget_is_shared_and_released() -> Result<()> {
        let cache = Arc::new(Cache::new(Default::default())?);
        assert!(Budget::reserve(&cache, 0).is_none());
        assert!(Budget::reserve(&cache, TABLE_LIMIT + 1).is_none());
        let reservations: Vec<_> = (0..ENGINE_LIMIT / TABLE_LIMIT)
            .map(|_| Budget::reserve(&cache, TABLE_LIMIT).unwrap())
            .collect();
        assert!(Budget::reserve(&cache, 1).is_none());
        drop(reservations);
        assert_eq!(cache.mapped.load(Ordering::Relaxed), 0);
        Ok(())
    }

    #[test]
    fn mapped_pages_respect_snapshot_end_rollback_and_writes() -> Result<()> {
        let folder = std::path::Path::new(".artifacts/test").join(format!(
            "mapped-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&folder)?;
        let cache = Arc::new(Cache::new(Default::default())?);
        {
            let disk = Arc::new(Disk::create_local(
                &folder.join("10000001"),
                None,
                &cache,
                &mut [],
            )?);
            disk.prepare(
                64,
                None,
                |out| out.write_all(&[5; 8192]),
                &[0; 64],
                &Patches::new(),
                Readers::All,
            )?;
            disk.finish()?;
            let end = disk.len()?;
            let old = disk.snapshot(end)?;
            assert_eq!(disk.pin(&old, 4096)?.0[0], 5);
            assert_eq!(cache.mapped.load(Ordering::Relaxed), end);
            {
                let guard = disk.io.read().unwrap();
                let view = guard.mapping.get().unwrap().as_ref().unwrap();
                let mut output = [0; 2];
                assert!(view.copy(end - 2, &mut output));
                assert_eq!(output, [5, 5]);
                assert!(!view.copy(end - 1, &mut output));
                assert!(!view.copy(u64::MAX, &mut output));
            }
            {
                let mut stream = Stream::new(&disk);
                stream.push(&disk, end, &vec![7; CHUNK])?;
                assert_eq!(cache.mapped.load(Ordering::Relaxed), 0);
                assert!(disk.pin(&old, end).is_err());
                assert_eq!(disk.pin(&old, end - 1)?.0.last(), Some(&5));
                assert_eq!(cache.mapped.load(Ordering::Relaxed), 0);
            }
            assert_eq!(disk.len()?, end);
            let _ = disk.pin(&old, 100)?;
            assert_eq!(cache.mapped.load(Ordering::Relaxed), end);
            disk.prepare(
                end,
                None,
                |_| Ok(()),
                &[0; 64],
                &Patches::from([(4096, vec![8])]),
                Readers::All,
            )?;
            disk.finish()?;
            assert_eq!(cache.mapped.load(Ordering::Relaxed), 0);
            let fresh = disk.snapshot(end)?;
            assert_eq!(disk.pin(&fresh, 4096)?.0[0], 8);
            assert_eq!(disk.pin(&old, 4096)?.0[0], 5);
        }
        assert_eq!(cache.mapped.load(Ordering::Relaxed), 0);
        std::fs::remove_dir_all(folder)
    }
}
