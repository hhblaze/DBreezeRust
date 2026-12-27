use super::Communicator;
use crate::{Result, array, check, invalid, storage::open_locked};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

/// RemoteInstance v1 endpoint for a trusted application and a private data
/// directory. The caller owns transport access control. No listener is started.
/// No other process should replace directory entries underneath this handler.
pub struct RemoteTablesHandler {
    root: PathBuf,
    registry: RwLock<Registry>,
}

#[derive(Default)]
struct Registry {
    disposed: bool,
    root_ready: bool,
    last_id: u64,
    names: HashMap<PathBuf, u64>,
    tables: HashMap<u64, Table>,
}

struct Table {
    key: PathBuf,
    paths: [PathBuf; 3],
    count: i32,
    files: Mutex<Files>,
}

struct Files {
    data: File,
    // All owners share this handle under the table mutex. Only data-file
    // reads reuse a length. A failed write may have extended the file.
    data_read_length: Option<u64>,
    rollback: Option<File>,
    marker: File,
}

// RemoteTable uses FileOptions.WriteThrough for all three files. The
// explicit flush commands below are still required protocol barriers.
fn open(path: &Path, create: bool) -> Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(create);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_WRITE_THROUGH: u32 = 0x8000_0000;
        options.custom_flags(FILE_FLAG_WRITE_THROUGH);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_SYNC | libc::O_NOFOLLOW);
    }
    open_locked(path, options)
}

fn trusted_component(path: &Path, directory: bool) -> Result<bool> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        check(
            metadata.file_attributes() & 0x400 == 0,
            "remote reparse point",
        )?;
    }
    check(
        if directory {
            metadata.is_dir()
        } else {
            metadata.is_file()
        },
        "invalid remote file type",
    )?;
    Ok(true)
}

