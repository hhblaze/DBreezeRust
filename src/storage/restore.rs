//! Validate the committed image without opening a normal table. Such an
//! open could create missing companions or apply rollback to a bad donor.
use super::{Disk, Handle, Path, Result, check, companion, invalid, pointer, registered::existing};
use std::collections::HashSet;
mod publication;

fn matches_path(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    if let (Some(a), Some(b)) = (left.to_str(), right.to_str()) {
        return crate::casing::ordinal_ignore_case(a, b);
    }
    left == right
}

pub(crate) fn same_folder(first: &Path, second: &Path) -> Result<bool> {
    if matches_path(first, second) {
        return Ok(true);
    }
    #[cfg(windows)]
    if let Some(id) = super::registered::identity(first)? {
        return Ok(super::registered::identity(second)? == Some(id));
    }
    Ok(false)
}

pub(crate) fn check_restore_paths(source: &Path, destination: &Path) -> Result<()> {
    let members = |path: &Path| ["", ".rol", ".rhp"].map(|suffix| companion(path, suffix));
    let source = members(&std::path::absolute(source)?);
    let destination = members(&std::path::absolute(destination)?);
    let conflict = || std::io::Error::from(crate::utils::FieldError::Argument);
    // Include absent files. The destination may be created by this call.
    if source
        .iter()
        .any(|a| destination.iter().any(|b| matches_path(a, b)))
    {
        return Err(conflict());
    }
    #[cfg(windows)]
    {
        use super::registered::identity;
        let mut ids = [None; 3];
        for (slot, path) in ids.iter_mut().zip(&destination) {
            *slot = identity(path)?;
        }
        if ids.iter().any(Option::is_some) {
            for path in &source {
                if let Some(id) = identity(path)?
                    && ids.contains(&Some(id))
                {
                    return Err(conflict());
                }
            }
        }
    }
    Ok(())
}

pub(crate) struct RestoreSource {
    data: Handle,
    undo: Option<Handle>,
    marker: Option<Handle>,
}

impl RestoreSource {
    pub(crate) fn open(path: &Path, registered: bool, expected: &[u8]) -> Result<Self> {
        if registered {
            let [data, undo, marker] = super::registered::existing_set(path, expected)?;
            return Ok(Self {
                data,
                undo: Some(undo),
                marker: Some(marker),
            });
        }
        let optional = |suffix| match existing(&companion(path, suffix)) {
            Ok(f) => Ok(Some(Handle::Local(f))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        };
        Ok(Self {
            data: Handle::Local(existing(path)?),
            undo: optional(".rol")?,
            marker: optional(".rhp")?,
        })
    }

    pub(crate) fn prepare(
        self,
        internal_path: Option<&Path>,
        backup: Option<&super::Backup>,
        cache: &std::sync::Arc<crate::cache::Cache>,
    ) -> Result<Self> {
        let mut image = Image::new(&self.data, self.undo.as_ref(), self.marker.as_ref())?;
        image.validate()?;
        let Some(path) = internal_path.filter(|_| !image.records.is_empty()) else {
            return Ok(self);
        };
        // Opening an internal donor in DBreeze completes recovery before the
        // move. Otherwise an interrupted cleanup could leave an active .rhp
        // beside an absent data file and replay a root into an empty table.
        // Keep the validated handles locked and leave external donors untouched.
        let mut records = image.records;
        records.sort_unstable_by_key(|r| r.0);
        let undo = self
            .undo
            .ok_or_else(|| invalid("missing source rollback"))?;
        let marker = self
            .marker
            .ok_or_else(|| invalid("missing source marker"))?;
        let disk = Disk::from_handles([self.data, undo, marker], path, backup, cache)?;
        disk.apply_undo(records)?;
        disk.finish()?;
        Ok(Self {
            data: disk.data,
            undo: Some(disk.undo),
            marker: Some(disk.marker),
        })
    }
}

impl Disk {
    pub(crate) fn check_rename_root(&self, replacing: bool) -> Result<()> {
        let _guard = self.io.write().map_err(|_| invalid("disk lock poisoned"))?;
        Image::new(&self.data, Some(&self.undo), Some(&self.marker))?.root(replacing)?;
        Ok(())
    }

    pub(crate) fn validate_restore(&self) -> Result<()> {
        let _guard = self.io.write().map_err(|_| invalid("disk lock poisoned"))?;
        Image::new(&self.data, Some(&self.undo), Some(&self.marker))?.validate()
    }
}

struct Image<'a> {
    data: &'a Handle,
    length: u64,
    undo: Option<&'a Handle>,
    records: Vec<(u64, u64, u64)>,
    overlapping: bool,
    small: Vec<u8>,
}

impl<'a> Image<'a> {
    fn new(data: &'a Handle, undo: Option<&'a Handle>, marker: Option<&Handle>) -> Result<Self> {
        Self::with_width(data, undo, marker, 5)
    }

    fn with_width(
        data: &'a Handle,
        undo: Option<&'a Handle>,
        marker: Option<&Handle>,
        width: usize,
    ) -> Result<Self> {
        let length = data.len()?;
        check(length >= 64, "truncated source root")?;
        let mut records = Vec::new();
        if let Some(marker) = marker {
            let n = marker.len()?;
            if n != 0 {
                check(n == 8, "invalid source rollback marker")?;
                let mut bytes = [0; 8];
                marker.read_at(0, &mut bytes)?;
                let end = u64::from_be_bytes(bytes) ^ (1 << 63);
                if end != 0 {
                    records = undo
                        .ok_or_else(|| invalid("missing source rollback"))?
                        .rollback_records(length, end, width)?;
                }
            }
        }
        // Most logs contain disjoint ranges. Overlapping legacy ranges
        // must be applied in reverse log order, even after sorting.
        records.sort_unstable_by_key(|r| r.1);
        let overlapping = records.windows(2).any(|p| p[0].1 + p[0].2 > p[1].1);
        if overlapping {
            records.sort_unstable_by_key(|r| r.0);
        }
        Ok(Self {
            data,
            length,
            undo,
            records,
            overlapping,
            small: Vec::new(),
        })
    }

