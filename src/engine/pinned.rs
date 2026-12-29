//! External approvals used by VerifiedDiskPlacement. No approval bytes are
//! stored in DBreeze itself. Only a pinned session retains per-table IDs.
use super::{Configuration, DBreezeEngine, State, Table, indexer, patterns_intersect, placement};
use crate::{Result, check, invalid, storage::windows_ids};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const SYSTEM: [&str; 4] = [
    "_DBreezeSchema",
    "_DBreezeTranJrnl",
    indexer::NAME,
    "_DBreezeResources",
];

pub(super) enum Open<'a> {
    Normal,
    Registered,
    Pinned(&'a [u8]),
}

pub(super) struct Pins {
    // The system IDs in schema, journal, queue, resources order.
    approval: Box<[u8]>,
    bm25: Box<[u8]>,
    // Names may change while numbers and file IDs stay the same.
    pub users: HashMap<u64, Box<[u8]>>,
}

fn layout(version: u8) -> Result<(usize, usize)> {
    match version {
        1 => Ok((24, 1)),
        2 => Ok((72, 1)),
        3 => Ok((72, 2)),
        4 => Ok((72, 4)),
        _ => Err(invalid("invalid Windows approval version")),
    }
}

fn system_ids(folder: &Path, version: u8, out: &mut [u8]) -> Result<()> {
    if !cfg!(windows) {
        return Err(std::io::ErrorKind::Unsupported.into());
    }
    let (width, count) = layout(version)?;
    check(out.len() == width * count, "invalid Windows approval size")?;
    for (name, dst) in SYSTEM.iter().zip(out.chunks_exact_mut(width)) {
        windows_ids(&folder.join(name), dst)?;
    }
    Ok(())
}

fn table_digest(
    config: &Configuration,
    schema: &Table,
    width: usize,
    read_width: usize,
    consumed: Option<&HashSet<u64>>,
    bm25: &[u8],
    mut visit: impl FnMut(u64, &[u8]) -> Result<()>,
) -> Result<[u8; 32]> {
    let mut digest = Sha256::new();
    if !bm25.is_empty() {
        digest.update(indexer::BM25_NAME.as_bytes());
        digest.update(bm25);
    }
    let mut ids = [0; 72];
    // The ordered schema index supplies the original, prefixed UTF-8 bytes.
    // Use registration's immutable routes, never open a user tree here.
    for (key, &row) in schema.index.range(b"@ut".to_vec()..) {
        let Some(raw) = key.strip_prefix(b"@ut") else {
            break;
        };
        let name = std::str::from_utf8(raw).map_err(|_| invalid("invalid schema table name"))?;
        let folder = match config
            .alternative_locations
            .iter()
            .find(|(mask, _)| patterns_intersect(mask, name))
        {
            Some((_, Some(dir))) if !dir.as_os_str().is_empty() => dir.as_path(),
            Some(_) => continue,
            None => config.database_folder(),
        };
        let data = schema
            .value(row)?
            .ok_or_else(|| invalid("missing schema entry"))?;
        let number = State::decode_number(&data)?;
        if consumed.is_some_and(|set| set.contains(&number)) {
            // A new occupant of this path may belong to a different database.
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "restore source already consumed",
            ));
        }
        windows_ids(&folder.join(number.to_string()), &mut ids[..read_width])?;
        visit(number, &ids[..read_width])?;
        let size = i32::try_from(key.len()).map_err(|_| invalid("oversized schema key"))?;
        digest.update(size.to_le_bytes());
        digest.update(number.to_le_bytes());
        digest.update(&ids[..width]);
        digest.update(key);
    }
    Ok(digest.finalize().into())
}

// Keep v4 approvals byte-identical on databases without a BM25 queue.
// On databases with one, bind all three IDs before the ordered table rows.
fn bm25_ids(folder: &Path, version: u8) -> Result<Box<[u8]>> {
    let path = folder.join(indexer::BM25_NAME);
    if version != 4 || !path.try_exists()? {
        return Ok(Box::default());
    }
    let mut ids = vec![0; 72];
    windows_ids(&path, &mut ids)?;
    Ok(ids.into())
}

impl Pins {
    pub(super) fn preflight(folder: &Path, reference: &[u8]) -> Result<Box<Self>> {
        let version = *reference
            .first()
            .ok_or_else(|| invalid("empty Windows approval"))?;
        let (width, count) = layout(version)?;
        let end = 1 + width * count;
        check(reference.len() == end + 32, "invalid Windows approval size")?;
        let mut ids = [0; 288];
        let ids = &mut ids[..end - 1];
        system_ids(folder, version, ids)?;
        check(ids == &reference[1..end], "Windows system files changed")?;
        Ok(Box::new(Self {
            approval: reference.into(),
            bm25: bm25_ids(folder, version)?,
            users: HashMap::new(),
        }))
    }

