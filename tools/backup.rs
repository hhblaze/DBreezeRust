use dbreeze::{
    Configuration, DBreezeEngine, Result,
    backup::{Backup, BackupRestorer},
};

fn verify(db: &DBreezeEngine, done: bool) -> Result<()> {
    let t = db.get_transaction()?;
    assert_eq!(t.count("a")?, 2);
    assert_eq!(t.count("b")?, 1);
    assert_eq!(
        t.select::<i32, String>("a", 1)?.value()?.as_deref(),
        Some(if done { "новое" } else { "old" })
    );
    assert_eq!(
        t.select::<i32, String>("a", if done { 3 } else { 2 })?
            .value()?
            .as_deref(),
        Some("second")
    );
    assert!(
        !t.select::<i32, String>("a", if done { 2 } else { 3 })?
            .exists()
    );
    let payload = t.select::<i32, Vec<u8>>("b", 1)?.value()?.unwrap();
    assert_eq!(payload.len(), 70000);
    assert!(payload.iter().all(|&b| b == if done { 3 } else { 1 }));
    assert!(!t.select::<i32, String>("b", 2)?.exists());
    assert_eq!(
        db.resources().select::<String>("revision")?.as_deref(),
        Some(if done { "two" } else { "one" })
    );
    assert_eq!(db.scheme().if_user_table_exists("trash")?, !done);
    assert_eq!(
        t.select::<i32, i32>(if done { "after" } else { "before" }, 7)?
            .value()?,
        Some(44)
    );
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let (mode, path, folder) = (args[1].as_str(), &args[2], &args[3]);
    match mode {
        "restore" => {
            return BackupRestorer::new(folder, path).restore_with_progress(|p| {
                println!("{} {}", p.readiness_in_procent, u8::from(p.finished))
            });
        }
        "base" | "verify" => return verify(&DBreezeEngine::open(path)?, mode == "verify"),
        "create" | "extend" => {}
        _ => panic!("invalid action"),
    }
    let backup = Backup::new(folder)?;
    assert_eq!(backup.incremental_backup_file_interval_min()?, 1440);
    backup.set_incremental_backup_file_interval_min(0)?;
    assert_eq!(backup.incremental_backup_file_interval_min()?, 5);
    backup.set_incremental_backup_file_interval_min(1440)?;
    let db = DBreezeEngine::with_config(Configuration {
        folder: Some(path.into()),
        backup: Some(backup.clone()),
        ..Default::default()
    })?;
    if mode == "create" {
        {
            let mut t = db.get_transaction()?;
            t.synchronize_tables(&["a", "b", "before", "trash"])?;
            t.insert("a", 1, "old")?;
            t.insert("a", 2, "second")?;
            t.insert("before", 7, 44)?;
            t.insert("trash", 7, 88)?;
            t.insert("b", 1, vec![1u8; 70000])?;
            t.commit()?;
            t.insert("b", 2, "uncommitted")?;
            t.rollback();
        }
        db.resources().insert("revision", "one")?;
    } else {
        verify(&db, false)?;
        {
            let mut t = db.get_transaction()?;
            t.synchronize_tables(&["a", "b"])?;
            t.insert("a", 1, "новое")?;
            t.remove_key("a", 2)?;
            t.insert("a", 3, "second")?;
            t.insert("b", 1, vec![3u8; 70000])?;
            t.commit()?;
        }
        db.resources().insert("revision", "two")?;
        db.scheme().rename_table("before", "after")?;
        db.scheme().delete_table("trash")?;
    }
    backup.flush()?;
    verify(&db, mode == "extend")
}