    fn read(&self, at: u64, bytes: &mut [u8]) -> Result<()> {
        let end = at + bytes.len() as u64;
        check(end <= self.length, "truncated restore source")?;
        if !self.small.is_empty() {
            bytes.copy_from_slice(&self.small[at as usize..end as usize]);
            return Ok(());
        }
        self.data.read_at(at, bytes)?;
        let Some(undo) = self.undo.filter(|_| !self.records.is_empty()) else {
            return Ok(());
        };
        let ranges = if self.overlapping {
            &self.records[..]
        } else {
            let i = self.records.partition_point(|r| r.1 + r.2 <= at);
            let j = self.records.partition_point(|r| r.1 < end);
            &self.records[i..j]
        };
        for &(offset, start, size) in ranges.iter().rev() {
            let left = at.max(start);
            let right = end.min(start + size);
            if left < right {
                undo.read_at(
                    offset + (left - start),
                    &mut bytes[(left - at) as usize..(right - at) as usize],
                )?;
            }
        }
        Ok(())
    }

    fn root(&self, replacing: bool) -> Result<(u64, u64)> {
        let mut root = [0; 64];
        self.read(0, &mut root)?;
        if root == [0; 64] {
            return if replacing {
                Err(crate::utils::FieldError::InvalidOperation.into())
            } else {
                Ok((0, 0))
            };
        }
        check(
            root[0] <= 1 && root[1] == 1 && &root[15..33] == b"dbreeze.tiesky.com",
            "unrecognized source root",
        )?;
        let first = pointer(&root[2..7]);
        let count = pointer(&root[7..15]);
        check(
            if first == 0 {
                count == 0
            } else {
                (64..=self.length - 7).contains(&first)
            },
            "incomplete first node",
        )?;
        Ok((first, count))
    }

    // Validate the reachable tree iteratively. Do not retain an index of
    // every key, read payloads individually or recurse down long prefixes.
    fn validate(&mut self) -> Result<()> {
        let (first, expected) = self.root(false)?;
        if first == 0 {
            return Ok(());
        }
        if self.length <= 1024 * 1024 {
            let mut image = vec![0; self.length as usize];
            self.read(0, &mut image)?;
            self.small = image;
        }
        let mut seen = HashSet::new();
        let mut pending = vec![(first, 0usize, 0u8)];
        let mut path = Vec::with_capacity(32);
        let mut node = [0; 5 + 256 * 7];
        let mut count = 0;
        while let Some((at, depth, label)) = pending.pop() {
            check(
                at >= 64 && depth <= u16::MAX as usize && seen.insert(at),
                "invalid or repeated restore node",
            )?;
            if depth != 0 {
                path.truncate(depth - 1);
                path.push(label);
            }
            self.read(at, &mut node[..2])?;
            let n = pointer(&node[..2]) as usize;
            check(
                (5..=node.len()).contains(&n) && (n - 5).is_multiple_of(7),
                "invalid source node size",
            )?;
            self.read(at + 2, &mut node[..n])?;
            let own = pointer(&node[..5]);
            if own != 0 {
                self.record(own, &path, true)?;
                count += 1;
            }
            let mut last = None;
            for edge in node[5..n].as_chunks::<7>().0 {
                let child = pointer(&edge[2..]);
                if child == 0 {
                    continue;
                }
                check(
                    last.is_none_or(|prev| prev < edge[0]) && edge[1] <= 1,
                    "invalid source branch",
                )?;
                last = Some(edge[0]);
                if edge[1] == 0 {
                    pending.push((child, depth + 1, edge[0]));
                } else {
                    path.push(edge[0]);
                    self.record(child, &path, false)?;
                    path.pop();
                    count += 1;
                }
            }
        }
        check(count == expected, "source row count mismatch")
    }

    fn record(&self, at: u64, prefix: &[u8], exact: bool) -> Result<()> {
        check(at >= 64, "source record inside root")?;
        let mut header = [0; 11];
        self.read(at, &mut header[..7])?;
        check(header[0] <= 1, "invalid source record protocol")?;
        let key = pointer(&header[1..3]);
        let value = if header[3] < 128 {
            pointer(&header[3..7])
        } else {
            0
        };
        let start = if header[0] == 1 {
            self.read(at + 7, &mut header[7..])?;
            let reserved = pointer(&header[7..]);
            check(
                reserved >= value && at + 11 + key + reserved <= self.length,
                "invalid source reservation",
            )?;
            at + 11
        } else {
            at + 7
        };
        check(
            start + key + value <= self.length
                && key >= prefix.len() as u64
                && (!exact || key == prefix.len() as u64),
            "incomplete or misplaced source record",
        )?;
        let mut bytes = [0; 128];
        let mut position = start;
        for chunk in prefix.chunks(bytes.len()) {
            self.read(position, &mut bytes[..chunk.len()])?;
            check(
                &bytes[..chunk.len()] == chunk,
                "key does not match source branch",
            )?;
            position += chunk.len() as u64;
        }
        Ok(())
    }
}
