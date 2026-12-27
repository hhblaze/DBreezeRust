//! DBreeze RemoteInstance v1. The application supplies a trusted transport.
mod handler;
pub use handler::{RemoteConnection, RemoteTablesHandler};
mod commander;
mod lazy;
mod net8;
use crate::{Result, array, check, invalid};
pub use commander::{FileKind, RemoteInstanceCommander};
pub use lazy::DBreezeRemoteEngine;
pub use net8::{CommanderError, Net8RemoteInstanceCommander};
use std::{
    io::SeekFrom,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

// Protocol v1 has no request ID. Replaying a lost open can leak a reference,
// replaying a lost close can release a different owner's reference.
enum TableState<T> {
    Closed,
    Open(T),
    Uncertain,
}

impl<T> TableState<T> {
    // Take ownership before sending. Even a failed Close is final.
    fn begin_release(&mut self, cmd: u8) -> std::result::Result<Option<T>, CommanderError> {
        if matches!(self, Self::Closed) {
            return Ok(None);
        }
        match std::mem::replace(self, Self::Uncertain) {
            Self::Open(table) => Ok(Some(table)),
            _ if cmd == 2 => Ok(None),
            _ => Err(CommanderError::InvalidOperation),
        }
    }
}

pub trait Communicator: Send + Sync {
    fn send(&self, request: &[u8]) -> Result<Vec<u8>>;
}
#[derive(Clone)]
pub struct Remote(pub Arc<dyn Communicator>);
impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Remote")
    }
}
// A negative v1 reply comes from a live server. A transport error or a
// truncated response leaves the outcome of the request unknown.
#[derive(Debug)]
pub(crate) struct RequestRejected;
impl std::fmt::Display for RequestRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid remote response")
    }
}
impl std::error::Error for RequestRejected {}

impl Remote {
    fn query(&self, b: &[u8], expected: Option<usize>) -> Result<Vec<u8>> {
        let r = self.0.send(b)?;
        if r == [0xff] {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                RequestRejected,
            ));
        }
        check(
            r.first() == Some(&1) && expected.is_none_or(|n| r.len() == n),
            "invalid remote response",
        )?;
        Ok(r)
    }
    fn wire_path(path: &Path) -> Result<String> {
        let name = path
            .to_str()
            .ok_or_else(|| invalid("UTF-8 remote name required"))?
            .replace('\\', "/");
        check(name.len() <= i32::MAX as usize - 6, "remote name too long")?;
        Ok(name)
    }
    fn open(&self, path: &Path) -> Result<(Session, [u64; 3])> {
        self.open_name(&Self::wire_path(path)?)
    }
    // Only an explicit rejection of the capability query selects legacy
    // OpenOrCreate. Never retry a lost or ambiguous reply as another open.
    pub(crate) fn check_participant(&self, path: &Path, support: &mut Option<bool>) -> Result<()> {
        let existing = match *support {
            Some(value) => value,
            None => {
                let value = match self.0.send(&[1, 13])?.as_slice() {
                    [1, 13] => true,
                    [255] => false,
                    _ => return Err(invalid("invalid remote recovery capability response")),
                };
                *support = Some(value);
                value
            }
        };
        let length = if existing {
            let reply = self.query(&name_request(13, &Self::wire_path(path)?), Some(9))?;
            i64::from_le_bytes(array(&reply[1..])?)
        } else {
            let (mut probe, lengths) = self.open(path)?;
            probe.release(2)?;
            lengths[0] as i64
        };
        check(length != -1 && length != 0, "missing committed participant")?;
        check(length >= 64, "truncated DBreeze root")
    }
    // A caller of the low-level commander passes a wire name. Only
    // engine-generated filesystem paths go through separator conversion.
    fn open_name(&self, name: &str) -> Result<(Session, [u64; 3])> {
        self.open_command(1, name)
    }
    fn open_command(&self, command: u8, name: &str) -> Result<(Session, [u64; 3])> {
        check(name.len() <= i32::MAX as usize - 6, "remote name too long")?;
        let r = self.query(&name_request(command, name), Some(33))?;
        let mut lengths = [0; 3];
        for (i, &chunk) in r[9..].as_chunks::<8>().0.iter().enumerate() {
            lengths[i] = u64::from_le_bytes(chunk);
            check(lengths[i] <= i64::MAX as u64, "negative remote length")?;
        }
        // A malformed Open must never arm Drop with an unconfirmed table ID.
        let session = Session {
            remote: self.clone(),
            id: array(&r[1..9])?,
            closed: false,
        };
        Ok((session, lengths))
    }
    pub(crate) fn delete(&self, path: &Path) -> Result<()> {
        let (mut s, _) = self.open(path)?;
        s.release(3)
    }
    pub(crate) fn files(&self, path: &Path) -> Result<[RemoteFile; 3]> {
        self.open_files(path, false)
    }
    pub(crate) fn open_files(&self, path: &Path, existing_only: bool) -> Result<[RemoteFile; 3]> {
        let (session, lengths) =
            self.open_command(if existing_only { 14 } else { 1 }, &Self::wire_path(path)?)?;
        check(!existing_only || lengths[0] >= 64, "truncated DBreeze root")?;
        check(
            lengths.iter().all(|n| *n < 1 << 40),
            "remote length overflow",
        )?;
        let session = Arc::new(session);
        Ok(std::array::from_fn(|i| RemoteFile {
            session: session.clone(),
            kind: i as u8,
            length: AtomicU64::new(lengths[i]),
            position: AtomicU64::new(0),
        }))
    }
}
struct Session {
    remote: Remote,
    id: [u8; 8],
    closed: bool,
}
// Share the v1 encoder between the engine and the CLR client. Each client
// validates its ranges before narrowing byte counts to signed 32-bit fields.
fn open_request(name: &str) -> Vec<u8> {
    name_request(1, name)
}
fn name_request(command: u8, name: &str) -> Vec<u8> {
    let mut packet = Vec::with_capacity(6 + name.len());
    packet.extend([1, command]);
    packet.extend((name.len() as i32).to_le_bytes());
    packet.extend(name.as_bytes());
    packet
}
fn table_request(id: [u8; 8], cmd: u8, capacity: usize) -> Vec<u8> {
    let mut packet = Vec::with_capacity(capacity);
    packet.extend([1, cmd]);
    packet.extend(id);
    packet
}
fn read_request(id: [u8; 8], kind: u8, position: u64, count: i32) -> Vec<u8> {
    let mut packet = table_request(id, 7 + kind, 22);
    packet.extend(position.to_le_bytes());
    packet.extend(count.to_le_bytes());
    packet
}
fn write_request(id: [u8; 8], kind: u8, position: u64, data: &[u8], flush: bool) -> Vec<u8> {
    let mut packet = table_request(id, 4 + kind, 19 + data.len());
    packet.extend(position.to_le_bytes());
    packet.push(u8::from(flush));
    packet.extend(data);
    packet
}
impl Session {
    fn header(&self, cmd: u8) -> Vec<u8> {
        table_request(self.id, cmd, 10)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.remote.query(&self.header(2), Some(1));
        }
    }
}
pub(crate) struct RemoteFile {
    session: Arc<Session>,
    kind: u8,
    length: AtomicU64,
    position: AtomicU64,
}
impl RemoteFile {
    // A write may have reached the server without its length reply reaching
    // the client. Query the existing set on the same connection before undo.
    pub(crate) fn refresh_lengths(files: [&Self; 3], path: &Path) -> Result<()> {
        let session = &files[0].session;
        let (mut probe, lengths) = session.remote.open_command(14, &Remote::wire_path(path)?)?;
        probe.release(2)?;
        check(
            probe.id == session.id,
            "remote table changed during rollback",
        )?;
        check(
            lengths.iter().all(|n| *n < 1 << 40),
            "remote length overflow",
        )?;
        for (file, len) in files.into_iter().zip(lengths) {
            file.length.store(len, Ordering::Relaxed);
        }
        Ok(())
    }