impl RemoteTablesHandler {
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        let root = if root.as_os_str().is_empty() {
            Path::new(".")
        } else {
            root
        };
        fs::create_dir_all(root)?;
        Ok(Self {
            root: root.canonicalize()?,
            registry: RwLock::new(Registry {
                root_ready: true,
                ..Registry::default()
            }),
        })
    }

    /// Resolve the base directory at construction time but create it only
    /// on the first table open, like the CLR handler. Null and empty names
    /// resolve to the current directory. Prefer an explicit private root.
    pub fn new_net8(root: Option<&Path>) -> Result<Self> {
        let root = root
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Ok(Self {
            root: std::path::absolute(root)?,
            registry: RwLock::default(),
        })
    }

    /// Close all active tables, including those held through a connection.
    /// The registry lock waits for in-flight operations before closing files.
    /// Requests after disposal always return the v1 error response.
    pub fn dispose(&self) {
        let mut registry = self
            .registry
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        registry.disposed = true;
        registry.tables.clear();
        registry.names.clear();
    }

    pub fn parse_protocol_net8(&self, request: Option<&[u8]>) -> Vec<u8> {
        self.parse_protocol(request.unwrap_or_default())
    }

    /// Track opens on a single transport connection. Drop the returned
    /// endpoint when that connection ends, including on an I/O error.
    pub fn connection(self: &Arc<Self>) -> RemoteConnection {
        RemoteConnection {
            handler: self.clone(),
            owners: RwLock::default(),
        }
    }
    /// Return the v1 response, including the single-byte 0xFF error response.
    pub fn parse_protocol(&self, request: &[u8]) -> Vec<u8> {
        self.process(request).unwrap_or_else(|_| vec![255])
    }
    fn process(&self, request: &[u8]) -> Result<Vec<u8>> {
        let [1, command, body @ ..] = request else {
            return Err(invalid("invalid remote header"));
        };
        if *command == 13 && body.is_empty() {
            let registry = self
                .registry
                .read()
                .map_err(|_| invalid("remote registry poisoned"))?;
            check(!registry.disposed, "remote handler disposed")?;
            return Ok(vec![1, 13]);
        }
        if matches!(command, 1 | 13 | 14) {
            let (len, name) = body
                .split_at_checked(4)
                .ok_or_else(|| invalid("missing remote name length"))?;
            check(
                i32::from_le_bytes(array(len)?) as usize == name.len(),
                "invalid remote name length",
            )?;
            let name = std::str::from_utf8(name).map_err(|_| invalid("invalid remote UTF-8"))?;
            return self.named_command(name, *command);
        }
        let (id, body) = body
            .split_at_checked(8)
            .ok_or_else(|| invalid("missing remote table id"))?;
        let id = u64::from_le_bytes(array(id)?);
        if matches!(*command, 2 | 3) {
            check(body.is_empty(), "unexpected remote payload")?;
            return self.release(id, *command == 3);
        }
        // Keep the registry read lock for the whole operation. A close or
        // deletion waits for in-flight I/O, independent tables can run in parallel.
        let registry = self
            .registry
            .read()
            .map_err(|_| invalid("remote registry poisoned"))?;
        let table = registry
            .tables
            .get(&id)
            .ok_or_else(|| invalid("unknown remote table"))?;
        let mut files = table
            .files
            .lock()
            .map_err(|_| invalid("remote table poisoned"))?;
        files.command(*command, body, &table.paths[1])
    }
    fn named_command(&self, name: &str, command: u8) -> Result<Vec<u8>> {
        // A Windows client can send a backslash to a Linux endpoint.
        let name = name.replace('\\', "/");
        check(
            !name.starts_with('/') && !name.ends_with('/') && !name.contains([':', '\0']),
            "relative remote file required",
        )?;
        let mut parts = Vec::new();
        for part in name.split('/') {
            match part {
                "" | "." => (),
                ".." => {
                    check(parts.pop().is_some(), "remote path outside root")?;
                }
                _ => parts.push(part),
            }
        }
        let file_name = parts
            .pop()
            .ok_or_else(|| invalid("missing remote file name"))?;
        let parent = self.root.join(parts.iter().collect::<PathBuf>());
        let path = parent.join(file_name);
        #[cfg(windows)]
        let key = PathBuf::from(name_key(&path)?);
        #[cfg(not(windows))]
        let key = path.clone();
        if command == 13 {
            let registry = self
                .registry
                .read()
                .map_err(|_| invalid("remote registry poisoned"))?;
            check(!registry.disposed, "remote handler disposed")?;
            let length = if let Some(table) = registry
                .names
                .get(&key)
                .and_then(|id| registry.tables.get(id))
            {
                table
                    .files
                    .lock()
                    .map_err(|_| invalid("remote table poisoned"))?
                    .data
                    .metadata()?
                    .len()
            } else {
                // This probe must not register an opening, consume an ID,
                // create a directory, or touch either rollback file.
                let mut directory = self.root.clone();
                trusted_component(&directory, true)?;
                for part in parts {
                    directory.push(part);
                    trusted_component(&directory, true)?;
                }
                trusted_component(&path, false)?;
                let mut options = fs::OpenOptions::new();
                options.read(true);
                match open_locked(&path, options) {
                    Ok(file) => file.metadata()?.len(),
                    Err(e) if e.kind() == ErrorKind::NotFound => u64::MAX,
                    Err(e) => return Err(e),
                }
            };
            let mut reply = Vec::with_capacity(9);
            reply.push(1);
            reply.extend(length.to_le_bytes());
            return Ok(reply);
        }
        let create = command == 1;
        let mut registry = self
            .registry
            .write()
            .map_err(|_| invalid("remote registry poisoned"))?;
        check(!registry.disposed, "remote handler disposed")?;
        if let Some(&id) = registry.names.get(&key) {
            let table = registry
                .tables
                .get_mut(&id)
                .ok_or_else(|| invalid("missing remote table"))?;
            let files = table
                .files
                .get_mut()
                .map_err(|_| invalid("remote table poisoned"))?;
            check(
                create || files.data.metadata()?.len() >= 64,
                "truncated DBreeze root",
            )?;
            let reply = files.open_reply(id)?;
            table.count = table
                .count
                .checked_add(1)
                .ok_or_else(|| invalid("remote open count overflow"))?;
            return Ok(reply);
        }
        // A failed attempt to create the directory or open the files
        // still consumes this identifier in DBreeze.Net8.
        let id = registry
            .last_id
            .checked_add(1)
            .ok_or_else(|| invalid("remote table id exhausted"))?;
        registry.last_id = id;
        if !registry.root_ready {
            if create {
                fs::create_dir_all(&self.root)?;
            }
            check(trusted_component(&self.root, true)?, "missing remote root")?;
            registry.root_ready = true;
        }
        let mut directory = self.root.clone();
        for part in parts {
            directory.push(part);
            if !trusted_component(&directory, true)? {
                check(create, "missing remote directory")?;
                fs::create_dir(&directory)?;
            }
        }
        let paths = [
            path,
            parent.join(format!("{file_name}.rol")),
            parent.join(format!("{file_name}.rhp")),
        ];
        for p in &paths {
            trusted_component(p, false)?;
        }
        // A successful Check does not guarantee that data still exists.
        // Check the opened handle before creating either companion.
        let data = open(&paths[0], create)?;
        check(
            create || data.metadata()?.len() >= 64,
            "truncated DBreeze root",
        )?;
        let files = Files {
            data,
            data_read_length: None,
            rollback: Some(open(&paths[1], true)?),
            marker: open(&paths[2], true)?,
        };
        let reply = files.open_reply(id)?;
        registry.names.insert(key.clone(), id);
        registry.tables.insert(
            id,
            Table {
                key,
                paths,
                count: 1,
                files: Mutex::new(files),
            },
        );
        Ok(reply)
    }
    fn release(&self, id: u64, delete: bool) -> Result<Vec<u8>> {
        let mut registry = self
            .registry
            .write()
            .map_err(|_| invalid("remote registry poisoned"))?;
        let table = registry
            .tables
            .get_mut(&id)
            .ok_or_else(|| invalid("unknown remote table"))?;
        if !delete && table.count > 1 {
            table.count -= 1;
        } else {
            let table = registry
                .tables
                .remove(&id)
                .ok_or_else(|| invalid("unknown remote table"))?;
            registry.names.remove(&table.key);
            drop(table.files);
            if delete {
                for path in table.paths {
                    if let Err(e) = fs::remove_file(path)
                        && e.kind() != ErrorKind::NotFound
                    {
                        return Err(e);
                    }
                }
            }
        }
        Ok(vec![1])
    }
}
#[cfg(windows)]
fn name_key(path: &Path) -> Result<String> {
    Ok(path
        .to_str()
        .ok_or_else(|| invalid("non-UTF8 remote path"))?
        .chars()
        .map(crate::casing::ordinal_key)
        .collect())
}

