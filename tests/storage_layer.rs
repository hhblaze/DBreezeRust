use dbreeze::{
    Configuration, Result,
    remote::{Communicator, Remote, RemoteConnection, RemoteTablesHandler},
    storage::{
        Net8StorageLayer, Net8StorageOffset, Storage, StorageBuffer, StorageLayer, TrieSettings,
    },
    utils::FieldError,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

fn root() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    PathBuf::from(".artifacts/test").join(format!(
        "storage-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ))
}
fn file(path: &Path, width: u16) -> Result<StorageLayer> {
    StorageLayer::new(
        path,
        TrieSettings {
            pointer_length: width,
        },
        Configuration {
            folder: Some(path.parent().unwrap().into()),
            ..Default::default()
        },
    )
}

#[test]
fn overlapping_random_writes_preserve_first_preimage_across_flushes() -> Result<()> {
    for memory in [true, false] {
        let path = root().join("10000001");
        let mut s = if memory {
            StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?
        } else {
            file(&path, 5)?
        };
        let original: Vec<u8> = (0..=255).cycle().take(4096).collect();
        s.table_write_to_the_end(&original)?;
        s.commit()?;
        let mut edited = original.clone();
        for i in 0..1651usize {
            let offset = (i * 313) % 4000;
            let data = vec![i as u8; 1 + i % 95];
            edited[offset..offset + data.len()].copy_from_slice(&data);
            s.table_write_by_offset(64 + offset, &data)?;
            if i % 127 == 0 {
                assert_eq!(s.table_read(false, 64, 4097)?, edited);
                assert_eq!(s.table_read(true, 64, 4097)?, original);
            }
        }
        s.transactional_commit()?;
        assert_eq!(s.table_read(false, 64, 4096)?, edited);
        assert_eq!(s.table_read(true, 64, 4096)?, original);
        assert!(s.table_write_by_offset(0, &[1]).is_err());
        s.transactional_rollback()?;
        assert_eq!(s.table_read(false, 64, 4096)?, original);
        s.table_write_by_offset(70, &[99])?;
        s.commit()?;
        assert_eq!(s.table_read(true, 70, 1)?, [99]);
    }
    Ok(())
}

#[test]
fn split_ranges_survive_promotion_flush_and_reuse() -> Result<()> {
    for memory in [true, false] {
        let path = root().join("10000001");
        let mut layer = if memory {
            StorageLayer::new("memory", TrieSettings::default(), Configuration::default())?
        } else {
            file(&path, 5)?
        };
        let original: Vec<u8> = (0..=255).cycle().take(4096).collect();
        layer.table_write_to_the_end(&original)?;
        layer.commit()?;
        for rollback in [true, false] {
            let mut expected = vec![3; original.len()];
            layer.table_write_by_offset(64, &expected)?;
            // Each one-byte replacement splits a distinct part of the original
            // write into three. 500 edits produce 1,001 disjoint ranges.
            for i in 0..500usize {
                let pos = 1 + (i * 197 % 500) * 8;
                let data = [i as u8];
                layer.table_write_by_offset(64 + pos, &data)?;
                expected[pos] = data[0];
                if matches!(i, 254 | 255 | 256 | 498 | 499) {
                    assert_eq!(layer.table_read(false, 64, expected.len())?, expected);
                    assert_eq!(layer.table_read(true, 64, original.len())?, original);
                }
            }
            // Cross a previously split region with a fresh pending patch.
            expected[18..112].fill(42);
            layer.table_write_by_offset(82, &[42; 94])?;
            assert_eq!(layer.table_read(false, 81, 96)?, expected[17..113]);
            assert_eq!(layer.table_read(true, 81, 96)?, original[17..113]);
            layer.transactional_commit()?;
            assert_eq!(layer.table_read(true, 64, original.len())?, original);
            assert_eq!(layer.table_read(false, 64, expected.len())?, expected);
            if rollback {
                layer.transactional_rollback()?;
                assert_eq!(layer.table_read(false, 64, original.len())?, original);
            } else {
                layer.transactional_commit_is_finished()?;
                assert_eq!(layer.table_read(true, 64, expected.len())?, expected);
            }
        }
        layer.table_write_by_offset(68, &[77])?;
        layer.commit()?;
        assert_eq!(layer.table_read(true, 68, 1)?, [77]);
    }
    Ok(())
}

#[test]
fn variable_width_undo_and_corrupt_marker() -> Result<()> {
    for width in 1..=8 {
        let path = root().join("table.v1");
        {
            let mut s = file(&path, width)?;
            let ptr = s.table_write_to_the_end(b"base")?;
            assert_eq!(ptr.len(), width as usize);
            s.commit()?;
            s.table_write_by_offset(&ptr, b"next")?;
            s.transactional_commit()?;
        }
        assert!(path.with_file_name("table.v1.rol").is_file());
        assert_eq!(file(&path, width)?.table_read(true, 64, 4)?, b"base");
    }
    let path = root().join("100");
    drop(file(&path, 8)?);
    let mut undo = vec![1];
    undo.extend_from_slice(&u64::MAX.to_be_bytes());
    undo.extend_from_slice(&1u32.to_be_bytes());
    undo.push(7);
    fs::write(path.with_extension("rol"), &undo)?;
    let marker = ((undo.len() as u64) ^ (1 << 63)).to_be_bytes();
    fs::write(path.with_extension("rhp"), marker)?;
    assert!(file(&path, 8).is_err());
    assert_eq!(fs::read(path)?, [0; 64]);
    Ok(())
}

#[test]
fn bounds_sequential_boundary_and_empty_writes() -> Result<()> {
    let path = root().join("100");
    assert!(file(&path, 0).is_err());
    assert!(file(&path, 9).is_err());
    assert!(!path.exists());
    let mut short = file(&path, 1)?;
    short.table_write_to_the_end(&[3; 192])?;
    assert!(short.table_write_to_the_end(&[4]).is_err());
    assert_eq!(short.table_read(false, 255, 1)?, [3]);
    assert!(short.table_write_by_offset(63, &[1, 2]).is_err());
    assert!(short.table_write_by_offset(0, &[]).is_err());
    assert!(short.table_read(false, -1, 1).is_err());
    assert!(short.table_read(true, &[0; 9], 0).is_err());
    assert!(short.table_read(true, usize::MAX, 0).is_err());
    assert!(short.table_write_by_offset(256, &[1]).is_err());
    short.recreate_files()?;
    assert_eq!(short.length(), 64);
    assert!(short.table_read(false, 64, 8)?.is_empty());
    short.table_dispose();
    let mut large = file(&path, 5)?;
    large.table_write_to_the_end(&[9; 4])?;
    large.table_write_to_the_end(&vec![1; 1024 * 1024 + 1])?;
    assert_eq!(large.table_read(false, 63, 7)?, [0, 9, 9, 9, 9, 1, 1]);
    assert_eq!(large.table_read(true, 63, 7)?, [0]);
    large.commit()?;
    assert_eq!(large.length(), 1024 * 1024 + 69);
    Ok(())
}

#[test]
fn restore_consumes_three_files_and_rejects_bad_sources() -> Result<()> {
    let dir = root();
    let dest = dir.join("dest.bin");
    let source = dir.join("source.bin");
    let mut s = file(&dest, 4)?;
    s.table_write_by_offset(0, b"old")?;
    s.commit()?;
    assert!(s.restore_table_from_the_other_table(&dest).is_err());
    assert!(s.restore_table_from_the_other_table(&source).is_err());
    let mut other = file(&source, 4)?;
    other.table_write_by_offset(0, b"new")?;
    other.commit()?;
    assert!(s.restore_table_from_the_other_table(&source).is_err());
    assert_eq!(s.table_read(true, 0, 3)?, b"old");
    other.table_dispose();
    s.restore_table_from_the_other_table(&source)?;
    assert_eq!(s.table_read(true, 0, 3)?, b"new");
    assert!(!source.exists());
    assert!(!dir.join("source.bin.rol").exists());
    assert!(!dir.join("source.bin.rhp").exists());
    s.table_dispose();
    assert_eq!(file(&dest, 4)?.table_read(true, 0, 3)?, b"new");
    Ok(())
}

#[test]
fn remote_prepare_rollback_and_recreate() -> Result<()> {
    let dir = root();
    let remote = Remote(Arc::new(RemoteTablesHandler::new(&dir)?));
    let config = Configuration {
        remote: Some(remote),
        ..Default::default()
    };
    let open = || StorageLayer::new("db/100", TrieSettings::default(), config.clone());
    {
        let mut s = open()?;
        s.table_write_to_the_end(b"original")?;
        s.commit()?;
        s.table_write_by_offset(64, b"modified")?;
        s.transactional_commit()?;
        assert_eq!(s.table_read(true, 64, 8)?, b"original");
        assert_eq!(s.table_read(false, 64, 8)?, b"modified");
        s.transactional_rollback()?;
        assert_eq!(s.table_read(false, 64, 8)?, b"original");
    }
    let mut s = open()?;
    assert_eq!(s.table_read(true, 64, 8)?, b"original");
    s.recreate_files()?;
    assert_eq!(s.length(), 64);
    assert!(s.table_read(true, 64, 8)?.is_empty());
    Ok(())
}

struct Interrupted {
    link: RemoteConnection,
    command: u8,
    after: bool,
    failed: AtomicBool,
    closes: AtomicUsize,
    extra: AtomicUsize,
}

impl Communicator for Interrupted {
    fn send(&self, packet: &[u8]) -> Result<Vec<u8>> {
        let cmd = packet[1];
        if cmd == 2 {
            self.closes.fetch_add(1, Ordering::Relaxed);
        }
        let decision = cmd == 6 && packet[19..] == (1_u64 << 63).to_be_bytes();
        if self.failed.load(Ordering::Relaxed) {
            if cmd != 2 {
                self.extra.fetch_add(1, Ordering::Relaxed);
            }
        } else if cmd == self.command && (cmd != 6 || decision) {
            self.failed.store(true, Ordering::Relaxed);
            if self.after {
                assert_eq!(self.link.parse_protocol(packet)[0], 1);
            }
            return Err(std::io::ErrorKind::ConnectionReset.into());
        }
        self.link.send(packet)
    }
}

fn remote_layer(transport: Arc<dyn Communicator>) -> Result<Net8StorageLayer> {
    Net8StorageLayer::new(
        "db/42",
        Some(TrieSettings::default()),
        Some(Configuration {
            remote: Some(Remote(transport)),
            ..Default::default()
        }),
    )
}

#[test]
fn disconnect_releases_only_the_interrupted_opening() -> Result<()> {
    for command in [1, 2] {
        for after in [false, true] {
            let dir = root();
            let server = Arc::new(RemoteTablesHandler::new(&dir)?);
            let mut peer = remote_layer(Arc::new(server.connection()))?;
            let lost = Arc::new(Interrupted {
                link: server.connection(),
                command,
                after,
                failed: false.into(),
                closes: 0.into(),
                extra: 0.into(),
            });
            let error = if command == 1 {
                remote_layer(lost.clone()).err().unwrap()
            } else {
                let mut first = remote_layer(lost.clone())?;
                let e = first.try_table_dispose_net8().unwrap_err();
                first.try_table_dispose_net8()?;
                first.table_dispose_net8();
                e
            };
            assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
            assert!(lost.failed.load(Ordering::Relaxed));
            assert_eq!(
                lost.closes.load(Ordering::Relaxed),
                usize::from(command == 2)
            );
            assert_eq!(lost.extra.load(Ordering::Relaxed), 0);
            drop(lost);
            assert_eq!(peer.table_read(true, 0, 1)?, [0]);
            peer.try_table_dispose_net8()?;
            for file in ["42", "42.rol", "42.rhp"] {
                let mut options = fs::OpenOptions::new();
                options.read(true).write(true);
                #[cfg(windows)]
                std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
                options.open(dir.join("db").join(file))?;
            }
        }
    }
    Ok(())
}

#[test]
fn uncertain_remote_decision_requires_reopening_before_any_reuse() -> Result<()> {
    for after in [false, true] {
        let server = Arc::new(RemoteTablesHandler::new(root())?);
        let lost = Arc::new(Interrupted {
            link: server.connection(),
            command: 6,
            after,
            failed: false.into(),
            closes: 0.into(),
            extra: 0.into(),
        });
        let mut s = remote_layer(lost.clone())?;
        s.table_write_by_offset(0, Some(&[7]))?;
        assert_eq!(
            s.commit().unwrap_err().kind(),
            std::io::ErrorKind::ConnectionReset
        );
        assert!(lost.failed.load(Ordering::Relaxed));
        assert!(s.commit().is_err());
        assert!(s.rollback().is_err());
        assert!(s.transactional_commit().is_err());
        assert!(s.transactional_rollback().is_err());
        assert!(s.transactional_commit_is_finished().is_err());
        assert!(s.recreate_files().is_err());
        assert!(s.table_write_by_offset(0, Some(&[2])).is_err());
        assert!(s.table_write_to_the_end(Some(&[3])).is_err());
        assert!(s.table_read(true, 0, 1).is_err());
        s.try_table_dispose_net8()?;
        drop(s);
        assert_eq!(lost.extra.load(Ordering::Relaxed), 0);
        assert_eq!(lost.closes.load(Ordering::Relaxed), 1);
        drop(lost);
        let next = remote_layer(Arc::new(server.connection()))?;
        assert_eq!(next.table_read(true, 0, 1)?, [if after { 7 } else { 0 }]);
    }
    Ok(())
}

fn compatible(memory: bool, width: u16) -> Result<Net8StorageLayer> {
    let dir = root();
    Net8StorageLayer::new(
        dir.join("10000001"),
        Some(TrieSettings {
            pointer_length: width,
        }),
        Some(Configuration {
            folder: (!memory).then_some(dir),
            ..Configuration::default()
        }),
    )
}

#[test]
fn shared_storage_slices_are_snapshots_even_across_overlapping_writes() -> Result<()> {
    for memory in [true, false] {
        let mut s = compatible(memory, 5)?;
        let ptr = s.table_write_to_the_end(Some(&[1; 12]))?;
        let data = StorageBuffer::new(vec![2; 12]);
        s.table_write_shared(&ptr[..], &data)?;
        data.overwrite(0, &[3; 12])?;
        s.commit()?;
        let base = [2; 12];
        assert_eq!(s.table_read(true, 64, 12)?, base);
        s.table_write_shared(&ptr[..], &data)?;
        s.table_write_by_offset(68, Some(&[8; 4]))?;
        s.table_write_by_offset(66, Some(&[9; 2]))?;
        s.table_write_by_offset(73, Some(&[7]))?;
        let other = data.clone();
        std::thread::spawn(move || other.overwrite(0, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]))
            .join()
            .unwrap()?;
        assert!(data.overwrite(usize::MAX, &[1]).is_err());
        assert!(data.overwrite(12, &[1]).is_err());
        let next = [3, 3, 9, 9, 8, 8, 8, 8, 3, 7, 3, 3];
        assert_eq!(s.table_read(false, 64, 12)?, next);
        assert_eq!(s.table_read(false, 72, 3)?, [3, 7, 3]);
        s.transactional_commit()?;
        data.overwrite(0, &[0; 12])?;
        assert_eq!(s.table_read(false, 64, 12)?, next);
        assert_eq!(s.table_read(true, 64, 12)?, base);
        s.transactional_rollback()?;
        assert_eq!(s.table_read(false, 64, 12)?, base);
    }
    Ok(())
}

#[test]
fn net8_storage_offsets_and_active_pointer_width_are_independent() -> Result<()> {
    let mut s = compatible(true, 1)?;
    s.trie_settings_mut().pointer_length = 8;
    assert_eq!(s.trie_settings().pointer_length, 8);
    assert_eq!(s.table_write_to_the_end(Some(&[7; 192]))?, [64]);
    let e = s.table_write_to_the_end(Some(&[])).unwrap_err();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::InvalidOperation));
    let long = [1, 0, 0, 0, 0, 0, 0, 0, 63];
    s.table_write_by_offset(&long, Some(&[8]))?;
    assert_eq!(s.table_read(false, 64, 2)?, [8, 7]);
    let e = s
        .table_read(false, Net8StorageOffset::Bytes(None), -1)
        .unwrap_err();
    assert_eq!(FieldError::from_io(&e), Some(FieldError::NullReference));
    let e = s.table_read(false, &[255; 8], 0).unwrap_err();
    assert_eq!(
        FieldError::from_io(&e),
        Some(FieldError::ArgumentOutOfRange)
    );
    let e = s.table_read(true, 0, -1).unwrap_err();
    assert_eq!(
        FieldError::from_io(&e),
        Some(FieldError::ArgumentOutOfRange)
    );
    Ok(())
}