    // The three files share one v1 opening. Release its ID exactly once,
    // even if the server replies too late or the transport loses the reply.
    pub(crate) fn close(self) -> Result<()> {
        let mut session = Arc::try_unwrap(self.session)
            .map_err(|_| invalid("remote table still has shared handles"))?;
        session.release(2)
    }

    // RISR uses the participant's existing remote ID when recycling .rol.
    pub(crate) fn recycle_undo_net8(&self) -> Result<()> {
        check(self.kind == 1, "rollback file expected")?;
        self.session.simple(12)?;
        self.length.store(0, Ordering::Relaxed);
        self.position.store(0, Ordering::Relaxed);
        Ok(())
    }

    // RISR.RecreateFiles deletes through its existing commander. A failed
    // journal reset leaves it open so disposal can attempt Close. Ordinary
    // Session::release remains one-shot.
    pub(crate) fn delete_journal_net8(self) -> Result<()> {
        let mut session = Arc::try_unwrap(self.session)
            .map_err(|_| invalid("journal still has shared remote handles"))?;
        session.simple(3)?;
        session.closed = true;
        Ok(())
    }

    pub fn len(&self) -> u64 {
        self.length.load(Ordering::Relaxed)
    }
    pub fn read_at(&self, buf: &mut [u8], pos: u64) -> Result<usize> {
        let n = buf
            .len()
            .min(1024 * 1024)
            .min(self.len().saturating_sub(pos) as usize);
        if n == 0 {
            return Ok(0);
        }
        let count = self.session.read_at(self.kind, pos, &mut buf[..n])?;
        check(count == n, "unexpected short remote read")?;
        Ok(n)
    }
    pub fn read(&self, buf: &mut [u8]) -> Result<usize> {
        let n = self.read_at(buf, self.position.load(Ordering::Relaxed))?;
        self.position.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
    pub fn write(&self, data: &[u8]) -> Result<usize> {
        let pos = self.position.load(Ordering::Relaxed);
        let n = data.len().min(1024 * 1024);
        let len = self
            .session
            .write_at(self.kind, pos, &data[..n], self.kind == 2)?;
        check(len < 1 << 40, "remote write length")?;
        self.position.store(pos + n as u64, Ordering::Relaxed);
        self.length.store(len, Ordering::Relaxed);
        Ok(n)
    }
    pub fn sync(&self) -> Result<()> {
        if self.kind != 2 {
            self.session.simple(10 + self.kind)?;
        }
        Ok(())
    }
    pub fn seek(&self, s: SeekFrom) -> Result<u64> {
        let pos = match s {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.position.load(Ordering::Relaxed).checked_add_signed(n),
            SeekFrom::End(n) => self.len().checked_add_signed(n),
        }
        .ok_or_else(|| invalid("invalid remote offset"))?;
        self.position.store(pos, Ordering::Relaxed);
        Ok(pos)
    }
}
