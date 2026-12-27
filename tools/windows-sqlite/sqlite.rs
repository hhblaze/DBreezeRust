use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{self, Result};
use std::path::Path;
use std::ptr;

const OK: c_int = 0;
const ROW: c_int = 100;
const DONE: c_int = 101;
const OPEN_READWRITE: c_int = 2;
const OPEN_CREATE: c_int = 4;

// Opaque handles owned by the SQLite library.
enum Handle {}
enum StatementHandle {}

#[link(name = "sqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_libversion() -> *const c_char;
    fn sqlite3_sourceid() -> *const c_char;
    fn sqlite3_compileoption_get(index: c_int) -> *const c_char;
    fn sqlite3_open_v2(
        name: *const c_char,
        handle: *mut *mut Handle,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(handle: *mut Handle) -> c_int;
    fn sqlite3_errmsg(handle: *mut Handle) -> *const c_char;
    fn sqlite3_busy_timeout(handle: *mut Handle, ms: c_int) -> c_int;
    fn sqlite3_exec(
        handle: *mut Handle,
        sql: *const c_char,
        callback: Option<
            unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int,
        >,
        arg: *mut c_void,
        message: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        handle: *mut Handle,
        sql: *const c_char,
        len: c_int,
        statement: *mut *mut StatementHandle,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(statement: *mut StatementHandle) -> c_int;
    fn sqlite3_reset(statement: *mut StatementHandle) -> c_int;
    fn sqlite3_bind_int64(statement: *mut StatementHandle, index: c_int, value: i64) -> c_int;
    // On Windows x64 the last argument is an opaque function-pointer-sized token.
    fn sqlite3_bind_blob(
        statement: *mut StatementHandle,
        index: c_int,
        data: *const c_void,
        len: c_int,
        destructor: *const c_void,
    ) -> c_int;
    fn sqlite3_step(statement: *mut StatementHandle) -> c_int;
    fn sqlite3_changes(handle: *mut Handle) -> c_int;
    fn sqlite3_column_int64(statement: *mut StatementHandle, column: c_int) -> i64;
    fn sqlite3_column_blob(statement: *mut StatementHandle, column: c_int) -> *const c_void;
    fn sqlite3_column_bytes(statement: *mut StatementHandle, column: c_int) -> c_int;
    fn sqlite3_column_text(statement: *mut StatementHandle, column: c_int) -> *const c_char;
}

pub fn identity() {
    // SAFETY: SQLite owns these NUL-terminated static strings.
    unsafe {
        println!(
            "version={}",
            CStr::from_ptr(sqlite3_libversion()).to_string_lossy()
        );
        println!(
            "source_id={}",
            CStr::from_ptr(sqlite3_sourceid()).to_string_lossy()
        );
        for index in 0.. {
            let option = sqlite3_compileoption_get(index);
            if option.is_null() {
                break;
            }
            println!("option={}", CStr::from_ptr(option).to_string_lossy());
        }
    }
}

pub struct Db(*mut Handle);

impl Db {
    pub fn open(path: &Path, create: bool, busy_ms: c_int) -> Result<Self> {
        let filename = CString::new(path.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a UTF-8 benchmark path",
            )
        })?)?;
        let mut handle = ptr::null_mut();
        let flags = OPEN_READWRITE | if create { OPEN_CREATE } else { 0 };
        // SAFETY: filename is NUL terminated and handle is a writable out parameter.
        let status = unsafe { sqlite3_open_v2(filename.as_ptr(), &mut handle, flags, ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::other(format!("SQLite open failed ({status})")));
        }
        let db = Self(handle);
        db.check(status)?;
        // SAFETY: the live database is used on its creating thread.
        db.check(unsafe { sqlite3_busy_timeout(db.0, busy_ms) })?;
        if create {
            db.exec("PRAGMA journal_mode=WAL")?;
        }
        db.exec("PRAGMA synchronous=FULL")?;
        if db.query_text("PRAGMA journal_mode")? != "wal" || db.scalar("PRAGMA synchronous")? != 2 {
            return Err(io::Error::other("expected SQLite WAL and synchronous=FULL"));
        }
        Ok(db)
    }

    fn error(&self, status: c_int) -> io::Error {
        // SAFETY: sqlite3_errmsg returns a NUL-terminated string for this live database.
        let message = unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) }.to_string_lossy();
        io::Error::other(format!("SQLite {status}: {message}"))
    }

    fn check(&self, status: c_int) -> Result<()> {
        if status != OK {
            return Err(self.error(status));
        }
        Ok(())
    }

    pub fn exec(&self, sql: &str) -> Result<()> {
        let sql = CString::new(sql)?;
        // SAFETY: the live database and NUL-terminated SQL outlive the call.
        self.check(unsafe {
            sqlite3_exec(self.0, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut())
        })
    }

    pub fn prepare(&self, sql: &str) -> Result<Statement<'_>> {
        let sql = CString::new(sql)?;
        let mut statement = ptr::null_mut();
        // SAFETY: statement is a writable out parameter. SQL is copied by SQLite.
        self.check(unsafe {
            sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut statement, ptr::null_mut())
        })?;
        if statement.is_null() {
            return Err(io::Error::other("empty SQLite statement"));
        }
        Ok(Statement {
            db: self,
            raw: statement,
        })
    }

    pub fn scalar(&self, sql: &str) -> Result<i64> {
        let mut statement = self.prepare(sql)?;
        assert!(statement.step()?);
        Ok(statement.integer(0))
    }

    pub fn query_text(&self, sql: &str) -> Result<String> {
        let mut statement = self.prepare(sql)?;
        assert!(statement.step()?);
        // SAFETY: the first column of the selected pragma is non-null text.
        let text = unsafe { sqlite3_column_text(statement.raw, 0) };
        assert!(!text.is_null());
        Ok(unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned())
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        // SAFETY: borrowing the database from each statement orders finalization before close.
        let status = unsafe { sqlite3_close(self.0) };
        debug_assert_eq!(status, OK);
    }
}