#[test]
fn ordinary_rollback_ends_the_prepare_phase_and_late_writes_stay_pending() -> Result<()> {
    for memory in [true, false] {
        let mut s = compatible(memory, 5)?;
        s.table_write_to_the_end(Some(&[7, 8, 9]))?;
        s.transactional_commit()?;
        assert!(s.table_read(true, 64, 3)?.is_empty());
        assert_eq!(s.table_read(true, 65, 3)?, [8, 9]);
        s.rollback()?;
        assert_eq!(s.length(), 64);
        assert!(s.table_read(true, 64, 3)?.is_empty());
        assert!(s.table_read(true, 65, 3)?.is_empty());
        s.transactional_rollback()?;
        assert!(s.table_read(true, 65, 3)?.is_empty());
        s.commit()?;
        s.table_write_by_offset(64, Some(&[88]))?;
        s.transactional_commit()?;
        s.table_write_by_offset(64, Some(&[99]))?;
        s.transactional_commit_is_finished()?;
        assert_eq!(s.table_read(true, 64, 3)?, [88, 8, 9]);
        assert_eq!(s.table_read(false, 64, 3)?, [99, 8, 9]);
        s.rollback()?;
        assert_eq!(s.table_read(false, 64, 3)?, [88, 8, 9]);
    }
    Ok(())
}

