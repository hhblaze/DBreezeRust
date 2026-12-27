//! Public IRemoteInstanceCommander semantics for callers porting CLR code.
use super::{
    FileKind, Remote, TableState, open_request, read_request, table_request, write_request,
};
use crate::{Result, array};
use std::io;

/// Errors raised locally by [Net8RemoteInstanceCommander]. A transport error
/// passes through unchanged. Argument errors carry the CLR parameter name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommanderError {
    ArgumentNull(&'static str),
    ArgumentOutOfRange(&'static str),
    InvalidOperation,
    InvalidData,
    Overflow,
}
impl CommanderError {
    pub fn from_io(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
    pub fn exception_name(self) -> &'static str {
        match self {
            Self::ArgumentNull(_) => "ArgumentNullException",
            Self::ArgumentOutOfRange(_) => "ArgumentOutOfRangeException",
            Self::InvalidOperation => "InvalidOperationException",
            Self::InvalidData => "InvalidDataException",
            Self::Overflow => "OverflowException",
        }
    }
}
impl std::fmt::Display for CommanderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.exception_name())?;
        if let Self::ArgumentNull(name) | Self::ArgumentOutOfRange(name) = self {
            write!(f, " ({name})")?;
        }
        Ok(())
    }
}
impl std::error::Error for CommanderError {}
impl From<CommanderError> for io::Error {
    fn from(error: CommanderError) -> Self {
        let kind = match error {
            CommanderError::InvalidData => io::ErrorKind::InvalidData,
            CommanderError::InvalidOperation => io::ErrorKind::Other,
            _ => io::ErrorKind::InvalidInput,
        };
        Self::new(kind, error)
    }
}

/// Low-level .NET 8 client with signed positions, explicit offset/count and
/// explicit close. Drop sends nothing. After an unconfirmed open, close or
/// delete, discard this client and disconnect its transport. Further closes
/// are harmless, other table commands are rejected locally.
pub struct Net8RemoteInstanceCommander {
    remote: Remote,
    state: TableState<(Vec<u16>, [u8; 8])>,
    lengths: [i64; 3],
    positions: [i64; 3],
}
impl Net8RemoteInstanceCommander {
    pub fn new(remote: Remote) -> Self {
        Self {
            remote,
            state: TableState::Closed,
            lengths: [0; 3],
            positions: [0; 3],
        }
    }
    pub fn length(&self, file: FileKind) -> i64 {
        self.lengths[file as usize]
    }
    pub fn position(&self, file: FileKind) -> i64 {
        self.positions[file as usize]
    }
    pub fn set_position(&mut self, file: FileKind, position: i64) {
        self.positions[file as usize] = position;
    }

