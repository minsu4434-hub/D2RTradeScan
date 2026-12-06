//! Zero-C-compiler dynamic SQLite3 FFI over Windows' built-in `winsqlite3.dll` (with `sqlite3.dll` fallback).
//! Safe RAII wrappers (`SqliteDb`, `SqliteStmt`) supporting full SQLite3 WAL/transactions/backup.

use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;
use thiserror::Error;

pub const SQLITE_OK: c_int = 0;
pub const SQLITE_ROW: c_int = 100;
pub const SQLITE_DONE: c_int = 101;
pub const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
pub const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;
pub const SQLITE_NULL: c_int = 5;

/// `SQLITE_TRANSIENT` = `((sqlite3_destructor_type)-1)` — instructs SQLite to copy bound text/blob immediately.
fn sqlite_transient() -> Option<unsafe extern "C" fn(*mut c_void)> {
    unsafe { std::mem::transmute::<isize, Option<unsafe extern "C" fn(*mut c_void)>>(-1isize) }
}

#[repr(C)]
pub struct sqlite3 {
    _private: [u8; 0],
}

#[repr(C)]
pub struct sqlite3_stmt {
    _private: [u8; 0],
}

#[repr(C)]
pub struct sqlite3_backup {
    _private: [u8; 0],
}

#[derive(Debug, Error)]
pub enum SqliteError {
    #[error("failed to load sqlite3 library (winsqlite3.dll / sqlite3.dll): {0}")]
    Load(String),
    #[error("sqlite3 error (code {code}): {message}")]
    Sql { code: c_int, message: String },
    #[error("interior NUL byte in SQL string")]
    NulByte,
    #[error("SQL or parameter byte length exceeds i32::MAX")]
    TooLarge,
}

type FnOpenV2 = unsafe extern "C" fn(*const c_char, *mut *mut sqlite3, c_int, *const c_char) -> c_int;
type FnCloseV2 = unsafe extern "C" fn(*mut sqlite3) -> c_int;
type FnBusyTimeout = unsafe extern "C" fn(*mut sqlite3, c_int) -> c_int;
type FnExec = unsafe extern "C" fn(
    *mut sqlite3,
    *const c_char,
    Option<unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int>,
    *mut c_void,
    *mut *mut c_char,
) -> c_int;
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnErrmsg = unsafe extern "C" fn(*mut sqlite3) -> *const c_char;
type FnPrepareV2 = unsafe extern "C" fn(*mut sqlite3, *const c_char, c_int, *mut *mut sqlite3_stmt, *mut *const c_char) -> c_int;
type FnStep = unsafe extern "C" fn(*mut sqlite3_stmt) -> c_int;
type FnReset = unsafe extern "C" fn(*mut sqlite3_stmt) -> c_int;
type FnClearBindings = unsafe extern "C" fn(*mut sqlite3_stmt) -> c_int;
type FnFinalize = unsafe extern "C" fn(*mut sqlite3_stmt) -> c_int;
type FnBindText = unsafe extern "C" fn(*mut sqlite3_stmt, c_int, *const c_char, c_int, Option<unsafe extern "C" fn(*mut c_void)>) -> c_int;
type FnBindInt64 = unsafe extern "C" fn(*mut sqlite3_stmt, c_int, i64) -> c_int;
type FnBindDouble = unsafe extern "C" fn(*mut sqlite3_stmt, c_int, c_double) -> c_int;
type FnBindNull = unsafe extern "C" fn(*mut sqlite3_stmt, c_int) -> c_int;
type FnColumnType = unsafe extern "C" fn(*mut sqlite3_stmt, c_int) -> c_int;
type FnColumnText = unsafe extern "C" fn(*mut sqlite3_stmt, c_int) -> *const u8;
type FnColumnBytes = unsafe extern "C" fn(*mut sqlite3_stmt, c_int) -> c_int;
type FnColumnInt64 = unsafe extern "C" fn(*mut sqlite3_stmt, c_int) -> i64;
type FnColumnDouble = unsafe extern "C" fn(*mut sqlite3_stmt, c_int) -> c_double;
type FnLastInsertRowid = unsafe extern "C" fn(*mut sqlite3) -> i64;
type FnBackupInit = unsafe extern "C" fn(*mut sqlite3, *const c_char, *mut sqlite3, *const c_char) -> *mut sqlite3_backup;
type FnBackupStep = unsafe extern "C" fn(*mut sqlite3_backup, c_int) -> c_int;
type FnBackupFinish = unsafe extern "C" fn(*mut sqlite3_backup) -> c_int;

