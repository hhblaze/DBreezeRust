use dbreeze::{DBreezeEngine, Result, VerifiedDiskPlacement, backup::Backup};
use std::{fs, path::PathBuf, sync::Barrier};

fn root(name: &str) -> Result<PathBuf> {
    std::path::absolute(format!(
        ".artifacts/test/registration-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn concurrent_provisioning_publishes_one_complete_registration() -> Result<()> {
    let root = root("provision")?;
    let placement = VerifiedDiskPlacement::new(root.join("db"), vec![])?;
    let ready = Barrier::new(8);
    let winners = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    ready.wait();
                    placement.create_registered().is_ok()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| usize::from(worker.join().unwrap()))
            .sum::<usize>()
    });
    assert_eq!(winners, 1);
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    assert_eq!(fs::read_dir(root.join("db"))?.count(), 6);
    let capture = placement.capture_closed_file_set()?;
    assert!(placement.create_registered().is_err());
    assert_eq!(capture, placement.capture_closed_file_set()?);
    let db = placement.open_registered(placement.configuration())?;
    assert!(placement.unregister(None).is_err());
    assert!(placement.capture_closed_file_set().is_err());
    drop(db);
    placement.unregister(None)?;
    assert!(DBreezeEngine::open_registered(placement.configuration()).is_err());
    Ok(())
}

#[test]
fn placement_refuses_wrong_rules_or_missing_archive_before_writing() -> Result<()> {
    let root = root("rules")?;
    let db = root.join("db");
    let rules = vec![
        ("temp*".into(), None),
        ("*".into(), Some(root.join("cold"))),
    ];
    let placement = VerifiedDiskPlacement::new(&db, rules)?;
    let mut cfg = placement.configuration();
    cfg.alternative_locations.reverse();
    assert!(placement.open(cfg).is_err());
    assert!(!db.exists());
    assert!(VerifiedDiskPlacement::new("relative", vec![]).is_err());
    assert!(VerifiedDiskPlacement::new(&db, vec![("*".into(), None), ("*".into(), None)]).is_err());
    placement.create_registered()?;
    let before = placement.capture_closed_file_set()?;
    let archive = root.join("archive");
    let backup = Backup::new(&archive)?;
    fs::remove_dir(&archive)?;
    assert!(placement.unregister(Some(&backup)).is_err());
    assert!(!archive.exists());
    assert_eq!(before, placement.capture_closed_file_set()?);
    Ok(())
}