impl Communicator for RemoteTablesHandler {
    fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
        Ok(self.parse_protocol(request))
    }
}

impl Files {
    fn file(&self, kind: u8) -> Result<&File> {
        match kind {
            0 => Ok(&self.data),
            1 => self
                .rollback
                .as_ref()
                .ok_or_else(|| invalid("rollback closed")),
            2 => Ok(&self.marker),
            _ => Err(invalid("invalid remote file kind")),
        }
    }
    fn open_reply(&self, id: u64) -> Result<Vec<u8>> {
        let mut reply = Vec::with_capacity(33);
        reply.push(1);
        reply.extend(id.to_le_bytes());
        for i in 0..3 {
            reply.extend(self.file(i)?.metadata()?.len().to_le_bytes());
        }
        Ok(reply)
    }
    fn command(&mut self, cmd: u8, body: &[u8], rollback: &Path) -> Result<Vec<u8>> {
        match cmd {
            4..=6 => {
                let (header, data) = body
                    .split_at_checked(9)
                    .ok_or_else(|| invalid("short remote write"))?;
                let pos = u64::from_le_bytes(array(&header[..8])?);
                check(
                    header[8] <= 1 && pos <= (i64::MAX as u64).saturating_sub(data.len() as u64),
                    "invalid remote write",
                )?;
                if cmd == 4 {
                    self.data_read_length = None;
                }
                let mut file = self.file(cmd - 4)?;
                file.seek(SeekFrom::Start(pos))?;
                file.write_all(data)?;
                crate::storage::hit(
                    [
                        "remote.data.written",
                        "remote.rollback.written",
                        "remote.rollback-helper.written",
                    ][(cmd - 4) as usize],
                );
                if header[8] == 1 {
                    file.sync_all()?;
                    crate::storage::hit(
                        [
                            "remote.data.flushed",
                            "remote.rollback.flushed",
                            "remote.rollback-helper.flushed",
                        ][(cmd - 4) as usize],
                    );
                }
                let mut reply = Vec::with_capacity(9);
                reply.push(1);
                reply.extend(file.metadata()?.len().to_le_bytes());
                Ok(reply)
            }
            7..=9 => {
                check(body.len() == 12, "invalid remote read header")?;
                let pos = u64::from_le_bytes(array(&body[..8])?);
                let count = u32::from_le_bytes(array(&body[8..])?);
                check(
                    pos <= i64::MAX as u64 && count <= 64 * 1024 * 1024,
                    "invalid remote read range",
                )?;
                let length = if cmd == 7 {
                    if let Some(len) = self.data_read_length {
                        len
                    } else {
                        *self.data_read_length.insert(self.data.metadata()?.len())
                    }
                } else {
                    self.file(cmd - 7)?.metadata()?.len()
                };
                let n = length.saturating_sub(pos).min(u64::from(count)) as usize;
                let mut reply = vec![0; n + 1];
                reply[0] = 1;
                if n > 0 {
                    let mut file = self.file(cmd - 7)?;
                    file.seek(SeekFrom::Start(pos))?;
                    file.read_exact(&mut reply[1..])?;
                }
                Ok(reply)
            }
            10 | 11 if body.is_empty() => {
                self.file(cmd - 10)?.sync_all()?;
                crate::storage::hit(if cmd == 10 {
                    "remote.data.flushed"
                } else {
                    "remote.rollback.flushed"
                });
                Ok(vec![1])
            }
            12 if body.is_empty() => {
                drop(self.rollback.take());
                if let Err(e) = fs::remove_file(rollback)
                    && e.kind() != ErrorKind::NotFound
                {
                    return Err(e);
                }
                self.rollback = Some(open(rollback, true)?);
                Ok(vec![1])
            }
            _ => Err(invalid("unknown remote command or invalid size")),
        }
    }
}

