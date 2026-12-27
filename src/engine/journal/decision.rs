//! Physical identity of a prepared group. Paths always come from the schema
//! and the engine configuration. Journal tokens are only compared, never opened.
use super::{State, append_names, participants};
use crate::{
    Result, check,
    engine::{StorageMode, TableRoute, indexer, placement},
    invalid,
    liana_trie::Table,
    storage::Disk,
    utils::BytesProcessing,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

fn relative_path(folder: &Path, file: &Path) -> Result<PathBuf> {
    let base = std::path::absolute(folder)?;
    let full = std::path::absolute(file)?;
    let mut left = base.components().peekable();
    let mut right = full.components().peekable();
    let mut common = false;
    while let (Some(a), Some(b)) = (left.peek(), right.peek()) {
        let equal = a == b
            || (cfg!(windows)
                && a.as_os_str()
                    .to_str()
                    .zip(b.as_os_str().to_str())
                    .is_some_and(|(a, b)| crate::casing::ordinal_ignore_case(a, b)));
        if !equal {
            break;
        }
        common = true;
        left.next();
        right.next();
    }
    if !common {
        return Ok(full);
    }
    let mut path = PathBuf::new();
    for _ in left {
        path.push("..");
    }
    path.extend(right);
    Ok(path)
}

fn file_token(folder: &Path, path: &Path, remote: bool, client: bool) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| invalid("invalid journal filename"))?;
    if remote
        || (!client && path.parent() == Some(folder) && name.bytes().all(|b| b.is_ascii_digit()))
    {
        return Ok(name.to_owned());
    }
    let path = if client {
        std::path::absolute(path)?
    } else {
        relative_path(folder, path)?
    };
    let path = path
        .to_str()
        .ok_or_else(|| invalid("invalid journal path"))?;
    if !client && !path.is_empty() && path.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(path.to_owned());
    }
    #[cfg(windows)]
    let path: String = path.chars().map(crate::casing::invariant_upper).collect();
    let hash = Sha256::digest(path.as_bytes());
    Ok(format!("~{}", BytesProcessing::to_base64(&hash)))
}

impl Disk {
    fn token(&self, folder: &Path, client: bool) -> Result<&str> {
        if self.journal_token.get().is_none() {
            let token = file_token(folder, &self.path, self.is_remote(), client)?;
            let _ = self.journal_token.set(token.into_boxed_str());
        }
        Ok(self.journal_token.get().expect("journal token initialized"))
    }
}

struct Target<'a> {
    path: PathBuf,
    remote: Option<crate::remote::Remote>,
    require_set: bool,
    expected: &'a [u8],
}

impl State {
    pub(in crate::engine) fn decision_payload(
        &self,
        tables: &crate::engine::publication::Tables,
        queue: bool,
    ) -> Result<String> {
        let client = self.config.remote.is_some();
        let folder = self.config.database_folder();
        let mut xml = String::with_capacity(96 + tables.len() * 40);
        xml.push_str("<ArrayOfString");
        let known = client
            || tables
                .values()
                .all(|t| t.table.disk.as_ref().is_none_or(|d| !d.is_remote()));
        if known {
            if client {
                xml.push_str(" dbreezeClientFiles=\"");
            } else {
                xml.push_str(" dbreezeStores=\"");
                for draft in tables.values() {
                    xml.push(if draft.table.disk.is_some() { 'D' } else { 'M' });
                }
                xml.push_str("\" dbreezeFiles=\"");
            }
            for (i, draft) in tables.values().enumerate() {
                if i != 0 {
                    xml.push(' ');
                }
                xml.push_str(match draft.table.disk.as_ref() {
                    Some(disk) => disk.token(folder, client)?,
                    None => "-",
                });
            }
            xml.push('"');
        }
        if queue {
            xml.push_str(" dbreezeTextQueue=\"1\"");
        }
        xml.push_str(">\n");
        append_names(xml, tables.keys().map(String::as_str))
    }