pub struct Statement<'db> {
    db: &'db Db,
    raw: *mut StatementHandle,
}

impl Statement<'_> {
    pub fn bind_int(&mut self, index: c_int, value: i64) -> Result<()> {
        // SAFETY: the prepared statement is live.
        self.db
            .check(unsafe { sqlite3_bind_int64(self.raw, index, value) })
    }

    pub fn bind_blob(&mut self, index: c_int, value: &[u8]) -> Result<()> {
        let len = c_int::try_from(value.len()).unwrap();
        // SAFETY: SQLITE_TRANSIENT makes SQLite copy the valid slice before returning.
        let transient = ptr::without_provenance::<c_void>(usize::MAX);
        self.db.check(unsafe {
            sqlite3_bind_blob(self.raw, index, value.as_ptr().cast(), len, transient)
        })
    }

    pub fn step(&mut self) -> Result<bool> {
        // SAFETY: the prepared statement is live.
        match unsafe { sqlite3_step(self.raw) } {
            ROW => Ok(true),
            DONE => Ok(false),
            other => Err(self.db.error(other)),
        }
    }

    pub fn reset(&mut self) -> Result<()> {
        // SAFETY: the prepared statement is live and no column views are retained.
        self.db.check(unsafe { sqlite3_reset(self.raw) })
    }

    pub fn run_write(&mut self) -> Result<()> {
        assert!(!self.step()?);
        // SAFETY: the owning database is live. Each DML statement affects exactly one fixture key.
        assert_eq!(unsafe { sqlite3_changes(self.db.0) }, 1);
        self.reset()
    }

    pub fn integer(&self, column: c_int) -> i64 {
        // SAFETY: callers read a valid column of the current row.
        unsafe { sqlite3_column_int64(self.raw, column) }
    }

    pub fn blob(&self, column: c_int) -> Vec<u8> {
        // SAFETY: callers read a valid BLOB column of the current row. Copy it
        // before any further use of the statement can invalidate the SQLite buffer.
        unsafe {
            let data = sqlite3_column_blob(self.raw, column);
            let len = sqlite3_column_bytes(self.raw, column);
            assert!(!data.is_null() && len == 256);
            std::slice::from_raw_parts(data.cast::<u8>(), len as usize).to_vec()
        }
    }
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the prepared statement.
        unsafe { sqlite3_finalize(self.raw) };
    }
}