struct SqliteApi {
    /// `None` when SQLite is statically linked (Android).
    _lib: Option<Library>,
    open_v2: FnOpenV2,
    close_v2: FnCloseV2,
    busy_timeout: FnBusyTimeout,
    exec: FnExec,
    free: FnFree,
    errmsg: FnErrmsg,
    prepare_v2: FnPrepareV2,
    step: FnStep,
    reset: FnReset,
    clear_bindings: FnClearBindings,
    finalize: FnFinalize,
    bind_text: FnBindText,
    bind_int64: FnBindInt64,
    bind_double: FnBindDouble,
    bind_null: FnBindNull,
    column_type: FnColumnType,
    column_text: FnColumnText,
    column_bytes: FnColumnBytes,
    column_int64: FnColumnInt64,
    column_double: FnColumnDouble,
    last_insert_rowid: FnLastInsertRowid,
    backup_init: FnBackupInit,
    backup_step: FnBackupStep,
    backup_finish: FnBackupFinish,
}

static API: OnceLock<Result<SqliteApi, String>> = OnceLock::new();


/// Builds `SqliteApi` by resolving every symbol through `$sym!(name, FnType)`.
macro_rules! sqlite_api {
    ($sym:ident, $lib:expr) => {
        SqliteApi {
            open_v2: $sym!(sqlite3_open_v2, FnOpenV2),
            close_v2: $sym!(sqlite3_close_v2, FnCloseV2),
            busy_timeout: $sym!(sqlite3_busy_timeout, FnBusyTimeout),
            exec: $sym!(sqlite3_exec, FnExec),
            free: $sym!(sqlite3_free, FnFree),
            errmsg: $sym!(sqlite3_errmsg, FnErrmsg),
            prepare_v2: $sym!(sqlite3_prepare_v2, FnPrepareV2),
            step: $sym!(sqlite3_step, FnStep),
            reset: $sym!(sqlite3_reset, FnReset),
            clear_bindings: $sym!(sqlite3_clear_bindings, FnClearBindings),
            finalize: $sym!(sqlite3_finalize, FnFinalize),
            bind_text: $sym!(sqlite3_bind_text, FnBindText),
            bind_int64: $sym!(sqlite3_bind_int64, FnBindInt64),
            bind_double: $sym!(sqlite3_bind_double, FnBindDouble),
            bind_null: $sym!(sqlite3_bind_null, FnBindNull),
            column_type: $sym!(sqlite3_column_type, FnColumnType),
            column_text: $sym!(sqlite3_column_text, FnColumnText),
            column_bytes: $sym!(sqlite3_column_bytes, FnColumnBytes),
            column_int64: $sym!(sqlite3_column_int64, FnColumnInt64),
            column_double: $sym!(sqlite3_column_double, FnColumnDouble),
            last_insert_rowid: $sym!(sqlite3_last_insert_rowid, FnLastInsertRowid),
            backup_init: $sym!(sqlite3_backup_init, FnBackupInit),
            backup_step: $sym!(sqlite3_backup_step, FnBackupStep),
            backup_finish: $sym!(sqlite3_backup_finish, FnBackupFinish),
            _lib: $lib,
        }
    };
}

/// Android: SQLite is compiled in statically (`libsqlite3-sys`, bundled) because apps may not
/// `dlopen` the platform-private `libsqlite.so` (Android 7+ linker namespaces).
#[cfg(target_os = "android")]
mod linked {
    pub use libsqlite3_sys::*;
    // Present in the bundled static library but missing from libsqlite3-sys' pregenerated bindings.
    unsafe extern "C" {
        pub fn sqlite3_close_v2(db: *mut libsqlite3_sys::sqlite3) -> std::ffi::c_int;
    }
}

