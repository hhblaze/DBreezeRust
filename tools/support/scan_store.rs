use dbreeze::{
    Configuration, DBreezeEngine, Result,
    remote::{Remote, RemoteTablesHandler},
};
use std::sync::Arc;

pub fn open(path: &str) -> Result<DBreezeEngine> {
    if path == "memory" {
        return DBreezeEngine::memory();
    }
    if let Some(root) = path.strip_prefix("remote=") {
        return DBreezeEngine::with_config(Configuration {
            remote: Some(Remote(Arc::new(RemoteTablesHandler::new(root)?))),
            folder: Some("scan".into()),
            ..Configuration::default()
        });
    }
    if let Some(root) = path.strip_prefix("mixed=") {
        let mut cfg = Configuration {
            folder: Some(root.into()),
            ..Configuration::default()
        };
        for name in [
            "b", "parent", "owner", "m2", "m11", "m13", "m15", "m17", "m19", "m21",
        ] {
            cfg.alternative_locations.push((name.into(), None));
        }
        for i in 0..8 {
            cfg.alternative_locations.push((format!("s{i}b"), None));
            cfg.alternative_locations.push((format!("s{i}p"), None));
        }
        return DBreezeEngine::with_config(cfg);
    }
    DBreezeEngine::open(path)
}

pub fn check_mixed(e: &DBreezeEngine, path: &str, disk: &str, memory: &str) -> Result<()> {
    if path.starts_with("mixed=") {
        let s = e.scheme();
        let file = s.get_table_path_from_table_name(disk)?.expect("disk table");
        assert!(std::path::Path::new(&file).is_file(), "{disk}");
        assert_eq!(
            s.get_table_path_from_table_name(memory)?,
            Some("MEMORY".into())
        );
    }
    Ok(())
}
