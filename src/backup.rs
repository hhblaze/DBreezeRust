//! Live and offline DBreeze incremental backup streams (IBP).
//! Close the engine before exporting offline or restoring.
mod live;
mod replay;
use crate::{Result, check, invalid};
pub use live::Backup;
pub use replay::{
    BackupRestorationProcess, BackupRestorer, Net8BackupRestorer, Net8RestoreEvents, RestoreEvents,
    RestoreSubscription, restore,
};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
pub(crate) const INTERNAL: [&str; 5] = [
    "_DBreezeSchema",
    "_DBreezeTranJrnl",
    "_DBreezeTextIndexer",
    "_DBreezeResources",
    "_DBreezeBM25Indexer",
];
const EXT: [&str; 3] = ["", "rol", "rhp"];
fn filename(id: u64) -> String {
    let n = u64::MAX - id;
    if (1..=INTERNAL.len() as u64).contains(&n) {
        INTERNAL[n as usize - 1].to_owned()
    } else {
        id.to_string()
    }
}
pub(crate) fn file_id(path: &Path) -> Result<u64> {
    let s = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| invalid("invalid DBreeze file name"))?;
    if let Some(i) = INTERNAL.iter().position(|&n| n == s) {
        return Ok(u64::MAX - i as u64 - 1);
    }
    s.parse()
        .ok()
        .filter(|&id| filename(id) == s)
        .ok_or_else(|| invalid("IBP requires a numeric or DBreeze system file name"))
}
fn files(folder: &Path) -> Result<BTreeMap<u64, PathBuf>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let s = entry.file_name();
        let Some(name) = s.to_str() else { continue };
        if let Some(i) = INTERNAL.iter().position(|&n| n == name) {
            files.insert(u64::MAX - i as u64 - 1, entry.path());
        } else if let Ok(id) = name.parse::<u64>()
            && filename(id) == name
        {
            files.insert(id, entry.path());
        }
    }
    check(files.contains_key(&(u64::MAX - 1)), "no DBreeze schema")?;
    Ok(files)
}
fn header(w: &mut impl Write, id: u64, kind: u8, size: u32) -> Result<()> {
    w.write_all(&size.to_be_bytes())?;
    w.write_all(&id.to_be_bytes())?;
    w.write_all(&[kind])
}
/// Write a full backup or a delta from a previously exported, closed database.
pub fn write_changes(folder: &Path, previous: Option<&Path>, archive: &Path) -> Result<()> {
    let mut old = previous.map(files).transpose()?.unwrap_or_default();
    let entries = files(folder)?;
    let mut w = BufWriter::new(File::create_new(archive)?);
    let mut bytes = vec![0; 1024 * 1024];
    let mut cmp = vec![0; bytes.len()];
    for (id, p) in entries {
        let prev = old.remove(&id);
        for (kind, ext) in EXT.iter().enumerate() {
            let current = p.with_extension(ext);
            if !current.is_file() {
                continue;
            }
            let mut f = File::open(current)?;
            let len = f.metadata()?.len();
            let mut before = prev
                .as_ref()
                .map(|q| q.with_extension(ext))
                .filter(|q| q.is_file())
                .map(File::open)
                .transpose()?;
            let prev_len = if let Some(b) = &before {
                b.metadata()?.len()
            } else {
                0
            };
            if kind < 2 && len < prev_len {
                header(&mut w, id, 3 + kind as u8, 9)?;
                before = None;
            }
            if kind == 2 && len == 0 && prev_len > 0 {
                header(&mut w, id, 2, 25)?;
                w.write_all(&(1u64 << 63).to_be_bytes())?;
                w.write_all(&(1u64 << 63).to_be_bytes())?;
            }
            let mut pos = 0;
            while pos < len {
                let n = bytes.len().min((len - pos) as usize);
                f.read_exact(&mut bytes[..n])?;
                let mut changed = true;
                if let Some(b) = &mut before
                    && pos + n as u64 <= prev_len
                {
                    b.read_exact(&mut cmp[..n])?;
                    changed = bytes[..n] != cmp[..n];
                }
                if changed {
                    header(&mut w, id, kind as u8, 17 + n as u32)?;
                    w.write_all(&(pos ^ (1u64 << 63)).to_be_bytes())?;
                    w.write_all(&bytes[..n])?;
                }
                pos += n as u64;
            }
        }
    }
    for id in old.keys() {
        header(&mut w, *id, 5, 9)?;
    }
    w.flush()?;
    w.get_ref().sync_all()
}