#[cfg(target_os = "android")]
fn load_api() -> Result<&'static SqliteApi, SqliteError> {
    macro_rules! sym {
        ($name:ident, $ty:ty) => {
            // SAFETY: our FFI signatures are ABI-identical to the bundled sqlite3 C prototypes.
            unsafe { std::mem::transmute::<*const (), $ty>(linked::$name as *const ()) }
        };
    }
    let res = API.get_or_init(|| Ok(sqlite_api!(sym, None)));
    res.as_ref().map_err(|e| SqliteError::Load(e.clone()))
}

#[cfg(not(target_os = "android"))]
fn load_api() -> Result<&'static SqliteApi, SqliteError> {
    let res = API.get_or_init(|| unsafe {
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("sqlite3.dll"));
            }
        }
        #[cfg(windows)]
        {
            candidates.push(std::path::PathBuf::from(r"C:\Windows\System32\winsqlite3.dll"));
            candidates.push(std::path::PathBuf::from("winsqlite3.dll"));
            candidates.push(std::path::PathBuf::from("sqlite3.dll"));
        }
        #[cfg(not(windows))]
        {
            candidates.push(std::path::PathBuf::from("libsqlite3.so.0"));
            candidates.push(std::path::PathBuf::from("libsqlite3.so"));
        }

        let mut last_err = String::new();
        let mut loaded = None;
        for cand in &candidates {
            match Library::new(cand) {
                Ok(lib) => {
                    loaded = Some(lib);
                    break;
                }
                Err(e) => last_err = format!("{}: {}", cand.display(), e),
            }
        }
        let lib = loaded.ok_or(last_err)?;

        macro_rules! sym {
            ($name:ident, $ty:ty) => {{
                let name = concat!(stringify!($name), "\0").as_bytes();
                let s: libloading::Symbol<$ty> = lib
                    .get(name)
                    .map_err(|e| format!("missing symbol {:?}: {e}", std::str::from_utf8(name)))?;
                *s
            }};
        }

        Ok(sqlite_api!(sym, Some(lib)))
    });
    res.as_ref().map_err(|e| SqliteError::Load(e.clone()))
}

pub enum SqlVal<'a> {
    Null,
    Int(i64),
    Real(f64),
    Text(&'a str),
}

impl From<i64> for SqlVal<'_> {
    fn from(v: i64) -> Self {
        SqlVal::Int(v)
    }
}
impl From<i32> for SqlVal<'_> {
    fn from(v: i32) -> Self {
        SqlVal::Int(v as i64)
    }
}
impl From<usize> for SqlVal<'_> {
    fn from(v: usize) -> Self {
        SqlVal::Int(v as i64)
    }
}
impl From<bool> for SqlVal<'_> {
    fn from(v: bool) -> Self {
        SqlVal::Int(i64::from(v))
    }
}
impl From<f64> for SqlVal<'_> {
    fn from(v: f64) -> Self {
        SqlVal::Real(v)
    }
}
impl<'a> From<&'a str> for SqlVal<'a> {
    fn from(v: &'a str) -> Self {
        SqlVal::Text(v)
    }
}
impl<'a> From<&'a String> for SqlVal<'a> {
    fn from(v: &'a String) -> Self {
        SqlVal::Text(v.as_str())
    }
}
impl From<Option<i32>> for SqlVal<'_> {
    fn from(v: Option<i32>) -> Self {
        match v {
            Some(n) => SqlVal::Int(n as i64),
            None => SqlVal::Null,
        }
    }
}

pub struct SqliteDb {
    api: &'static SqliteApi,
    raw: *mut sqlite3,
}

