use super::{Remote, Session, TableState};
use crate::{Result, array, check, invalid};

/// The three file streams belonging to a single remote table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum FileKind {
    Data = 0,
    Rollback = 1,
    RollbackHelper = 2,
}

/// A position-aware client for one remote table. Each stream has its
/// own length and position. Only successful operations advance positions.
/// The last confirmed open table is closed automatically on drop. After an
/// unconfirmed open, close or delete, disconnect and use a new client.
pub struct RemoteInstanceCommander {
    remote: Remote,
    state: TableState<(String, Session)>,
    lengths: [u64; 3],
    positions: [u64; 3],
}
impl RemoteInstanceCommander {
    pub fn new(remote: Remote) -> Self {
        Self {
            remote,
            state: TableState::Closed,
            lengths: [0; 3],
            positions: [0; 3],
        }
    }
    pub fn open_remote_table(&mut self, name: &str) -> Result<()> {
        match &self.state {
            TableState::Open((current, _)) => {
                return check(current == name, "a different remote table is already open");
            }
            TableState::Uncertain => return Err(invalid("unconfirmed remote operation")),
            TableState::Closed => {}
        }
        check(name.len() <= i32::MAX as usize - 6, "remote name too long")?;
        self.state = TableState::Uncertain;
        let (session, lengths) = self.remote.open_name(name)?;
        self.state = TableState::Open((name.to_owned(), session));
        self.lengths = lengths;
        self.positions = [0; 3];
        Ok(())
    }
    fn session(&self) -> Result<&Session> {
        match &self.state {
            TableState::Open((_, session)) => Ok(session),
            _ => Err(invalid("no open remote table")),
        }
    }
    /// A frame may have reached the server even when the response is lost.
    /// Consume our local handle on the first attempt. Repeating command 2
    /// would release another owner's reference to the same table ID.
    pub fn close_remote_table(&mut self) -> Result<()> {
        self.release(2)
    }
    /// As with close, a transport error leaves the remote outcome unknown.
    /// Open a new handle to inspect the state before taking further action.
    pub fn delete_remote_table(&mut self) -> Result<()> {
        self.release(3)
    }
    fn release(&mut self, cmd: u8) -> Result<()> {
        let Some((_, mut session)) = self.state.begin_release(cmd)? else {
            return Ok(());
        };
        session.release(cmd)?;
        self.state = TableState::Closed;
        if cmd == 3 {
            self.lengths = [0; 3];
        }
        Ok(())
    }
    pub fn length(&self, file: FileKind) -> u64 {
        self.lengths[file as usize]
    }
    pub fn position(&self, file: FileKind) -> u64 {
        self.positions[file as usize]
    }
    pub fn set_position(&mut self, file: FileKind, position: u64) {
        self.positions[file as usize] = position;
    }
    /// Pass a mutable slice for the .NET destination offset and count.
    pub fn read(&mut self, file: FileKind, buf: &mut [u8]) -> Result<usize> {
        let pos = self.position(file);
        let n = self.session()?.read_at(file as u8, pos, buf)?;
        self.positions[file as usize] = pos + n as u64;
        Ok(n)
    }
    /// Pass a slice of the source buffer for the .NET offset and count.
    pub fn write(&mut self, file: FileKind, data: &[u8], with_flush: bool) -> Result<()> {
        let pos = self.position(file);
        let length = self
            .session()?
            .write_at(file as u8, pos, data, with_flush)?;
        self.lengths[file as usize] = length;
        self.positions[file as usize] = pos + data.len() as u64;
        Ok(())
    }
    /// RollbackHelper supports flushing only as part of a write.
    pub fn flush(&self, file: FileKind) -> Result<()> {
        check(
            file != FileKind::RollbackHelper,
            "use with_flush on rollback helper writes",
        )?;
        self.session()?.simple(10 + file as u8)
    }
    pub fn rollback_file_recreate(&mut self) -> Result<()> {
        self.session()?.simple(12)?;
        self.lengths[1] = 0;
        self.positions[1] = 0;
        Ok(())
    }
}

impl Session {
    pub(super) fn simple(&self, cmd: u8) -> Result<()> {
        self.remote.query(&self.header(cmd), Some(1))?;
        Ok(())
    }
    pub(super) fn release(&mut self, cmd: u8) -> Result<()> {
        // Even a lost response must suppress the automatic close in Drop.
        self.closed = true;
        self.simple(cmd)
    }
    pub(super) fn read_at(&self, kind: u8, pos: u64, buf: &mut [u8]) -> Result<usize> {
        check(
            pos <= i64::MAX as u64 && buf.len() <= i32::MAX as usize,
            "invalid remote read range",
        )?;
        let b = super::read_request(self.id, kind, pos, buf.len() as i32);
        let reply = self.remote.query(&b, None)?;
        let n = reply.len() - 1;
        check(
            n <= buf.len() && pos + n as u64 <= i64::MAX as u64,
            "unexpected remote read size",
        )?;
        buf[..n].copy_from_slice(&reply[1..]);
        Ok(n)
    }
    pub(super) fn write_at(&self, kind: u8, pos: u64, data: &[u8], flush: bool) -> Result<u64> {
        check(
            data.len() <= i32::MAX as usize - 19 && pos <= i64::MAX as u64 - data.len() as u64,
            "invalid remote write range",
        )?;
        let b = super::write_request(self.id, kind, pos, data, flush);
        let reply = self.remote.query(&b, Some(9))?;
        let len = u64::from_le_bytes(array(&reply[1..])?);
        check(
            len <= i64::MAX as u64 && (data.is_empty() || len >= pos + data.len() as u64),
            "invalid remote file length",
        )?;
        Ok(len)
    }
}
