use dbreeze::{
    Configuration, DBreezeEngine, Result, Scheme,
    exceptions::{DBreezeErrorCode, DBreezeException},
};
use std::path::{Path, PathBuf};

const TABLES: [&str; 7] = [
    "orders/Я",
    "orders/z",
    "orders/Я/п",
    "trash",
    "ext/a",
    "mirror/b",
    "orders/Б",
];
fn snapshot(engine: &DBreezeEngine, changed: bool, main: &Path, memory: bool) -> Result<()> {
    let scheme = Scheme::new(engine);
    for prefix in [
        "",
        "orders/",
        "orders/Я",
        "orders/z",
        "ext/",
        "mirror/",
        "ghost",
        "orders/*",
    ] {
        println!(
            "names [{prefix}] [{}]",
            scheme.get_user_table_names_starting_with(prefix)?.join("|")
        );
    }
    let tx = engine.get_transaction()?;
    for (i, name) in TABLES.into_iter().chain(["missing"]).enumerate() {
        let present = i < TABLES.len() && (!changed || !matches!(i, 0 | 3 | 4));
        assert_eq!(scheme.if_user_table_exists(name)?, present);
        let path = scheme.get_table_path_from_table_name(name)?;
        assert_eq!(path.is_some(), present);
        let Some(path) = path else { continue };
        let expected = if memory || !(name.starts_with("ext/") || name.starts_with("mirror/")) {
            main.to_owned()
        } else {
            main.join("second")
        };
        assert_eq!(path.parent(), Some(expected.as_path()));
        assert_eq!(
            scheme.get_physical_table_path(name)?,
            (!memory).then(|| path.clone())
        );
        assert_eq!(path.exists(), !memory);
        let key = match (changed, i) {
            (true, 1) => 0,
            (true, 5) => 4,
            _ => i as i32,
        };
        assert_eq!(tx.count(name)?, 1);
        let value = tx.select::<_, i32>(name, key)?.value()?.unwrap();
        assert_eq!(value, key + 100);
        println!(
            "row {name} {} {key} {value}",
            path.file_name().unwrap().to_str().unwrap()
        );
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let mode = args[1].as_str();
    let memory = mode == "memory";
    let main = std::path::absolute(PathBuf::from(&args[2]))?;
    let other = main.join("second");
    let mut config = Configuration {
        folder: (!memory).then(|| main.clone()),
        memory_folder_hint: memory.then(|| main.clone()),
        alternative_locations: vec![("mem/*".into(), None)],
        ..Default::default()
    };
    if !memory {
        config.alternative_locations.extend([
            ("ext/*".into(), Some(other.clone())),
            ("mirror/*".into(), Some(other.join("."))),
        ]);
    }
    let engine = DBreezeEngine::with_config(config)?;
    let scheme = engine.scheme();
    if matches!(mode, "create" | "memory") {
        {
            let mut tx = engine.get_transaction()?;
            tx.synchronize_tables(&TABLES)?;
            for (i, name) in TABLES.into_iter().enumerate() {
                tx.insert(name, i as i32, i as i32 + 100)?;
            }
            tx.commit()?;
        }
        if memory {
            let mut tx = engine.get_transaction()?;
            tx.insert("mem/item", 1, 77)?;
            tx.commit()?;
            assert_eq!(
                scheme.get_table_path_from_table_name("mem/item")?,
                Some("MEMORY".into())
            );
        }
        snapshot(&engine, false, &main, memory)?;
        if !memory {
            return Ok(());
        }
    }
    if mode == "verify" {
        return snapshot(&engine, true, &main, memory);
    }
    assert!(matches!(mode, "edit" | "memory"));
    for (old, new) in [
        ("orders/z", "orders/z"),
        ("", ""),
        ("missing", "orders/z"),
        ("missing", "mem/x"),
    ] {
        scheme.rename_table(old, new)?;
    }
    scheme.delete_table("missing")?;
    if !memory {
        let err = scheme.rename_table("orders/Я", "mem/x").unwrap_err();
        assert_eq!(
            DBreezeException::from_io(&err).unwrap().code,
            DBreezeErrorCode::SchemeRenameTable
        );
        assert_eq!(err.to_string(), "User table \"orders/Я\" rename failed!");
        println!("route change rejected");
    }
    {
        let tx = engine.get_transaction()?;
        assert_eq!(tx.count("orders/z")?, 1);
        assert_eq!(tx.count("mirror/b")?, 1);
    }
    let gone = ["orders/z", "mirror/b", "trash"].map(|name| {
        scheme
            .get_table_path_from_table_name(name)
            .unwrap()
            .unwrap()
    });
    scheme.rename_table("orders/Я", "orders/z")?;
    scheme.rename_table("ext/a", "mirror/b")?;
    scheme.delete_table("trash")?;
    scheme.delete_table("trash")?;
    if !memory {
        for p in gone {
            assert!(
                !p.exists()
                    && !p.with_extension("rol").exists()
                    && !p.with_extension("rhp").exists()
            );
        }
    }
    snapshot(&engine, true, &main, memory)
}