#[test]
fn shared_patch_is_stable_across_the_operation_flush_threshold() -> Result<()> {
    let mut s = compatible(true, 5)?;
    let data = StorageBuffer::new(vec![1]);
    s.table_write_shared(0, &data)?;
    for _ in 1..500 {
        s.table_write_by_offset(2, Some(&[2]))?;
    }
    data.overwrite(0, &[8])?;
    assert_eq!(s.table_read(false, 0, 3)?, [1, 0, 2]);
    s.table_write_by_offset(2, Some(&[3]))?;
    data.overwrite(0, &[9])?;
    assert_eq!(s.table_read(false, 0, 3)?, [1, 0, 3]);
    assert_eq!(s.table_read(true, 0, 3)?, [0; 3]);
    s.rollback()?;
    assert_eq!(s.table_read(false, 0, 3)?, [0; 3]);
    Ok(())
}

#[test]
fn read_into_preserves_unused_suffix_across_storage_boundaries() -> Result<()> {
    for mode in ["memory", "disk", "remote"] {
        let dir = root();
        let config = Configuration {
            folder: (mode == "disk").then(|| dir.clone()),
            remote: if mode == "remote" {
                Some(Remote(Arc::new(RemoteTablesHandler::new(&dir)?)))
            } else {
                None
            },
            ..Default::default()
        };
        let path = if mode == "disk" {
            dir.join("10000001")
        } else {
            PathBuf::from("db/10000001")
        };
        let mut s = StorageLayer::new(path, TrieSettings::default(), config)?;
        let ptr = s.table_write_to_the_end(b"base")?;
        s.commit()?;
        let check = |s: &StorageLayer| -> Result<()> {
            for cached in [false, true] {
                for p in [
                    0_u64,
                    62,
                    63,
                    64,
                    65,
                    66,
                    67,
                    68,
                    69,
                    70,
                    71,
                    72,
                    73,
                    i64::MAX as u64,
                ] {
                    for n in 0..=12 {
                        let expected = s.table_read(cached, p, n)?;
                        let mut out = [0xA5; 14];
                        let count = s.table_read_into(cached, p, &mut out[1..=n])?;
                        assert_eq!(count, expected.len());
                        assert_eq!(&out[1..1 + count], &expected);
                        assert_eq!(out[0], 0xA5);
                        assert!(out[count + 1..].iter().all(|&b| b == 0xA5));
                    }
                }
            }
            Ok(())
        };
        s.table_write_to_the_end(b"tail")?;
        s.table_write_by_offset(&ptr, b"edit")?;
        s.table_write_by_offset(&ptr, b"last")?;
        let mut out = [0; 8];
        assert_eq!(s.table_read_into(false, &ptr, &mut out)?, 8);
        assert_eq!(&out, b"lasttail");
        assert_eq!(s.table_read_into(true, &ptr, &mut out)?, 4);
        assert_eq!(&out, b"basetail");
        check(&s)?;
        s.transactional_commit()?;
        check(&s)?;
        s.transactional_rollback()?;
        check(&s)?;
        assert_eq!(s.table_read_into(false, &ptr, &mut out)?, 8);
        assert_eq!(&out, b"basetail");
    }
    Ok(())
}

