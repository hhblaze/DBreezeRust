//! Independent Rust actor for the original DBreeze.Net8 compatibility probes.
use dbreeze::{DBreezeEngine, Result};

#[path = "probes/disk.rs"]
mod disk;
#[path = "probes/liana.rs"]
mod liana;
#[path = "probes/links.rs"]
mod links;
#[path = "probes/nested.rs"]
mod nested;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let path = std::path::Path::new(&args[3]);
    if args[1] == "disk" {
        match args[2].as_str() {
            "restore-backup" => return dbreeze::backup::restore(args[4].as_ref(), path),
            "create-backup" => {
                let folder = std::path::Path::new(&args[4]);
                std::fs::create_dir(folder)?;
                return dbreeze::backup::write_changes(
                    path,
                    None,
                    &folder.join("dbreeze_ibp_20261214000000.ibp"),
                );
            }
            "create-journal" | "verify-journal" => {
                return disk::journal(path, args[2] == "create-journal");
            }
            _ => {}
        }
    }
    if args[2] == "create" {
        assert!(!path.exists());
    } else {
        assert!(path.is_dir());
    }
    let db = DBreezeEngine::open(path)?;
    match args[1].as_str() {
        "disk" => disk::run(&db, &args[2])?,
        "liana" => liana::run(&db, &args[2])?,
        "links" => links::run(&db, &args[2], path)?,
        "nested-lifecycle" => nested::run(&db, &args[2])?,
        _ => panic!("invalid probe"),
    }
    println!("PASS Rust {} {}", args[1], args[2]);
    Ok(())
}