    fn width(&self) -> usize {
        if self.approval[0] == 1 { 24 } else { 72 }
    }

    pub(super) fn system(&self, name: &str) -> &[u8] {
        if name == indexer::BM25_NAME {
            return &self.bm25;
        }
        let Some(index) = SYSTEM.iter().position(|&s| s == name) else {
            return &[];
        };
        let width = self.width();
        let start = 1 + index * width;
        self.approval[..self.approval.len() - 32]
            .get(start..start + width)
            .unwrap_or_default()
    }

    pub(super) fn verify_tables(&mut self, config: &Configuration, schema: &Table) -> Result<()> {
        let width = self.width();
        let digest = table_digest(config, schema, width, width, None, &self.bm25, |id, ids| {
            check(
                self.users.insert(id, ids.into()).is_none(),
                "duplicate registered table number",
            )
        })?;
        check(
            self.approval.ends_with(&digest),
            "registered Windows table files changed",
        )
    }
}

impl State {
    pub(super) fn user_ids(&self, number: u64) -> Result<&[u8]> {
        match &self.pins {
            None => Ok(&[]),
            Some(pins) => pins
                .users
                .get(&number)
                .map(AsRef::as_ref)
                .ok_or_else(|| invalid("missing pinned disk table")),
        }
    }

    pub(super) fn system_ids(&self, name: &str) -> &[u8] {
        self.pins.as_ref().map_or(&[], |pins| pins.system(name))
    }

    pub(super) fn check_pinned(&self, number: u64, route: &super::TableRoute) -> Result<()> {
        if self.pins.is_none() || self.consumed_sources.contains(&number) {
            return Ok(());
        }
        if let Some(path) = route.path(number) {
            let expected = self.user_ids(number)?;
            let mut ids = [0; 72];
            windows_ids(&path, &mut ids[..expected.len()])?;
            check(
                &ids[..expected.len()] == expected,
                "pinned Windows table files changed",
            )?;
        }
        Ok(())
    }

    pub(super) fn new_pin(&self) -> Box<[u8]> {
        self.pins
            .as_ref()
            .map(|pins| vec![0; pins.width()].into_boxed_slice())
            .unwrap_or_default()
    }
}

impl DBreezeEngine {
    /// Open a registered local Windows database with an independent file
    /// reference from Rust or DBreeze.Net8 1.144. Do not retry a rejection
    /// with a weaker open or generate a new approval from suspect files.
    pub fn open_pinned(config: Configuration, reference: &[u8]) -> Result<Self> {
        placement::validate_registered(&config)?;
        Self::initialize_bound(
            config,
            Default::default(),
            &super::EngineStatus::pending(),
            None,
            &[],
            Open::Pinned(reference),
            crate::text_bm25::DEFAULT_SORT_BUFFER_SIZE,
        )
    }

    /// On a verified, idle Windows database opened with `open_registered`
    /// or `open_pinned`, capture an external file reference for maintenance.
    /// Version 1 covers schema and disk table data. Version 2 adds their
    /// rollback files, 3 adds the journal, 4 adds the queue and resources.
    /// Keep it outside the database. IDs do not authenticate file contents.
    pub fn capture_windows_file_set(&self, version: u8) -> Result<Vec<u8>> {
        let state = self.lock()?;
        check(
            state.require_registered,
            "capture requires a registered open",
        )?;
        let (width, count) = layout(version)?;
        let end = 1 + width * count;
        let mut bytes = vec![0; end + 32];
        bytes[0] = version;
        system_ids(state.config.database_folder(), version, &mut bytes[1..end])?;
        // Even when exporting v1 from a v2+ session, verify all previously
        // pinned rollback files before issuing the shorter reference.
        let read_width = state.pins.as_ref().map_or(width, |p| p.width().max(width));
        let bm25 = bm25_ids(state.config.database_folder(), version)?;
        if version == 4 {
            check(
                bm25.starts_with(state.system_ids(indexer::BM25_NAME)),
                "pinned BM25 queue changed",
            )?;
        }
        let digest = table_digest(
            &state.config,
            &state.schema,
            width,
            read_width,
            Some(&state.consumed_sources),
            &bm25,
            |number, ids| {
                check(
                    ids.starts_with(state.user_ids(number)?),
                    "pinned Windows table files changed",
                )
            },
        )?;
        bytes[end..].copy_from_slice(&digest);
        Ok(bytes)
    }
}