    pub(in crate::engine) fn finalize_participants(
        journal: &Table,
        schema: &Table,
        route_for: impl Fn(&str) -> Result<TableRoute>,
        owner: Option<&State>,
        auxiliary: &placement::Auxiliary,
        backup: Option<&crate::backup::Backup>,
        cache: &Arc<crate::cache::Cache>,
    ) -> Result<Vec<(String, TableRoute)>> {
        let mut seen = HashMap::<String, usize>::new();
        let mut targets = Vec::<(String, TableRoute, Target, bool)>::new();
        let mut queue = false;
        for &row in journal.index.values() {
            let value = journal.value(row)?.ok_or_else(|| invalid("null journal"))?;
            let decision = participants(&crate::data_types::strict_string(&value)?)?;
            let client = decision.files.is_some() && decision.stores.is_none();
            let marked = decision.stores.is_some() || client;
            check(
                owner.is_some() || (!marked && !decision.queue),
                "marked decision requires recovery by its owning database",
            )?;
            check(
                !client || owner.is_some_and(|s| s.config.remote.is_some()),
                "remote journal configuration required",
            )?;
            queue |= decision.queue;
            for (i, name) in decision.names.into_iter().enumerate() {
                let Some(number) = Self::schema_number(schema, &name)? else {
                    check(owner.is_none(), "committed participant missing from schema")?;
                    continue;
                };
                let route = route_for(&name)?;
                let store = decision.stores.as_ref().map(|s| s.as_bytes()[i]);
                let mode = route.mode();
                check(
                    matches!(
                        (store, mode),
                        (None, _)
                            | (Some(b'D'), StorageMode::Disk)
                            | (Some(b'M'), StorageMode::Memory)
                    ),
                    "committed participant storage changed",
                )?;
                let path = route.path(number);
                if let Some(tokens) = &decision.files {
                    let token = match path.as_ref() {
                        None => "-".to_owned(),
                        Some(path) => file_token(
                            owner.unwrap().config.database_folder(),
                            path,
                            route.remote.is_some(),
                            client,
                        )?,
                    };
                    check(token == tokens[i], "committed participant file changed")?;
                }
                let Some(path) = path else { continue };
                let require_set = (client || auxiliary.queue != placement::Mode::Normal)
                    && mode == StorageMode::Disk;
                let required = store == Some(b'D') || require_set || owner.is_none();
                if let Some(&j) = seen.get(&name) {
                    // A legacy occurrence cannot weaken a marked decision.
                    targets[j].2.require_set |= require_set;
                    targets[j].3 |= required;
                } else {
                    let remote = route.remote.clone();
                    seen.insert(name.clone(), targets.len());
                    targets.push((
                        name,
                        route,
                        Target {
                            path,
                            remote,
                            require_set,
                            expected: owner
                                .map(|s| s.user_ids(number))
                                .transpose()?
                                .unwrap_or_default(),
                        },
                        required,
                    ));
                }
            }
        }
        check(
            queue || !auxiliary.torn_queue,
            "incomplete index queue rollback marker",
        )?;
        let mut files = Vec::new();
        let mut bindings = Vec::new();
        for (name, route, target, required) in targets {
            if target.remote.is_none() && !target.path.try_exists()? {
                // Older Restore operations could leave a transferred donor
                // in an unmarked decision. Neither companion may survive.
                check(
                    !required
                        && !target.path.with_extension("rol").try_exists()?
                        && !target.path.with_extension("rhp").try_exists()?
                        && target.path.parent().is_some_and(Path::is_dir),
                    "missing committed participant",
                )?;
                continue;
            }
            bindings.push((name, route));
            files.push(target);
        }
        if let Some(state) = owner
            && let Some(folder) = &state.config.folder
        {
            let config = &state.config;
            let path = folder.join(indexer::NAME);
            if queue {
                check(
                    auxiliary.queue != placement::Mode::New,
                    "missing committed index queue",
                )?;
                files.push(Target {
                    path,
                    remote: config.remote.clone(),
                    require_set: auxiliary.queue == placement::Mode::Existing,
                    expected: state.system_ids(indexer::NAME),
                });
            } else if auxiliary.queue == placement::Mode::Normal
                && config.remote.is_none()
                && !files.is_empty()
            {
                let marker = path.with_extension("rhp");
                if marker.try_exists()? {
                    check(
                        matches!(marker.metadata()?.len(), 0 | 8),
                        "invalid index queue .rhp length",
                    )?;
                }
            }
        }
        let mut support = None;
        for target in &files {
            if let Some(remote) = &target.remote {
                remote.check_participant(&target.path, &mut support)?;
            }
        }
        let mut pending = Vec::new();
        for target in files {
            let existing = target.require_set || (target.remote.is_some() && support == Some(true));
            if let Some(disk) = Table::open_committed(
                &target.path,
                target.remote.as_ref(),
                existing,
                target.expected,
                backup,
                cache,
            )? {
                pending.push(disk);
            }
        }
        for disk in pending {
            disk.finish_decided()?;
            crate::storage::hit("journal.recovery-participant-finalized");
        }
        Ok(bindings)
    }
}