impl SqliteDb {
    pub fn open(path: &Path) -> Result<Self, SqliteError> {
        let api = load_api()?;
        let path_str = path.to_string_lossy();
        let c_path = CString::new(path_str.as_ref()).map_err(|_| SqliteError::NulByte)?;
        let mut raw: *mut sqlite3 = ptr::null_mut();
        let rc = unsafe {
            (api.open_v2)(
                c_path.as_ptr(),
                &mut raw,
                SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
                ptr::null(),
            )
        };
        if rc != SQLITE_OK {
            let msg = if !raw.is_null() {
                let m = unsafe { errmsg_str(api, raw) };
                unsafe { (api.close_v2)(raw) };
                m
            } else {
                format!("sqlite3_open_v2 failed ({rc})")
            };
            return Err(SqliteError::Sql { code: rc, message: msg });
        }
        unsafe {
            (api.busy_timeout)(raw, 8000);
        }
        Ok(Self { api, raw })
    }

    pub fn exec_batch(&self, sql: &str) -> Result<(), SqliteError> {
        let c_sql = CString::new(sql).map_err(|_| SqliteError::NulByte)?;
        let mut errmsg: *mut c_char = ptr::null_mut();
        let rc = unsafe { (self.api.exec)(self.raw, c_sql.as_ptr(), None, ptr::null_mut(), &mut errmsg) };
        if rc != SQLITE_OK {
            let msg = if !errmsg.is_null() {
                let s = unsafe { CStr::from_ptr(errmsg).to_string_lossy().into_owned() };
                unsafe { (self.api.free)(errmsg as *mut c_void) };
                s
            } else {
                unsafe { errmsg_str(self.api, self.raw) }
            };
            return Err(SqliteError::Sql { code: rc, message: msg });
        }
        Ok(())
    }

    pub fn prepare(&self, sql: &str) -> Result<SqliteStmt<'_>, SqliteError> {
        let sql_len = c_int::try_from(sql.len()).map_err(|_| SqliteError::TooLarge)?;
        let mut stmt: *mut sqlite3_stmt = ptr::null_mut();
        let rc = unsafe {
            (self.api.prepare_v2)(
                self.raw,
                sql.as_ptr() as *const c_char,
                sql_len,
                &mut stmt,
                ptr::null_mut(),
            )
        };
        if rc != SQLITE_OK || stmt.is_null() {
            return Err(SqliteError::Sql {
                code: rc,
                message: unsafe { errmsg_str(self.api, self.raw) },
            });
        }
        Ok(SqliteStmt { db: self, raw: stmt })
    }

    pub fn execute(&self, sql: &str, params: &[SqlVal<'_>]) -> Result<(), SqliteError> {
        let mut stmt = self.prepare(sql)?;
        stmt.bind_all(params)?;
        let rc = stmt.step()?;
        if rc != SQLITE_DONE && rc != SQLITE_ROW {
            return Err(SqliteError::Sql {
                code: rc,
                message: unsafe { errmsg_str(self.api, self.raw) },
            });
        }
        Ok(())
    }

    pub fn last_insert_rowid(&self) -> i64 {
        unsafe { (self.api.last_insert_rowid)(self.raw) }
    }

    pub fn transaction<T>(&self, f: impl FnOnce(&Self) -> Result<T, SqliteError>) -> Result<T, SqliteError> {
        self.exec_batch("BEGIN IMMEDIATE;")?;
        match f(self) {
            Ok(v) => {
                self.exec_batch("COMMIT;")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.exec_batch("ROLLBACK;");
                Err(e)
            }
        }
    }

    pub fn backup_to(&self, dst: &SqliteDb) -> Result<(), SqliteError> {
        let main = CString::new("main").unwrap();
        let backup = unsafe { (self.api.backup_init)(dst.raw, main.as_ptr(), self.raw, main.as_ptr()) };
        if backup.is_null() {
            return Err(SqliteError::Sql {
                code: -1,
                message: unsafe { errmsg_str(self.api, dst.raw) },
            });
        }
        let step_rc = unsafe { (self.api.backup_step)(backup, -1) };
        let fin_rc = unsafe { (self.api.backup_finish)(backup) };
        if step_rc != SQLITE_DONE || fin_rc != SQLITE_OK {
            return Err(SqliteError::Sql {
                code: if fin_rc != SQLITE_OK { fin_rc } else { step_rc },
                message: unsafe { errmsg_str(self.api, dst.raw) },
            });
        }
        Ok(())
    }
}