#[test]
fn replacing_a_shared_range_does_not_modify_or_retain_its_source() -> Result<()> {
    let mut store = compatible(true, 5)?;
    let data = StorageBuffer::new(vec![2; 4]);
    store.table_write_shared(0, &data)?;
    store.table_write_by_offset(0, Some(&[3; 4]))?;
    store.table_write_shared(4, &data)?;
    let mut out = [0; 8];
    assert_eq!(store.table_read_into(false, 0, &mut out)?, 8);
    assert_eq!(out, [3, 3, 3, 3, 2, 2, 2, 2]);
    data.overwrite(0, &[5; 4])?;
    store.table_read_into(false, 0, &mut out)?;
    assert_eq!(out, [3, 3, 3, 3, 2, 2, 2, 2]);
    Ok(())
}

#[test]
fn clr_disk_names_are_checked_before_file_creation_only_for_active_backup() -> Result<()> {
    let dir = root();
    fs::create_dir_all(&dir)?;
    let config = Configuration {
        folder: Some(dir.clone()),
        backup: Some(dbreeze::backup::Backup::new(root())?),
        ..Configuration::default()
    };
    let open = |name: &str| {
        Net8StorageLayer::new(
            dir.join(name),
            Some(TrieSettings::default()),
            Some(config.clone()),
        )
    };
    for (name, error) in [
        ("d1", FieldError::Format),
        ("_DBreezeSchema.1.bin", FieldError::Format),
        ("-1", FieldError::Overflow),
        ("18446744073709551616", FieldError::Overflow),
        ("184467440737095516160x", FieldError::Format),
    ] {
        let failure = open(name).err().unwrap();
        assert_eq!(FieldError::from_io(&failure), Some(error));
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
    }
    for name in ["_DBreezeSchema", "  +001.db", "-00", "18446744073709551615"] {
        open(name)?.table_dispose();
        assert!(dir.join(name).is_file());
    }
    let path = dir.join("d1");
    Net8StorageLayer::new(
        &path,
        Some(TrieSettings::default()),
        Some(Configuration::default()),
    )?
    .table_dispose();
    assert!(!path.exists());
    let recorder = dbreeze::backup::Backup::default();
    let mut store = Net8StorageLayer::new(
        &path,
        Some(TrieSettings::default()),
        Some(Configuration {
            folder: Some(dir.clone()),
            backup: Some(recorder.clone()),
            ..Default::default()
        }),
    )?;
    let archive = root();
    recorder.set_backup_folder_name(&archive)?;
    store.table_write_to_the_end(Some(b"raw"))?;
    store.commit()?;
    store.recreate_files()?;
    store.table_dispose();
    assert_eq!(fs::read_dir(archive)?.count(), 0);
    assert!(path.exists());
    Ok(())
}

