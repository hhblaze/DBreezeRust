use dbreeze::{
    Configuration, DBreezeEngine, Result,
    backup::{Backup, BackupRestorationProcess as Progress, Net8BackupRestorer},
    exceptions::DBreezeException,
};
use std::{
    cell::RefCell,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

fn name(value: Option<&Path>) -> &str {
    match value {
        None => "null",
        Some(v) => v.file_name().map_or("empty", |s| s.to_str().unwrap()),
    }
}
fn call(res: Result<()>) -> String {
    match res {
        Ok(()) => "ok".into(),
        Err(e) if DBreezeException::from_io(&e).is_some() => "folder".into(),
        Err(e) => match e.kind() {
            ErrorKind::InvalidInput => e.to_string(),
            ErrorKind::InvalidData => "invalid".into(),
            ErrorKind::UnexpectedEof => "short".into(),
            ErrorKind::Interrupted => "stop".into(),
            _ => panic!("{e:?}"),
        },
    }
}
fn exists(p: Option<&Path>) -> u8 {
    u8::from(p.is_some_and(Path::is_dir))
}
fn live(root: &Path) -> Result<()> {
    let file = root.join("file");
    fs::write(&file, b"keep")?;
    let alpha = root.join("alpha");
    let beta = root.join("beta");
    let paths = [
        None,
        Some(Path::new("")),
        Some(file.as_path()),
        Some(&alpha),
        Some(&beta),
    ];
    let b = Backup::default();
    println!(
        "init {} {}",
        name(b.backup_folder_name_net8()?.as_deref()),
        b.incremental_backup_file_interval_min()?
    );
    for p in paths {
        let result = call(Backup::new_net8(p).and_then(|b| {
            assert_eq!(b.backup_folder_name_net8()?.as_deref(), p);
            b.flush()?;
            b.dispose()?;
            b.dispose()
        }));
        println!("init {} {result} {}", name(p), exists(p));
    }
    for value in [0, 1, 4, 5, 6, 1440, u32::MAX] {
        b.set_incremental_backup_file_interval_min(value)?;
        for p in paths.into_iter().chain(paths.into_iter().rev()) {
            let result = call(b.set_backup_folder_name_net8(p));
            b.flush()?;
            b.dispose()?;
            b.dispose()?;
            println!(
                "folder {value} {} {result} {} {}",
                name(p),
                name(b.backup_folder_name_net8()?.as_deref()),
                b.incremental_backup_file_interval_min()?
            );
        }
    }
    b.set_backup_folder_name(&alpha)?;
    let engine = DBreezeEngine::with_config(Configuration {
        folder: Some(root.join("db")),
        backup: Some(b.clone()),
        ..Default::default()
    })?;
    let size = |name: &Path| {
        fs::read_dir(name)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum::<u64>()
    };
    for i in 0..8 {
        let old = (size(&alpha), size(&beta));
        if i % 2 == 1 {
            b.dispose()?;
        }
        if matches!(i, 2 | 4 | 6) {
            b.set_backup_folder_name(if i == 4 { &alpha } else { &beta })?;
        }
        {
            let mut tx = engine.get_transaction()?;
            tx.insert("t", i, format!("a{i}"))?;
            tx.commit()?;
        }
        b.flush()?;
        b.flush()?;
        b.dispose()?;
        println!(
            "active {i} {} {}",
            u8::from(size(&alpha) > old.0),
            u8::from(size(&beta) > old.1)
        );
    }
    b.dispose()
}

fn text(p: &Progress) -> String {
    format!("{} {}", p.readiness_in_procent, u8::from(p.finished))
}
fn events(restorer: &Net8BackupRestorer) -> Result<()> {
    let mut first = Progress::default();
    println!("state {}", text(&first));
    for i in [i32::MIN, -1, 0, 50, 100, 101, i32::MAX] {
        for f in [false, true] {
            first.readiness_in_procent = i;
            first.finished = f;
            println!("state {}", text(&first));
        }
    }
    let pending = RefCell::new(None);
    let list = restorer.on_restore();
    list.subscribe(|p, list| {
        println!("event 0 {}", text(p));
        if let Some(t) = pending.borrow_mut().take() {
            assert!(list.unsubscribe(&t));
            list.subscribe(|p, _| {
                println!("event 2 {}", text(p));
                Ok(())
            });
        }
        p.readiness_in_procent = -7;
        p.finished = !p.finished;
        Ok(())
    });
    let tail = |p: &mut Progress, _: &dbreeze::backup::Net8RestoreEvents<'_>| {
        println!("event 1 {}", text(p));
        Ok(())
    };
    let t = list.subscribe(tail);
    pending.replace(Some(list.subscribe(tail)));
    for _ in 0..3 {
        list.start_restoration()?;
        list.unsubscribe(&t);
    }
    let stop = list.subscribe(|p, _| {
        if p.readiness_in_procent == -7 {
            Err(ErrorKind::Interrupted.into())
        } else {
            Ok(())
        }
    });
    list.subscribe(tail);
    println!("event {}", call(list.start_restoration()));
    assert!(list.unsubscribe(&stop));
    list.start_restoration()
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    let root = Path::new(&args[1]);
    let source = Path::new(&args[2]);
    let count = args[3].to_str().unwrap().parse::<usize>().unwrap();
    fs::create_dir_all(root)?;
    live(root)?;
    let mut r = Net8BackupRestorer::default();
    println!(
        "paths {} {}",
        name(r.data_base_folder.as_deref()),
        name(r.backup_folder.as_deref())
    );
    for db in [None, Some(PathBuf::new()), Some(root.join("dest"))] {
        for folder in [None, Some(PathBuf::new()), Some(root.join("empty"))] {
            r.data_base_folder = db.clone();
            r.backup_folder = folder.clone();
            println!(
                "paths {} {} {} {} {}",
                name(r.data_base_folder.as_deref()),
                name(r.backup_folder.as_deref()),
                call(r.start_restoration()),
                exists(db.as_deref()),
                exists(folder.as_deref())
            );
        }
    }
    r.backup_folder = Some(source.join("1"));
    events(&r)?;
    for n in 0..count {
        r.backup_folder = Some(source.join(n.to_string()));
        r.data_base_folder = Some(root.join(n.to_string()));
        let list = r.on_restore();
        list.subscribe(|p, _| {
            println!("progress {n} {}", text(p));
            Ok(())
        });
        println!("replay {n} {}", call(list.start_restoration()));
    }
    Ok(())
}