impl Drop for SqliteDb {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                (self.api.close_v2)(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

pub struct SqliteStmt<'a> {
    db: &'a SqliteDb,
    raw: *mut sqlite3_stmt,
}

impl SqliteStmt<'_> {
    pub fn reset(&mut self) -> Result<(), SqliteError> {
        let rc1 = unsafe { (self.db.api.reset)(self.raw) };
        let rc2 = unsafe { (self.db.api.clear_bindings)(self.raw) };
        if rc1 != SQLITE_OK {
            return Err(SqliteError::Sql {
                code: rc1,
                message: unsafe { errmsg_str(self.db.api, self.db.raw) },
            });
        }
        if rc2 != SQLITE_OK {
            return Err(SqliteError::Sql {
                code: rc2,
                message: unsafe { errmsg_str(self.db.api, self.db.raw) },
            });
        }
        Ok(())
    }

    pub fn bind_all(&mut self, params: &[SqlVal<'_>]) -> Result<(), SqliteError> {
        for (i, val) in params.iter().enumerate() {
            let idx = (i + 1) as c_int;
            let rc = match val {
                SqlVal::Null => unsafe { (self.db.api.bind_null)(self.raw, idx) },
                SqlVal::Int(n) => unsafe { (self.db.api.bind_int64)(self.raw, idx, *n) },
                SqlVal::Real(f) => unsafe { (self.db.api.bind_double)(self.raw, idx, *f) },
                SqlVal::Text(s) => {
                    let s_len = c_int::try_from(s.len()).map_err(|_| SqliteError::TooLarge)?;
                    unsafe {
                        (self.db.api.bind_text)(
                            self.raw,
                            idx,
                            s.as_ptr() as *const c_char,
                            s_len,
                            sqlite_transient(),
                        )
                    }
                }
            };
            if rc != SQLITE_OK {
                return Err(SqliteError::Sql {
                    code: rc,
                    message: unsafe { errmsg_str(self.db.api, self.db.raw) },
                });
            }
        }
        Ok(())
    }

    pub fn step(&mut self) -> Result<c_int, SqliteError> {
        let rc = unsafe { (self.db.api.step)(self.raw) };
        if rc != SQLITE_ROW && rc != SQLITE_DONE {
            return Err(SqliteError::Sql {
                code: rc,
                message: unsafe { errmsg_str(self.db.api, self.db.raw) },
            });
        }
        Ok(rc)
    }

    pub fn col_text(&self, idx: c_int) -> String {
        unsafe {
            if (self.db.api.column_type)(self.raw, idx) == SQLITE_NULL {
                return String::new();
            }
            let ptr = (self.db.api.column_text)(self.raw, idx);
            let len = (self.db.api.column_bytes)(self.raw, idx);
            if ptr.is_null() || len <= 0 {
                return String::new();
            }
            let slice = std::slice::from_raw_parts(ptr, len as usize);
            String::from_utf8_lossy(slice).into_owned()
        }
    }

    pub fn col_i64(&self, idx: c_int) -> i64 {
        unsafe { (self.db.api.column_int64)(self.raw, idx) }
    }

    pub fn col_opt_i64(&self, idx: c_int) -> Option<i64> {
        unsafe {
            if (self.db.api.column_type)(self.raw, idx) == SQLITE_NULL {
                None
            } else {
                Some((self.db.api.column_int64)(self.raw, idx))
            }
        }
    }

    pub fn col_f64(&self, idx: c_int) -> f64 {
        unsafe { (self.db.api.column_double)(self.raw, idx) }
    }
}

impl Drop for SqliteStmt<'_> {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                (self.db.api.finalize)(self.raw);
            }
            self.raw = ptr::null_mut();
        }
    }
}

unsafe fn errmsg_str(api: &SqliteApi, raw: *mut sqlite3) -> String {
    let p = unsafe { (api.errmsg)(raw) };
    if p.is_null() {
        String::from("unknown sqlite3 error")
    } else {
        unsafe { CStr::from_ptr(p).to_string_lossy().into_owned() }
    }
}
