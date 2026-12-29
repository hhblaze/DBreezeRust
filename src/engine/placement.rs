//! Optional disk-placement row written by DBreeze.Net8's offline helper.
//! Only the caller supplies paths. The schema contains a version and digest.
use super::Configuration;
use crate::{Result, check, invalid, liana_trie::Table, storage::Disk};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

mod offline;
pub use offline::VerifiedDiskPlacement;

const KEY: &[u8] = b"@@@@DiskPlacement";

pub(super) fn validate_registered(config: &Configuration) -> Result<()> {
    check(
        config.storage() == super::StorageMode::Disk && config.database_folder().is_absolute(),
        "registered placement requires an absolute local folder",
    )?;
    let mut masks = std::collections::HashSet::new();
    for (mask, path) in &config.alternative_locations {
        let effective = crate::user_tables::user_table_pattern_is_ok(mask)?;
        check(
            masks.insert(effective),
            "duplicate registered placement mask",
        )?;
        if let Some(path) = path {
            check(
                path.as_os_str().is_empty() || path.is_absolute(),
                "registered placement requires absolute local folders",
            )?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Normal,
    Existing,
    New,
}

impl Mode {
    pub(super) fn open(
        self,
        config: &Configuration,
        name: &str,
        cache: &std::sync::Arc<crate::cache::Cache>,
        pins: Option<&super::pinned::Pins>,
    ) -> Result<Table> {
        let Some(folder) = config.folder.as_deref() else {
            return Ok(Table::default());
        };
        let path = folder.join(name);
        let backup = config.backup.as_ref();
        let disk = match self {
            Self::Normal => {
                return Table::open_internal(&path, config.remote.as_ref(), backup, cache);
            }
            Self::Existing => {
                Disk::open_registered(&path, backup, cache, pins.map_or(&[], |p| p.system(name)))?
            }
            Self::New => Disk::create_system(&path, backup, cache)?,
        };
        Table::from_internal_disk(disk, cache)
    }
}

#[derive(Default)]
pub(super) struct Auxiliary {
    pub queue: Mode,
    pub bm25: Mode,
    pub resources: Mode,
    pub torn_queue: bool,
}

impl Auxiliary {
    // Both sets must pass preflight before opening the journal. An empty
    // installation has no auxiliary files. Never create missing companions.
    pub(super) fn inspect(folder: &Path) -> Result<Self> {
        fn inspect_file(path: &Path) -> Result<(Mode, bool)> {
            let undo = path.with_extension("rol");
            let marker = path.with_extension("rhp");
            let data = match path.metadata() {
                Err(e)
                    if e.kind() == std::io::ErrorKind::NotFound
                        && !undo.try_exists()?
                        && !marker.try_exists()? =>
                {
                    return Ok((Mode::New, false));
                }
                other => other?,
            };
            let log = undo.metadata()?;
            let pointer = marker.metadata()?;
            check(
                data.is_file() && data.len() >= 64 && log.is_file() && pointer.is_file(),
                "incomplete registered auxiliary table",
            )?;
            Ok((Mode::Existing, (1..8).contains(&pointer.len())))
        }
        let (queue, torn_queue) = inspect_file(&folder.join(super::indexer::NAME))?;
        let (resources, torn_resources) = inspect_file(&folder.join("_DBreezeResources"))?;
        let (bm25, torn_bm25) = inspect_file(&folder.join(super::indexer::BM25_NAME))?;
        check(!torn_bm25, "incomplete BM25 rollback marker")?;
        check(!torn_resources, "incomplete resources rollback marker")?;
        Ok(Self {
            queue,
            bm25,
            resources,
            torn_queue,
        })
    }
}

pub(super) fn validate_pattern(mask: &str) -> Result<()> {
    if mask.is_empty() || mask.contains('#') {
        crate::user_tables::user_table_pattern_is_ok(mask)?;
    }
    Ok(())
}

pub(super) fn validate_folder(path: &Path) -> Result<()> {
    if !path.as_os_str().is_empty() && path.to_str().is_some_and(|s| s.trim().is_empty()) {
        return Err(crate::utils::FieldError::Argument.into());
    }
    Ok(())
}

pub(super) fn memory_only(config: &Configuration) -> Result<bool> {
    Ok(config.storage() == super::StorageMode::Memory
        && !config
            .backup
            .as_ref()
            .map(crate::backup::Backup::enabled)
            .transpose()?
            .unwrap_or(false))
}

// Never resolve a later local rule relative to the process's new working
// directory. A server name and a MEMORY folder hint are not local paths.
pub(super) fn resolve(base: &Path, path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Ok(path.to_owned());
    }
    let joined = base.join(path);
    check(
        joined.is_absolute(),
        "ambiguous drive-relative table folder",
    )?;
    std::path::absolute(joined)
}

pub(super) fn capture(
    config: &mut Configuration,
    shared: bool,
    memory_only: bool,
) -> Result<PathBuf> {
    if !shared && config.folder.is_none() && config.alternative_locations.is_empty() {
        return Ok(PathBuf::new());
    }
    let base = std::env::current_dir()?;
    if config.remote.is_none()
        && let Some(home) = &mut config.folder
    {
        *home = resolve(&base, home)?;
    }
    for (mask, path) in &mut config.alternative_locations {
        validate_pattern(mask)?;
        if let Some(path) = path {
            validate_folder(path)?;
            if memory_only && !path.as_os_str().is_empty() {
                return Err(crate::utils::FieldError::InvalidOperation.into());
            }
            *path = resolve(&base, path)?;
        }
    }
    Ok(base)
}

// .NET BinaryWriter.Write(string) prefixes the UTF-8 byte length, encoded
// seven bits at a time. Feed the hash directly, even for long rule lists.
fn string(hash: &mut Sha256, text: &str) -> Result<()> {
    let mut len = i32::try_from(text.len()).map_err(|_| invalid("placement string too long"))?;
    while len >= 128 {
        hash.update([len as u8 | 128]);
        len >>= 7;
    }
    hash.update([len as u8]);
    hash.update(text.as_bytes());
    Ok(())
}

fn folder(hash: &mut Sha256, path: &Path) -> Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let full: PathBuf = absolute.components().collect();
    let text = full
        .to_str()
        .ok_or_else(|| invalid("invalid placement path"))?;
    #[cfg(windows)]
    let normalized: String = text.chars().map(crate::casing::invariant_upper).collect();
    #[cfg(windows)]
    let text = &normalized;
    string(hash, text)?;
    Ok(full)
}