    fn send(&self, request: &[u8], exact: Option<usize>) -> Result<Vec<u8>> {
        let reply = self.remote.0.send(request)?;
        match reply.first() {
            None | Some(255) => Err(CommanderError::InvalidOperation.into()),
            Some(1) if exact.is_none_or(|n| n == reply.len()) => Ok(reply),
            _ => Err(CommanderError::InvalidData.into()),
        }
    }
    fn id(&self) -> Result<[u8; 8]> {
        match &self.state {
            TableState::Open((_, id)) => Ok(*id),
            _ => Err(CommanderError::InvalidOperation.into()),
        }
    }
    pub fn open_remote_table(&mut self, name: Option<&str>) -> Result<()> {
        let name = name.ok_or(CommanderError::ArgumentNull("tableName"))?;
        if let TableState::Open((current, _)) = &self.state {
            if current.iter().copied().eq(name.encode_utf16()) {
                return Ok(());
            }
            return Err(CommanderError::InvalidOperation.into());
        }
        self.open(name, || name.encode_utf16().collect())
    }
    /// Keep original UTF-16 code units for ordinal name comparison.
    /// The packet substitutes U+FFFD for each unpaired surrogate.
    pub fn open_remote_table_utf16(&mut self, units: Option<&[u16]>) -> Result<()> {
        let units = units.ok_or(CommanderError::ArgumentNull("tableName"))?;
        if let TableState::Open((current, _)) = &self.state {
            if current == units {
                return Ok(());
            }
            return Err(CommanderError::InvalidOperation.into());
        }
        self.open(&String::from_utf16_lossy(units), || units.to_vec())
    }
    fn open(&mut self, name: &str, raw: impl FnOnce() -> Vec<u16>) -> Result<()> {
        if matches!(self.state, TableState::Uncertain) {
            return Err(CommanderError::InvalidOperation.into());
        }
        if name.len() > i32::MAX as usize - 6 {
            return Err(CommanderError::Overflow.into());
        }
        let request = open_request(name);
        self.state = TableState::Uncertain;
        let reply = self.send(&request, Some(33))?;
        let id = array(&reply[1..9])?;
        let mut lengths = [0; 3];
        for (length, bytes) in lengths.iter_mut().zip(reply[9..].as_chunks::<8>().0) {
            *length = file_length(bytes)?;
        }
        self.lengths = lengths;
        self.positions = [0; 3];
        self.state = TableState::Open((raw(), id));
        Ok(())
    }
    fn simple(&self, cmd: u8) -> Result<()> {
        self.send(&table_request(self.id()?, cmd, 10), Some(1))?;
        Ok(())
    }
    fn release(&mut self, cmd: u8) -> Result<()> {
        let Some((_, id)) = self.state.begin_release(cmd)? else {
            return Ok(());
        };
        self.send(&table_request(id, cmd, 10), Some(1))?;
        self.state = TableState::Closed;
        if cmd == 3 {
            self.lengths = [0; 3];
        }
        Ok(())
    }
    pub fn close_remote_table(&mut self) -> Result<()> {
        self.release(2)
    }
    pub fn delete_remote_table(&mut self) -> Result<()> {
        self.release(3)
    }
    pub fn flush(&self, file: FileKind) -> Result<()> {
        if file == FileKind::RollbackHelper {
            return Err(CommanderError::InvalidOperation.into());
        }
        self.simple(10 + file as u8)
    }
    pub fn rollback_file_recreate(&mut self) -> Result<()> {
        self.simple(12)?;
        self.lengths[1] = 0;
        self.positions[1] = 0;
        Ok(())
    }
    pub fn read(
        &mut self,
        file: FileKind,
        buffer: Option<&mut [u8]>,
        offset: i32,
        count: i32,
    ) -> Result<i32> {
        let id = self.id()?;
        let buf = buffer.ok_or(CommanderError::ArgumentNull("array"))?;
        let pos = self.position(file);
        let range = validate(buf.len(), offset, count, pos)?;
        let reply = self.send(&read_request(id, file as u8, pos as u64, count), None)?;
        let data = &reply[1..];
        if data.len() > range.len() {
            return Err(CommanderError::InvalidOperation.into());
        }
        let end = pos
            .checked_add(data.len() as i64)
            .ok_or(CommanderError::InvalidData)?;
        buf[range][..data.len()].copy_from_slice(data);
        self.set_position(file, end);
        Ok(data.len() as i32)
    }
    pub fn write(
        &mut self,
        file: FileKind,
        buffer: Option<&[u8]>,
        offset: i32,
        count: i32,
        with_flush: bool,
    ) -> Result<()> {
        let id = self.id()?;
        let buf = buffer.ok_or(CommanderError::ArgumentNull("array"))?;
        let pos = self.position(file);
        let range = validate(buf.len(), offset, count, pos)?;
        let end = pos
            .checked_add(i64::from(count))
            .ok_or(CommanderError::ArgumentOutOfRange("position/count"))?;
        if count > i32::MAX - 19 {
            return Err(CommanderError::Overflow.into());
        }
        let reply = self.send(
            &write_request(id, file as u8, pos as u64, &buf[range], with_flush),
            Some(9),
        )?;
        self.lengths[file as usize] = file_length(&reply[1..])?;
        self.set_position(file, end);
        Ok(())
    }
}
fn file_length(bytes: &[u8]) -> Result<i64> {
    i64::try_from(u64::from_le_bytes(array(bytes)?)).map_err(|_| CommanderError::InvalidData.into())
}
fn validate(len: usize, offset: i32, count: i32, position: i64) -> Result<std::ops::Range<usize>> {
    if offset < 0 || count < 0 || offset as usize + count as usize > len {
        return Err(CommanderError::ArgumentOutOfRange("offset/count").into());
    }
    if position < 0 {
        return Err(CommanderError::ArgumentOutOfRange("position").into());
    }
    Ok(offset as usize..offset as usize + count as usize)
}
