use dbreeze::{
    Configuration, Result,
    storage::{Storage, StorageLayer, TrieSettings},
    utils::BytesProcessing,
};
use std::path::Path;
fn hex(b: &[u8]) -> String {
    BytesProcessing::to_hex(b)
}
fn dump(s: &StorageLayer, state: &str) -> Result<()> {
    println!(
        "{state} {} {} {} {} {}",
        s.length(),
        hex(&s.table_read(false, 60, 32)?),
        hex(&s.table_read(true, 60, 32)?),
        hex(&s.table_read(false, 0, 4)?),
        hex(&s.table_read(true, 0, 4)?)
    );
    Ok(())
}
fn replace(destination: &mut StorageLayer) -> Result<()> {
    let path = destination.table_file_name().to_owned();
    let source = path.with_file_name("10000001.donor");
    let config = destination.dbreeze_configuration().clone();
    let settings = *destination.trie_settings();
    assert_eq!(destination.length(), 70);
    assert_eq!(destination.table_read(true, 64, 6)?, [1, 51, 52, 4, 5, 6]);
    assert!(
        destination
            .restore_table_from_the_other_table(&path)
            .is_err()
    );
    assert!(
        destination
            .restore_table_from_the_other_table(&source)
            .is_err()
    );
    for seed in [21, 41] {
        let mut donor = StorageLayer::new(&source, settings, config.clone())?;
        donor.table_write_to_the_end(&[0, 0])?;
        donor.commit()?;
        donor.recreate_files()?;
        assert_eq!(donor.length(), 64);
        let ptr = donor.table_write_to_the_end(&[seed, 2, 3, 4, 5])?;
        donor.table_write_by_offset(0, &[seed, 0])?;
        donor.commit()?;
        donor.table_write_by_offset(&ptr, &[99, 98])?;
        donor.rollback()?;
        assert_eq!(donor.table_read(false, &ptr, 1)?, [seed]);
        donor.table_write_by_offset(65, &[101])?;
        donor.transactional_commit()?;
        assert_eq!(donor.table_read(true, &ptr, 2)?, [seed, 2]);
        assert_eq!(donor.table_read(false, &ptr, 2)?, [seed, 101]);
        donor.transactional_rollback()?;
        donor.table_write_by_offset(66, &[12, 13])?;
        donor.transactional_commit()?;
        donor.transactional_commit_is_finished()?;
        assert_eq!(donor.length(), 69);
        assert_eq!(donor.table_read(true, 65, 4)?, [2, 12, 13, 5]);
        donor.table_dispose();
        destination.restore_table_from_the_other_table(&source)?;
        for suffix in ["", ".rol", ".rhp"] {
            assert!(
                !path
                    .with_file_name(format!("10000001.donor{suffix}"))
                    .exists()
            );
            assert!(path.with_file_name(format!("10000001{suffix}")).is_file());
        }
        assert_eq!(destination.length(), 69);
        assert_eq!(destination.table_read(true, 0, 1)?, [seed]);
        destination.table_write_by_offset(64, &[99])?;
        destination.rollback()?;
        println!(
            "replace {seed} {} {}",
            destination.length(),
            hex(&destination.table_read(false, 64, 5)?)
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    let path = Path::new(&args[2]).join("10000001");
    if matches!(mode, "disk" | "create") {
        assert!(!path.exists());
    }
    let width = args[3].parse().unwrap();
    let settings = TrieSettings {
        pointer_length: width,
    };
    let config = Configuration {
        folder: (mode != "memory").then(|| Path::new(&args[2]).to_owned()),
        ..Configuration::default()
    };
    let mut s = StorageLayer::new(&path, settings, config)?;
    assert_eq!(s.trie_settings(), &settings);
    assert_eq!(s.table_file_name(), path);
    assert!(s.storage_fix_time().0 > 0);
    assert_eq!(s.dbreeze_configuration().folder.is_none(), mode == "memory");
    match mode {
        "disk" | "memory" => {
            dump(&s, "open")?;
            let ptr = s.table_write_to_the_end(&[1, 2, 3, 4, 5, 6])?;
            println!("ptr {}", hex(&ptr));
            dump(&s, "append")?;
            s.table_write_by_offset(&ptr, &[7, 8])?;
            s.table_write_by_offset(0, &[10, 20, 30])?;
            dump(&s, "overwrite")?;
            s.rollback()?;
            dump(&s, "rollback")?;
            s.commit()?;
            dump(&s, "commit")?;
            s.table_write_by_offset(0, &[40])?;
            s.table_write_by_offset(65, &[21, 22])?;
            s.table_write_to_the_end(&[9, 10, 11])?;
            dump(&s, "tx-write")?;
            s.transactional_commit()?;
            dump(&s, "tx-prepared")?;
            println!(
                "boundary {} {}",
                hex(&s.table_read(true, 70, 3)?),
                hex(&s.table_read(true, 71, 3)?)
            );
            s.transactional_rollback()?;
            dump(&s, "tx-reset")?;
            s.table_write_by_offset(0, &[88])?;
            s.table_write_by_offset(65, &[31, 32])?;
            s.table_write_to_the_end(&[111, 112, 113])?;
            s.transactional_commit()?;
            dump(&s, "tx-prepared2")?;
            s.transactional_commit_is_finished()?;
            dump(&s, "tx-done")?;
            s.table_write_by_offset(64, &[1, 2, 3, 4])?;
            s.table_write_by_offset(65, &[5, 6])?;
            s.table_write_by_offset(66, &[7, 8, 9])?;
            println!("overlay {}", hex(&s.table_read(false, &ptr, 7)?));
            s.commit()?;
            dump(&s, "overlay-done")?;
            s.recreate_files()?;
            dump(&s, "recreated")?;
        }
        "replace" => replace(&mut s)?,
        "check-replace" => {
            assert_eq!(s.length(), 69);
            assert_eq!(s.table_read(true, 64, 5)?, [41, 2, 12, 13, 5]);
            assert_eq!(s.table_read(true, 0, 2)?, [41, 0]);
            dump(&s, mode)?;
        }
        "create" => {
            s.table_write_to_the_end(&[1, 2, 3, 4, 5, 6])?;
            s.table_write_by_offset(0, &[11, 12, 13])?;
            s.commit()?;
            dump(&s, "base")?;
        }
        "extend" | "crash" => {
            dump(&s, "base")?;
            s.table_write_by_offset(0, &[41, 42, 43])?;
            s.table_write_by_offset(65, &[51, 52])?;
            s.transactional_commit()?;
            if mode == "crash" {
                std::process::exit(86);
            }
            s.transactional_commit_is_finished()?;
            dump(&s, "extended")?;
        }
        "verify" | "recovered" => {
            dump(&s, mode)?;
            let (expected, head) = if mode == "verify" {
                ([1, 51, 52, 4, 5, 6], [41, 42, 43])
            } else {
                ([1, 2, 3, 4, 5, 6], [11, 12, 13])
            };
            assert_eq!(s.length(), 70);
            assert_eq!(s.table_read(true, 64, 6)?, expected);
            assert_eq!(s.table_read(true, 0, 3)?, head);
        }
        _ => panic!("invalid storage action"),
    }
    s.table_dispose();
    Ok(())
}