#[test]
fn completed_prepare_hides_next_physical_tail_on_all_backends() -> Result<()> {
    let mut payload = vec![0; 1_048_577];
    payload[0] = 51;
    payload[1_048_576] = 52;
    for mode in ["memory", "disk", "remote"] {
        for completion in ["rollback", "abort", "commit", "finish", "recreate"] {
            for overwrite in [false, true] {
                let dir = root();
                let config = Configuration {
                    folder: (mode == "disk").then(|| dir.clone()),
                    remote: if mode == "remote" {
                        Some(Remote(Arc::new(RemoteTablesHandler::new(&dir)?)))
                    } else {
                        None
                    },
                    ..Default::default()
                };
                let name = if mode == "remote" {
                    PathBuf::from("orders.2026.data")
                } else {
                    dir.join("orders.2026.data")
                };
                let open = || {
                    Net8StorageLayer::new(
                        &name,
                        Some(TrieSettings::default()),
                        Some(config.clone()),
                    )
                };
                let mut s = open()?;
                s.table_write_to_the_end(Some(&[11, 12, 13]))?;
                s.commit()?;
                if overwrite {
                    s.table_write_by_offset(64, Some(&[71]))?;
                }
                s.table_write_to_the_end(Some(&[21, 22, 23]))?;
                assert!(s.table_read(true, 68, 2)?.is_empty());
                s.transactional_commit()?;
                assert_eq!(s.length(), 67);
                assert_eq!(s.table_read(true, 64, 3)?, [11, 12, 13]);
                assert!(s.table_read(true, 67, 3)?.is_empty());
                assert_eq!(s.table_read(true, 68, 2)?, [22, 23]);
                let expected = match completion {
                    "rollback" | "abort" => {
                        if completion == "rollback" {
                            s.rollback()?
                        } else {
                            s.transactional_rollback()?
                        }
                        assert_eq!(s.table_read(true, 64, 3)?, [11, 12, 13]);
                        assert!(s.table_read(true, 68, 2)?.is_empty());
                        assert_eq!(s.table_read(false, 67, 3)?, [21, 22, 23]);
                        67
                    }
                    "commit" | "finish" => {
                        if completion == "commit" {
                            s.commit()?
                        } else {
                            s.transactional_commit_is_finished()?
                        }
                        assert_eq!(
                            s.table_read(true, 64, 6)?,
                            [if overwrite { 71 } else { 11 }, 12, 13, 21, 22, 23]
                        );
                        70
                    }
                    _ => {
                        s.recreate_files()?;
                        64
                    }
                };
                assert_eq!(s.length(), expected);
                let start = if completion == "recreate" { 65 } else { 71 };
                s.table_write_to_the_end(Some(&[41]))?;
                let ptr = s.table_write_to_the_end(Some(&payload))?;
                assert_eq!(ptr, [0, 0, 0, 0, start]);
                for pass in 0..2 {
                    if pass == 1 {
                        s.rollback()?
                    }
                    assert_eq!(s.length(), expected);
                    assert!(s.table_read(true, &ptr[..], 2)?.is_empty());
                    assert_eq!(s.table_read(false, &ptr[..], 2)?, [51, 0]);
                }
                s.commit()?;
                assert_eq!(s.length(), start as u64 + payload.len() as u64);
                if mode != "memory" {
                    drop(s);
                    let t = open()?;
                    assert_eq!(t.table_read(true, &ptr[..], 2)?, [51, 0]);
                    assert_eq!(t.table_read(true, start as i64 + 1_048_576, 1)?, [52]);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn shared_write_snapshots_large_payloads_and_backup_uses_the_opening_id() -> Result<()> {
    use dbreeze::backup::{Backup, restore};
    for mode in ["memory", "disk", "remote"] {
        let dir = root();
        let archive = root();
        let backup = Backup::new(&archive)?;
        let config = Configuration {
            folder: (mode == "disk").then(|| dir.clone()),
            remote: if mode == "remote" {
                Some(Remote(Arc::new(RemoteTablesHandler::new(&dir)?)))
            } else {
                None
            },
            backup: Some(backup.clone()),
            ..Default::default()
        };
        let open = |name| {
            let path = if mode == "remote" {
                PathBuf::from(name)
            } else {
                dir.join(name)
            };
            Net8StorageLayer::new(path, Some(TrieSettings::default()), Some(config.clone()))
        };
        if mode != "memory" {
            let rejection = open("unopened.data").err().unwrap();
            assert_eq!(FieldError::from_io(&rejection), Some(FieldError::Format));
            assert!(!dir.join("unopened.data").exists());
        }
        let mut s = open(if mode == "memory" {
            "volatile"
        } else {
            "00123.bin"
        })?;
        s.recreate_files()?;
        let n = 65_537;
        let address = s.table_write_to_the_end(Some(&vec![1; n]))?;
        s.commit()?;
        let shared = StorageBuffer::new(vec![2; n]);
        s.table_write_shared(64, &shared)?;
        shared.overwrite(0, &[3])?;
        assert_eq!(s.table_read(false, 64, 2)?, [2, 2]);
        s.table_write_shared(&address[..], &shared)?;
        shared.overwrite(0, &[4])?;
        shared.overwrite(n - 1, &[5])?;
        s.commit()?;
        assert_eq!(s.table_read(true, 64, 2)?, [3, 2]);
        assert_eq!(s.table_read(true, 63 + n as i64, 1)?, [2]);
        drop(s);
        backup.dispose()?;
        if mode == "memory" {
            assert_eq!(fs::read_dir(archive)?.count(), 0);
        } else {
            let out = root();
            restore(&archive, &out)?;
            assert_eq!(fs::read(out.join("123"))?, fs::read(dir.join("00123.bin"))?);
        }
    }
    Ok(())
}

#[test]
fn metadata_survives_repeat_disposal_without_publishing_a_prepared_edit() -> Result<()> {
    for mode in ["memory", "disk", "remote"] {
        let dir = root();
        fs::create_dir_all(&dir)?;
        let path = if mode == "remote" {
            PathBuf::from("db/10000001")
        } else {
            dir.join("10000001")
        };
        let cfg = Configuration {
            folder: (mode != "memory").then(|| dir.clone()),
            remote: if mode == "remote" {
                Some(Remote(Arc::new(RemoteTablesHandler::new(&dir)?)))
            } else {
                None
            },
            ..Default::default()
        };
        let open =
            || Net8StorageLayer::new(&path, Some(TrieSettings::default()), Some(cfg.clone()));
        let mut store = open()?;
        let initial = store.storage_fix_time();
        let changed = !store
            .dbreeze_configuration()
            .notify_ahead_when_write_table_possible_deadlock;
        store
            .dbreeze_configuration_mut()
            .notify_ahead_when_write_table_possible_deadlock = changed;
        store.table_write_to_the_end(Some(b"abc"))?;
        store.commit()?;
        store.table_write_by_offset(64, Some(b"xyz"))?;
        store.transactional_commit()?;
        store.table_dispose_net8();
        store.table_dispose_net8();
        assert_eq!(store.storage_fix_time(), initial);
        assert_eq!(store.table_file_name_net8(), Some(path.as_path()));
        assert_eq!(store.length(), if mode == "disk" { 0 } else { 67 });
        assert_eq!(
            Storage::dbreeze_configuration(&store).notify_ahead_when_write_table_possible_deadlock,
            changed
        );
        assert!(store.table_read(true, 0, 0)?.is_empty());
        let mut buffer = [55; 3];
        assert_eq!(Storage::table_read_into(&store, true, 67, &mut buffer)?, 0);
        assert_eq!(buffer, [55; 3]);
        assert!(store.table_read(false, 0, 0).is_err());
        assert!(store.table_write_to_the_end(Some(b"!")).is_err());
        assert!(store.commit().is_err());
        let next = open()?;
        assert_eq!(
            next.table_read(true, 64, 3)?,
            if mode == "memory" {
                b"".as_slice()
            } else {
                b"abc".as_slice()
            }
        );
    }
    Ok(())
}

#[test]
fn null_names_and_rejected_modes_do_not_create_files() -> Result<()> {
    let dir = root();
    let cfg = Configuration {
        folder: Some(dir.clone()),
        ..Default::default()
    };
    let open = |mode| {
        Net8StorageLayer::new_net8(
            None,
            Some(TrieSettings::default()),
            Some(cfg.clone()),
            Some(mode),
        )
    };
    assert_eq!(
        FieldError::from_io(&open(0).err().unwrap()),
        Some(FieldError::NullReference)
    );
    assert_eq!(
        FieldError::from_io(&open(256).err().unwrap()),
        Some(FieldError::ArgumentOutOfRange)
    );
    let mut store = open(1)?;
    assert_eq!(store.table_file_name_net8(), None);
    assert_eq!(
        store
            .restore_table_from_the_other_table_net8(None)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::Unsupported
    );
    assert!(!dir.exists());
    Ok(())
}

#[test]
fn replacement_validates_before_releasing_local_handles_and_keeps_settings() -> Result<()> {
    let dir = root();
    let cfg = Configuration {
        folder: Some(dir.clone()),
        ..Default::default()
    };
    let path = dir.join("10000001");
    let other = dir.join("10000002");
    let mut store = Net8StorageLayer::new(&path, Some(TrieSettings::default()), Some(cfg))?;
    store.table_write_to_the_end(Some(b"old"))?;
    store.commit()?;
    let stamp = store.storage_fix_time();
    store.table_write_by_offset(64, Some(b"new"))?;
    for (name, expected) in [
        (None, FieldError::ArgumentNull),
        (Some(Path::new("")), FieldError::ArgumentNull),
        (Some(path.as_path()), FieldError::Argument),
    ] {
        let e = store
            .restore_table_from_the_other_table_net8(name)
            .unwrap_err();
        assert_eq!(FieldError::from_io(&e), Some(expected));
    }
    assert_eq!(
        store
            .restore_table_from_the_other_table(&other)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NotFound
    );
    assert_eq!(store.table_read(false, 64, 3)?, b"new");
    assert_eq!(store.storage_fix_time(), stamp);
    store.rollback()?;
    store
        .dbreeze_configuration_mut()
        .set_database_folder(dir.join("changed"));
    let mut bytes = vec![0; 64];
    bytes.extend(b"donor");
    fs::write(&other, bytes)?;
    store.restore_table_from_the_other_table(&other)?;
    assert_eq!(store.table_read(true, 64, 8)?, b"donor");
    assert_eq!(
        store.dbreeze_configuration().database_folder(),
        dir.join("changed")
    );
    assert!(!other.exists());
    Ok(())
}
