//! Offline operations of the 1.144 VerifiedDiskPlacement helper. Only the
//! schema may be written. All paths come from the caller's approved rules.
use super::{Configuration, KEY, Table, registration, validate_registered};
use crate::{
    DBreezeEngine, Result, backup::Backup, cache::Cache, check, invalid, storage::Disk,
    user_tables::patterns_intersect,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

mod closed;
use closed::Verification;

const SCHEMA: &str = "_DBreezeSchema";
const JOURNAL: &str = "_DBreezeTranJrnl";
// The closed move digest orders these differently from OpenPinned v4.
const AUXILIARY: [&str; 3] = [
    "_DBreezeResources",
    "_DBreezeTextIndexer",
    super::super::indexer::BM25_NAME,
];

/// Independently approved local database directory and ordered placement
/// rules. Supply absolute directories and use `None` for a MEMORY rule.
///
/// Run maintenance only after a clean shutdown of **all** clients, with a
/// verified backup. Keep all locations offline until completion. Pass the
/// previous physical backup settings when continuing an existing IBP chain.
/// Registration never moves the files or proves the origin of a legacy DB.
#[derive(Debug, Clone)]
pub struct VerifiedDiskPlacement {
    home: PathBuf,
    rules: Vec<(String, Option<PathBuf>)>,
    record: [u8; 33],
}

impl VerifiedDiskPlacement {
    /// Validate the approved rules and resolve paths without opening any files.
    pub fn new(home: impl AsRef<Path>, rules: Vec<(String, Option<PathBuf>)>) -> Result<Self> {
        let mut config = Configuration {
            folder: Some(home.as_ref().to_owned()),
            alternative_locations: rules,
            ..Default::default()
        };
        validate_registered(&config)?;
        let record = registration(&mut config)?;
        Ok(Self {
            home: config
                .folder
                .take()
                .ok_or_else(|| invalid("missing placement folder"))?,
            rules: config.alternative_locations,
            record,
        })
    }

    /// Return an independent configuration for this placement.
    pub fn configuration(&self) -> Configuration {
        Configuration {
            folder: Some(self.home.clone()),
            alternative_locations: self.rules.clone(),
            ..Default::default()
        }
    }

    fn approved(&self, mut config: Configuration) -> Result<Configuration> {
        fn same(a: &Path, b: &Path) -> bool {
            a == b
                || (cfg!(windows)
                    && a.to_str()
                        .zip(b.to_str())
                        .is_some_and(|(x, y)| crate::casing::ordinal_ignore_case(x, y)))
        }
        check(
            config.storage() == crate::StorageMode::Disk
                && !config.database_folder().as_os_str().is_empty(),
            "expected a local disk configuration",
        )?;
        registration(&mut config)?;
        check(
            same(&self.home, config.database_folder())
                && self.rules.len() == config.alternative_locations.len(),
            "different approved home or rule count",
        )?;
        for ((key, dir), (mask, path)) in self.rules.iter().zip(&config.alternative_locations) {
            check(
                key == mask
                    && same(
                        dir.as_deref().unwrap_or(Path::new("")),
                        path.as_deref().unwrap_or(Path::new("")),
                    ),
                "different approved placement rule",
            )?;
        }
        config.folder = Some(self.home.clone());
        config.alternative_locations.clone_from(&self.rules);
        Ok(config)
    }

    /// Validate the runtime configuration before even an ordinary open.
    pub fn open(&self, config: Configuration) -> Result<DBreezeEngine> {
        DBreezeEngine::with_config(self.approved(config)?)
    }

    /// Require both the approved configuration and an existing registration.
    pub fn open_registered(&self, config: Configuration) -> Result<DBreezeEngine> {
        DBreezeEngine::open_registered(self.approved(config)?)
    }

    /// Additionally check an independent Windows file reference.
    pub fn open_pinned(&self, config: Configuration, reference: &[u8]) -> Result<DBreezeEngine> {
        DBreezeEngine::open_pinned(self.approved(config)?, reference)
    }

    /// Provision a registered schema and empty journal in a new directory.
    /// Never use provisioning as fallback after a failed open.
    pub fn create_registered(&self) -> Result<()> {
        let parent = self
            .home
            .parent()
            .ok_or_else(|| invalid("missing placement parent"))?;
        if self.home.try_exists()? {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        let mut nonce = [0; 16];
        getrandom::getrandom(&mut nonce).map_err(|e| std::io::Error::other(e.to_string()))?;
        let stage = parent.join(format!(".dbreeze-{:032x}", u128::from_le_bytes(nonce)));
        fs::create_dir_all(parent)?;
        fs::create_dir(&stage)?;
        let result = (|| {
            let cache = Arc::new(Cache::new(Default::default())?);
            {
                let schema = Disk::create_system(&stage.join(SCHEMA), None, &cache)?;
                let mut schema = Table::from_internal_disk(schema, &cache)?;
                let _journal = Disk::create_system(&stage.join(JOURNAL), None, &cache)?;
                schema.put(KEY.to_vec(), Some(&self.record))?;
                schema.save()?;
            }
            // Both directories have the same parent. A competing provision
            // publishes a nonempty directory, never a partial set of files.
            fs::rename(&stage, &self.home)
        })();
        if result.is_err() {
            for name in [SCHEMA, JOURNAL] {
                for ext in ["", "rol", "rhp"] {
                    let _ = fs::remove_file(stage.join(name).with_extension(ext));
                }
            }
            let _ = fs::remove_dir(&stage);
        }
        result
    }

    /// Register the verified location of a previously unregistered database.
    pub fn register(&self, backup: Option<&Backup>) -> Result<()> {
        self.update(Change::Register, backup).map(drop)
    }

    /// Remove exactly this registration, restoring legacy routing.
    pub fn unregister(&self, backup: Option<&Backup>) -> Result<()> {
        self.update(Change::Unregister, backup).map(drop)
    }

    /// Replace the previous registration after an independently verified
    /// move. Checks completeness and storage modes, without reading the source.
    pub fn replace_registration(&self, previous: &Self, backup: Option<&Backup>) -> Result<()> {
        self.update(Change::Replace(previous), backup).map(drop)
    }

    /// Compare a physical copy against its closed original, then register it.
    pub fn register_copy_of(&self, source: &Self, backup: Option<&Backup>) -> Result<()> {
        self.update(Change::Copy(source), backup).map(drop)
    }

    /// Read all files of a closed database in DBreeze.Net8 1.144 order.
    /// Store the result and approved source settings separately. Do not
    /// reopen the source before moving the files.
    pub fn capture_closed_file_set(&self) -> Result<[u8; 33]> {
        self.update(Change::Capture, None)?
            .ok_or_else(|| invalid("missing closed file set"))
    }

    /// Verify a physical move after the original has gone offline. Uses only
    /// the destination files and previously captured reference. For independent
    /// copies, use [Self::register_copy_of] instead.
    pub fn register_moved_file_set(
        &self,
        source: &Self,
        snapshot: &[u8],
        backup: Option<&Backup>,
    ) -> Result<()> {
        check(
            snapshot.len() == 33 && snapshot[0] == 1,
            "invalid closed file set",
        )?;
        self.update(Change::Move(source, snapshot), backup)
            .map(drop)
    }

    fn folder(&self, name: &str) -> Option<&Path> {
        match self
            .rules
            .iter()
            .find(|(mask, _)| patterns_intersect(mask, name))
        {
            Some((_, path)) => path.as_deref().filter(|p| !p.as_os_str().is_empty()),
            None => Some(&self.home),
        }
    }

    fn update(&self, change: Change<'_>, backup: Option<&Backup>) -> Result<Option<[u8; 33]>> {
        let previous = match change {
            Change::Register => None,
            Change::Capture | Change::Unregister => Some(self),
            Change::Replace(old) | Change::Copy(old) | Change::Move(old, _) => Some(old),
        };
        let mut verify = match change {
            Change::Copy(source) => Verification::copy(source.home != self.home),
            Change::Capture => Verification::movement(&self.record, true),
            Change::Move(source, _) => Verification::movement(&source.record, false),
            _ => Verification::default(),
        };
        // Only a copy comparison can access an old directory. In particular
        // previous rules during a move specify modes, not paths to read.
        let original = match change {
            Change::Copy(src) => Some(src),
            _ => None,
        };
        let backup = backup.map(Backup::for_registration).transpose()?;
        let cache = Arc::new(Cache::new(Default::default())?);
        let mut system = |name, write| {
            let target = self.home.join(name);
            let from = original.map(|p| p.home.join(name));
            let handles = verify.system(&target, from.as_deref(), write)?;
            let disk = Disk::from_closed_system(
                handles,
                &target,
                if write { backup.as_ref() } else { None },
                &cache,
            )?;
            Table::from_internal_disk(disk, &cache)
        };
        let mut schema = system(SCHEMA, !matches!(change, Change::Capture))?;
        let journal = system(JOURNAL, false)?;
        check(
            journal.index.is_empty(),
            "pending transaction journal, recover at original placement",
        )?;
        let row = schema.lookup(KEY)?;
        if let Some(record) = row {
            let expected = previous.ok_or_else(|| invalid("placement already registered"))?;
            check(
                schema.value(record)?.as_deref() == Some(expected.record.as_slice()),
                "incorrect previous placement",
            )?;
        } else {
            check(
                !matches!(change, Change::Replace(_) | Change::Unregister),
                "missing previous placement",
            )?;
        }
        if matches!(change, Change::Unregister) {
            Arc::make_mut(&mut schema.index).remove(KEY);
        } else {
            for name in AUXILIARY {
                let target = self.home.join(name);
                let from = original.map(|p| p.home.join(name));
                verify.auxiliary(&target, from.as_deref())?;
            }
            for (key, &row) in schema.index.range(b"@ut".to_vec()..) {
                let Some(raw) = key.strip_prefix(b"@ut") else {
                    break;
                };
                let name =
                    std::str::from_utf8(raw).map_err(|_| invalid("invalid schema table name"))?;
                let dir = self.folder(name);
                if let Some(src) = previous {
                    check(
                        src.folder(name).is_some() == dir.is_some(),
                        "disk placement changes storage mode",
                    )?;
                }
                let Some(dir) = dir else { continue };
                let data = schema
                    .value(row)?
                    .ok_or_else(|| invalid("missing schema entry"))?;
                let number = super::super::State::decode_number(&data)?.to_string();
                let from = original
                    .and_then(|p| p.folder(name))
                    .map(|d| d.join(&number));
                verify.table(&dir.join(number), from.as_deref())?;
            }
            let digest = verify.complete();
            match change {
                Change::Capture => return Ok(digest),
                Change::Move(_, expected) => check(
                    digest.as_ref().map(|d| d.as_slice()) == Some(expected),
                    "moved file set differs",
                )?,
                _ => {}
            }
            schema.put(KEY.to_vec(), Some(&self.record))?;
        }
        schema.save()?;
        if let Some(backup) = backup {
            backup.dispose()?;
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
enum Change<'a> {
    Register,
    Unregister,
    Replace(&'a VerifiedDiskPlacement),
    Copy(&'a VerifiedDiskPlacement),
    Capture,
    Move(&'a VerifiedDiskPlacement, &'a [u8]),
}