pub(super) fn bind(config: &mut Configuration, schema: &Table) -> Result<bool> {
    let Some(record) = schema.lookup(KEY)? else {
        return Ok(false);
    };
    check(
        config.remote.is_none(),
        "registered disk placement requires a local database",
    )?;
    let bytes = schema
        .value(record)?
        .ok_or_else(|| invalid("missing placement record"))?;
    check(
        bytes.len() == 33 && bytes[0] == 1,
        "invalid registered disk placement",
    )?;
    check(
        registration(config)?.as_slice() == bytes.as_slice(),
        "registered DBreeze disk placement differs",
    )?;
    Ok(true)
}

fn registration(config: &mut Configuration) -> Result<[u8; 33]> {
    let mut hash = Sha256::new();
    let home = config
        .folder
        .as_mut()
        .ok_or_else(|| invalid("missing disk folder"))?;
    *home = folder(&mut hash, home)?;
    for (pattern, destination) in &mut config.alternative_locations {
        string(&mut hash, pattern)?;
        match destination {
            Some(path) if !path.as_os_str().is_empty() => *path = folder(&mut hash, path)?,
            _ => string(&mut hash, "")?,
        }
    }
    let mut record = [1; 33];
    record[1..].copy_from_slice(&hash.finalize());
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DBreezeEngine;
    use std::fs;

    #[test]
    fn registered_table_requires_all_files_on_first_use_after_restart() -> Result<()> {
        let home = std::path::absolute(format!(
            ".artifacts/test/registered-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))?;
        let config = Configuration {
            folder: Some(home.clone()),
            ..Default::default()
        };
        {
            let db = DBreezeEngine::with_config(config.clone())?;
            let mut hash = Sha256::new();
            folder(&mut hash, &home)?;
            let mut approval = vec![1];
            approval.extend(hash.finalize());
            let mut state = db.lock()?;
            state.schema.put(KEY.to_vec(), Some(&approval))?;
            state.schema.save()?;
        }
        let db = DBreezeEngine::open_registered(config.clone())?;
        {
            let mut tx = db.get_transaction()?;
            tx.insert("first", 1, 77)?;
            tx.commit()?;
        }
        db.scheme().rename_table("first", "orders")?;
        let path = db.scheme().get_physical_table_path("orders")?.unwrap();
        drop(db);
        for ext in ["", "rol", "rhp"] {
            let member = path.with_extension(ext);
            let saved = home.join("saved");
            let db = DBreezeEngine::open_registered(config.clone())?;
            fs::rename(&member, &saved)?;
            let tx = db.get_transaction()?;
            assert!(!tx.select::<i32, i32>("absent", 1)?.exists());
            assert!(tx.select::<i32, i32>("orders", 1).is_err());
            drop(tx);
            drop(db);
            assert!(!member.try_exists()?);
            fs::rename(saved, &member)?;
        }
        let db = DBreezeEngine::open_registered(config)?;
        let tx = db.get_transaction()?;
        assert_eq!(tx.select::<i32, i32>("orders", 1)?.value()?, Some(77));
        Ok(())
    }
}
