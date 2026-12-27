use super::*;
use crate::storage::Readers;
use std::{fs, path::PathBuf};

fn fixture() -> Result<(PathBuf, Disk, u64)> {
    let dir = PathBuf::from(".artifacts/test").join(format!(
        "history-{}-{:?}-{}",
        std::process::id(),
        std::thread::current().id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir)?;
    let cache = Arc::new(Cache::new(Default::default())?);
    let disk = Disk::create_local(&dir.join("10000001"), None, &cache, &mut [])?;
    let end = (PER_VERSION + BATCH + 4) * SIZE + 7;
    disk.prepare(
        64,
        None,
        |out| out.write_all(&vec![5; end - 64]),
        &[0; 64],
        &Patches::new(),
        Readers::All,
    )?;
    disk.finish()?;
    Ok((dir, disk, end as u64))
}

fn patch(disk: &Disk, end: u64, changes: &Patches) -> Result<()> {
    disk.prepare(end, None, |_| Ok(()), &[0; 64], changes, Readers::All)
}

#[test]
fn migration_retries_without_losing_preimages_or_writing_the_log() -> Result<()> {
    let (dir, mut disk, end) = fixture()?;
    let limit = PER_VERSION * SIZE;
    let old = disk.snapshot(end)?;
    patch(&disk, end, &Patches::from([(64, vec![7; limit - 64])]))?;
    disk.finish()?;
    assert_eq!(
        disk.cache.history_pages.load(Ordering::Relaxed),
        PER_VERSION
    );
    let before = [disk.len()?, disk.undo.len()?, disk.marker.len()?];
    let changes = Patches::from([
        (limit as u64 - 2, vec![9; SIZE * BATCH + 2]),
        (end - 7, vec![8]),
        (end - 1, vec![6]),
    ]);
    let path = disk.path.clone();
    disk.path = dir.join("absent").join("10000001");
    let err = patch(&disk, end, &changes).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
    disk.path = path;
    assert_eq!(before, [disk.len()?, disk.undo.len()?, disk.marker.len()?]);
    let mut tail = [0; 7];
    disk.read_at(end - 7, &mut tail)?;
    assert_eq!(tail, [5; 7]);
    assert_eq!(disk.pin(&old, PAGE)?.0[0], 5);
    assert_eq!(
        disk.cache.history_pages.load(Ordering::Relaxed),
        PER_VERSION
    );
    patch(&disk, end, &changes)?;
    disk.finish()?;
    assert_eq!(disk.cache.history_pages.load(Ordering::Relaxed), 0);
    let length = || -> Result<u64> {
        old.saved_pages()?
            .unwrap()
            .archive
            .as_ref()
            .unwrap()
            .file
            .len()
    };
    let saved = (PER_VERSION + BATCH + 1) as u64 * PAGE;
    assert_eq!(length()?, saved);
    let (last, i) = disk.pin(&old, end - 1)?;
    assert_eq!((last.as_ref(), i), ([5; 7].as_slice(), 6));
    let next = disk.snapshot(end)?;
    disk.read(&next, end - 7, &mut tail)?;
    assert_eq!(tail, [8, 5, 5, 5, 5, 5, 6]);
    // Read near the front, then append. Windows seek_read moves the cursor.
    assert_eq!(disk.pin(&old, PAGE)?.0[0], 5);
    let more = Patches::from([(PAGE, vec![1]), (end - PAGE, vec![2]), (end - 1, vec![3])]);
    patch(&disk, end, &more)?;
    assert_eq!(length()?, saved + PAGE);
    disk.abort_prepare(end, true)?;
    patch(&disk, end, &more)?;
    disk.finish()?;
    assert_eq!(length()?, saved + PAGE);
    disk.read(&next, end - 7, &mut tail)?;
    assert_eq!(tail, [8, 5, 5, 5, 5, 5, 6]);
    assert_eq!(disk.pin(&next, PAGE)?.0[0], 7);
    let mut original = vec![0; end as usize - 64];
    disk.read(&old, 64, &mut original)?;
    assert!(original.iter().all(|&b| b == 5));
    drop((old, next));
    assert_eq!(disk.cache.history_pages.load(Ordering::Relaxed), 0);
    drop(disk);
    fs::remove_dir_all(dir)
}

#[test]
fn reservations_are_shared_across_tables_and_released_by_drop() -> Result<()> {
    let (dir, disk, end) = fixture()?;
    let cache = &disk.cache;
    let other = Disk::create_local(&dir.join("10000002"), None, cache, &mut [])?;
    let changes = Patches::from([(64, vec![1; PER_VERSION * SIZE - 64])]);
    let mut held = Vec::new();
    for _ in 0..PER_ENGINE / PER_VERSION {
        let mut pages = Pages::default();
        pages.preserve(&disk, end, &changes)?;
        assert!(pages.archive.is_none());
        held.push(pages);
    }
    let mut extra = Pages::default();
    let single = Patches::from([(0, vec![1])]);
    extra.preserve(&other, 64, &single)?;
    assert_eq!(extra.archive.as_ref().unwrap().file.len()?, PAGE);
    assert_eq!(cache.history_pages.load(Ordering::Relaxed), PER_ENGINE);
    held.clear();
    assert_eq!(cache.history_pages.load(Ordering::Relaxed), 0);
    let mut latest = Pages::default();
    latest.preserve(&other, 64, &single)?;
    assert!(latest.archive.is_none());
    assert_eq!(cache.history_pages.load(Ordering::Relaxed), 1);
    assert_eq!(extra.get(0, 64)?, latest.get(0, 64)?);
    drop((latest, extra, other));
    assert_eq!(cache.history_pages.load(Ordering::Relaxed), 0);
    drop(disk);
    fs::remove_dir_all(dir)
}