/// Server endpoint for one trusted transport connection. The v1 table ID
/// is shared by all clients. Only opens made through this endpoint can be
/// used through it. Disconnect releases the remaining references, including
/// opens whose replies were lost. Delete still removes the table for everyone.
pub struct RemoteConnection {
    handler: Arc<RemoteTablesHandler>,
    owners: RwLock<HashMap<u64, usize>>,
}
impl RemoteConnection {
    /// Handle one request, returning the same success and error frames as
    /// RemoteTablesHandler. Do not mix endpoints within a connection.
    pub fn parse_protocol(&self, request: &[u8]) -> Vec<u8> {
        self.process(request).unwrap_or_else(|_| vec![255])
    }
    fn process(&self, request: &[u8]) -> Result<Vec<u8>> {
        let [1, cmd, body @ ..] = request else {
            return Err(invalid("invalid remote header"));
        };
        let poisoned = || invalid("remote connection poisoned");
        if *cmd == 13 {
            return self.handler.process(request);
        }
        if matches!(cmd, 1 | 14) {
            let mut owners = self.owners.write().map_err(|_| poisoned())?;
            let reply = self.handler.process(request)?;
            let id = u64::from_le_bytes(array(&reply[1..9])?);
            // The registry already checked the global i32 open count.
            *owners.entry(id).or_default() += 1;
            return Ok(reply);
        }
        let id = u64::from_le_bytes(array(
            body.get(..8)
                .ok_or_else(|| invalid("missing remote table id"))?,
        )?);
        if matches!(cmd, 2 | 3) {
            let mut owners = self.owners.write().map_err(|_| poisoned())?;
            let count = owners
                .get_mut(&id)
                .ok_or_else(|| invalid("remote table not opened on this connection"))?;
            let reply = self.handler.process(request)?;
            *count -= 1;
            if *cmd == 3 || *count == 0 {
                owners.remove(&id);
            }
            return Ok(reply);
        }
        let owners = self.owners.read().map_err(|_| poisoned())?;
        check(
            owners.contains_key(&id),
            "remote table not opened on this connection",
        )?;
        self.handler.process(request)
    }
}
impl Communicator for RemoteConnection {
    fn send(&self, request: &[u8]) -> Result<Vec<u8>> {
        Ok(self.parse_protocol(request))
    }
}
impl Drop for RemoteConnection {
    fn drop(&mut self) {
        let owners = self
            .owners
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (id, count) in owners.drain() {
            for _ in 0..count {
                // A delete on a different connection invalidates this ID.
                // IDs are never reassigned by the same handler.
                if self.handler.release(id, false).is_err() {
                    break;
                }
            }
        }
    }
}
