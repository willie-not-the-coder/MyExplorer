//! SQLite storage living next to the executable (`MyExplorer.db`).
//!
//! * One dedicated writer thread batches all writes into transactions
//!   (WAL mode, so readers are never blocked).
//! * Every other thread gets its own lazily opened read-only connection.
//!
//! Stored data: settings, thumbnail cache, directory listing cache,
//! search index snapshots, pinned folders and recent files.

use crossbeam_channel::{unbounded, Receiver, Sender};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

pub const DB_FILE_NAME: &str = "MyExplorer.db";
const LEGACY_DB_FILE_NAME: &str = "FileExplorerNext.db";

pub enum DbCmd {
    PutThumb {
        path: String,
        mtime: i64,
        size: i64,
        w: u32,
        h: u32,
        data: Vec<u8>,
    },
    PutDirCache {
        path: String,
        mtime: i64,
        data: Vec<u8>,
    },
    SetSetting {
        key: String,
        value: String,
    },
    AddRecent {
        path: String,
        is_dir: bool,
        ts: i64,
    },
    RemoveRecent(String),
    ClearRecent,
    SetPins(Vec<String>),
    PutIndex {
        root: String,
        scanned: i64,
        count: i64,
        data: Vec<u8>,
    },
    DeleteIndex(String),
    ClearThumbs,
    PutJob {
        id: i64,
        is_move: bool,
        srcs: Vec<String>,
        dest: String,
    },
    DeleteJob(i64),
    /// Heartbeat of a running transfer (so another window doesn't offer to resume it).
    TouchJob(i64),
    ReleaseJob(i64),
    Flush(Sender<()>),
}

pub struct Db {
    path: PathBuf,
    tx: Sender<DbCmd>,
}

static DB: OnceLock<Db> = OnceLock::new();

thread_local! {
    static READER: RefCell<Option<Connection>> = const { RefCell::new(None) };
}

/// Opens (or creates) the database and starts the writer thread.
pub fn init() -> Result<(), String> {
    let candidates = db_path_candidates();
    let mut last_err = String::new();
    for path in candidates {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match open_writer(&path) {
            Ok(conn) => {
                let (tx, rx) = unbounded();
                std::thread::Builder::new()
                    .name("db-writer".into())
                    .spawn(move || writer_loop(conn, rx))
                    .map_err(|e| e.to_string())?;
                let _ = DB.set(Db { path, tx });
                return Ok(());
            }
            Err(e) => last_err = format!("{}: {}", path.display(), e),
        }
    }
    Err(last_err)
}

fn db_path_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(path) = std::env::var("MYEXPLORER_DB") {
        paths.push(PathBuf::from(path));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        paths.push(dir.join(DB_FILE_NAME));
    }
    if let Some(dir) = dirs::data_local_dir() {
        paths.push(dir.join("MyExplorer").join(DB_FILE_NAME));
    }
    paths.push(std::env::temp_dir().join(DB_FILE_NAME));

    // Compatibility fallback: migrate the first matching legacy database into
    // the highest-priority writable MyExplorer location. Stop after success:
    // copying the same potentially large SQLite cache into the executable,
    // AppData and temp directories in sequence needlessly blocks startup.
    migrate_first_legacy_store(&paths);

    // Explicit legacy override and prior installation locations are fallback
    // reads only; new writes use the MyExplorer database path where possible.
    if let Ok(path) = std::env::var("FEN_DB") {
        paths.push(PathBuf::from(path));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        paths.push(dir.join(LEGACY_DB_FILE_NAME));
    }
    if let Some(dir) = dirs::data_local_dir() {
        paths.push(dir.join("FileExplorerNext").join(LEGACY_DB_FILE_NAME));
    }
    paths.push(std::env::temp_dir().join(LEGACY_DB_FILE_NAME));
    paths
}


/// Migrate one legacy store at most. Candidate order is the same priority used
/// by open_writer, so the first successful migration is also the DB we open.
fn migrate_first_legacy_store(targets: &[PathBuf]) {
    'targets: for target in targets {
        if target.exists() {
            continue;
        }
        for legacy in legacy_paths_for(target) {
            if !legacy.is_file() {
                continue;
            }
            match migrate_legacy_database(&legacy, target) {
                Ok(()) => {
                    crate::startup::log(format!(
                        "legacy database migrated from {} to {}",
                        legacy.display(),
                        target.display()
                    ));
                    break 'targets;
                }
                Err(error) => crate::startup::log(format!(
                    "legacy database migration skipped for {}: {error}",
                    legacy.display()
                )),
            }
        }
    }
}

fn legacy_paths_for(target: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(parent) = target.parent() {
        paths.push(parent.join(LEGACY_DB_FILE_NAME));
        if parent.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("MyExplorer")) {
            if let Some(data_root) = parent.parent() {
                paths.push(data_root.join("FileExplorerNext").join(LEGACY_DB_FILE_NAME));
            }
        }
    }
    paths
}

fn migrate_legacy_database(source: &Path, target: &Path) -> Result<(), String> {
    if target.exists() { return Ok(()); }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let conn = Connection::open(source).map_err(|e| format!("open legacy database {}: {e}", source.display()))?;
    conn.busy_timeout(Duration::from_millis(900)).map_err(|e| e.to_string())?;
    // PASSIVE checkpoint avoids blocking an old process that may still have
    // a reader open. VACUUM INTO writes a consistent standalone copy.
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
    let escaped = target.to_string_lossy().replace('\'', "''");
    let sql = format!("VACUUM INTO '{escaped}'");
    if let Err(error) = conn.execute_batch(&sql) {
        let _ = std::fs::remove_file(target);
        return Err(format!("copy {} -> {}: {error}", source.display(), target.display()));
    }
    drop(conn);
    let valid = std::fs::metadata(target).map(|m| m.len() > 0).unwrap_or(false);
    if !valid {
        let _ = std::fs::remove_file(target);
        return Err(format!("migrated database {} is empty", target.display()));
    }
    Ok(())
}

fn open_writer(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA temp_store=MEMORY;
         PRAGMA cache_size=-32000;
         PRAGMA mmap_size=268435456;
         CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS thumbs(
            path TEXT PRIMARY KEY, mtime INTEGER NOT NULL, size INTEGER NOT NULL,
            w INTEGER NOT NULL, h INTEGER NOT NULL, data BLOB NOT NULL, atime INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS thumbs_atime ON thumbs(atime);
         CREATE TABLE IF NOT EXISTS dircache(
            path TEXT PRIMARY KEY, mtime INTEGER NOT NULL, scanned INTEGER NOT NULL, data BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS pins(path TEXT PRIMARY KEY, pos INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS recent(path TEXT PRIMARY KEY, ts INTEGER NOT NULL, is_dir INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS index_snapshots(
            root TEXT PRIMARY KEY, scanned INTEGER NOT NULL, count INTEGER NOT NULL, data BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS jobs(
            id INTEGER PRIMARY KEY, is_move INTEGER NOT NULL, srcs TEXT NOT NULL, dest TEXT NOT NULL, beat INTEGER NOT NULL);",
    )?;
    // Probe writability (read-only media, Program Files, ...).
    conn.execute(
        "INSERT OR REPLACE INTO settings(key, value) VALUES('__probe', '1')",
        [],
    )?;
    Ok(conn)
}

fn writer_loop(mut conn: Connection, rx: Receiver<DbCmd>) {
    prune_thumbs(&conn);
    while let Ok(first) = rx.recv() {
        // Batch everything that is already queued into one transaction.
        let mut batch = vec![first];
        while batch.len() < 512 {
            match rx.try_recv() {
                Ok(c) => batch.push(c),
                Err(_) => break,
            }
        }
        let mut flushes = Vec::new();
        let tx = match conn.transaction() {
            Ok(t) => t,
            Err(_) => continue,
        };
        for cmd in batch {
            let r = match cmd {
                DbCmd::PutThumb { path, mtime, size, w, h, data } => tx.execute(
                    "INSERT OR REPLACE INTO thumbs(path, mtime, size, w, h, data, atime) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![path, mtime, size, w, h, data, crate::util::now_unix()],
                ),
                DbCmd::PutDirCache { path, mtime, data } => tx.execute(
                    "INSERT OR REPLACE INTO dircache(path, mtime, scanned, data) VALUES(?1,?2,?3,?4)",
                    params![path, mtime, crate::util::now_unix(), data],
                ),
                DbCmd::SetSetting { key, value } => tx.execute(
                    "INSERT OR REPLACE INTO settings(key, value) VALUES(?1,?2)",
                    params![key, value],
                ),
                DbCmd::AddRecent { path, is_dir, ts } => tx
                    .execute(
                        "INSERT OR REPLACE INTO recent(path, ts, is_dir) VALUES(?1,?2,?3)",
                        params![path, ts, is_dir as i64],
                    )
                    .and_then(|_| {
                        tx.execute(
                            "DELETE FROM recent WHERE path NOT IN (SELECT path FROM recent ORDER BY ts DESC LIMIT 200)",
                            [],
                        )
                    }),
                DbCmd::RemoveRecent(path) => {
                    tx.execute("DELETE FROM recent WHERE path=?1", params![path])
                }
                DbCmd::ClearRecent => tx.execute("DELETE FROM recent", []),
                DbCmd::SetPins(pins) => tx.execute("DELETE FROM pins", []).and_then(|_| {
                    for (i, p) in pins.iter().enumerate() {
                        tx.execute(
                            "INSERT OR REPLACE INTO pins(path, pos) VALUES(?1,?2)",
                            params![p, i as i64],
                        )?;
                    }
                    Ok(0)
                }),
                DbCmd::PutIndex { root, scanned, count, data } => tx.execute(
                    "INSERT OR REPLACE INTO index_snapshots(root, scanned, count, data) VALUES(?1,?2,?3,?4)",
                    params![root, scanned, count, data],
                ),
                DbCmd::DeleteIndex(root) => {
                    tx.execute("DELETE FROM index_snapshots WHERE root=?1", params![root])
                }
                DbCmd::ClearThumbs => tx.execute("DELETE FROM thumbs", []),
                DbCmd::PutJob { id, is_move, srcs, dest } => tx.execute(
                    "INSERT OR REPLACE INTO jobs(id, is_move, srcs, dest, beat) VALUES(?1,?2,?3,?4,?5)",
                    params![id, is_move as i64, serde_json::to_string(&srcs).unwrap_or_default(), dest, crate::util::now_unix()],
                ),
                DbCmd::DeleteJob(id) => tx.execute("DELETE FROM jobs WHERE id=?1", params![id]),
                DbCmd::ReleaseJob(id) => tx.execute("UPDATE jobs SET beat=0 WHERE id=?1", params![id]),
                DbCmd::TouchJob(id) => tx.execute("UPDATE jobs SET beat=?2 WHERE id=?1", params![id, crate::util::now_unix()]),
                DbCmd::Flush(done) => {
                    flushes.push(done);
                    Ok(0)
                }
            };
            if let Err(e) = r {
                eprintln!("db write error: {e}");
            }
        }
        let _ = tx.commit();
        for f in flushes {
            let _ = f.send(());
        }
    }
}

/// Keeps the thumbnail cache bounded (oldest accessed entries are evicted).
fn prune_thumbs(conn: &Connection) {
    const MAX_THUMBS: i64 = 150_000;
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM thumbs", [], |r| r.get(0))
        .unwrap_or(0);
    if count > MAX_THUMBS {
        let _ = conn.execute(
            "DELETE FROM thumbs WHERE path IN (SELECT path FROM thumbs ORDER BY atime ASC LIMIT ?1)",
            params![count - MAX_THUMBS * 8 / 10],
        );
    }
    // Directory cache: keep the 5000 most recent listings.
    let _ = conn.execute(
        "DELETE FROM dircache WHERE path NOT IN (SELECT path FROM dircache ORDER BY scanned DESC LIMIT 5000)",
        [],
    );
}

pub fn send(cmd: DbCmd) {
    if let Some(db) = DB.get() {
        let _ = db.tx.send(cmd);
    }
}

pub fn path() -> Option<PathBuf> {
    DB.get().map(|d| d.path.clone())
}

/// Blocks until all queued writes are committed (used on exit).
pub fn flush() {
    if let Some(db) = DB.get() {
        let (tx, rx) = unbounded();
        if db.tx.send(DbCmd::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(3));
        }
    }
}

/// Runs `f` with this thread's read-only connection.
pub fn with_reader<R>(f: impl FnOnce(&Connection) -> rusqlite::Result<R>) -> Option<R> {
    let db = DB.get()?;
    READER.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let conn = Connection::open_with_flags(
                &db.path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .ok()?;
            let _ = conn.busy_timeout(Duration::from_secs(2));
            let _ = conn.execute_batch("PRAGMA mmap_size=268435456; PRAGMA cache_size=-8000;");
            *slot = Some(conn);
        }
        let conn = slot.as_ref()?;
        match f(conn) {
            Ok(r) => Some(r),
            Err(e) => {
                if !matches!(e, rusqlite::Error::QueryReturnedNoRows) {
                    eprintln!("db read error: {e}");
                }
                None
            }
        }
    })
}

// ---------------------------------------------------------------------------
// Typed helpers

pub fn get_setting(key: &str) -> Option<String> {
    with_reader(|c| {
        c.query_row("SELECT value FROM settings WHERE key=?1", params![key], |r| {
            r.get::<_, String>(0)
        })
        .optional()
    })
    .flatten()
}

pub fn set_setting(key: &str, value: String) {
    send(DbCmd::SetSetting {
        key: key.to_string(),
        value,
    });
}

pub struct CachedThumb {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

pub fn get_thumb(path: &str, mtime: i64, size: i64) -> Option<CachedThumb> {
    with_reader(|c| {
        let mut st = c.prepare_cached(
            "SELECT w, h, data FROM thumbs WHERE path=?1 AND mtime=?2 AND size=?3",
        )?;
        st.query_row(params![path, mtime, size], |r| {
            Ok(CachedThumb {
                w: r.get(0)?,
                h: r.get(1)?,
                data: r.get(2)?,
            })
        })
        .optional()
    })
    .flatten()
}

pub fn thumb_count() -> i64 {
    with_reader(|c| c.query_row("SELECT COUNT(*) FROM thumbs", [], |r| r.get(0))).unwrap_or(0)
}

pub fn get_dircache(path: &str) -> Option<(i64, Vec<u8>)> {
    with_reader(|c| {
        let mut st = c.prepare_cached("SELECT mtime, data FROM dircache WHERE path=?1")?;
        st.query_row(params![path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
    })
    .flatten()
}

pub fn get_pins() -> Option<Vec<String>> {
    with_reader(|c| {
        let mut st = c.prepare("SELECT path FROM pins ORDER BY pos")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(Result::ok).collect::<Vec<_>>())
    })
}

pub fn has_pins_table_rows() -> bool {
    with_reader(|c| c.query_row("SELECT COUNT(*) FROM pins", [], |r| r.get::<_, i64>(0)))
        .unwrap_or(0)
        > 0
}

pub struct RecentItem {
    pub path: String,
    pub ts: i64,
    pub is_dir: bool,
}

pub fn get_recent(limit: usize) -> Vec<RecentItem> {
    with_reader(|c| {
        let mut st = c.prepare("SELECT path, ts, is_dir FROM recent ORDER BY ts DESC LIMIT ?1")?;
        let rows = st.query_map(params![limit as i64], |r| {
            Ok(RecentItem {
                path: r.get(0)?,
                ts: r.get(1)?,
                is_dir: r.get::<_, i64>(2)? != 0,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect::<Vec<_>>())
    })
    .unwrap_or_default()
}

pub struct IndexSnapshot {
    pub root: String,
    pub scanned: i64,
    pub data: Vec<u8>,
}

pub fn get_index_snapshot(root: &str) -> Option<IndexSnapshot> {
    with_reader(|c| {
        c.query_row(
            "SELECT root, scanned, data FROM index_snapshots WHERE root=?1",
            params![root],
            |r| {
                Ok(IndexSnapshot {
                    root: r.get(0)?,
                    scanned: r.get(1)?,
                    data: r.get(2)?,
                })
            },
        )
        .optional()
    })
    .flatten()
}

pub fn db_file_size() -> u64 {
    path()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0)
}

/// A persisted file transfer (for resuming after a restart).
#[derive(Clone, Debug)]
pub struct Job {
    pub id: i64,
    pub is_move: bool,
    pub srcs: Vec<std::path::PathBuf>,
    pub dest: std::path::PathBuf,
}

pub fn get_jobs() -> Vec<Job> {
    with_reader(|c| {
        // Jobs still beating belong to a running instance (another window).
        let mut st = c.prepare("SELECT id, is_move, srcs, dest FROM jobs WHERE beat < ?1 ORDER BY id")?;
        let rows = st.query_map(params![crate::util::now_unix() - 20], |r| {
            let srcs: String = r.get(2)?;
            let srcs: Vec<String> = serde_json::from_str(&srcs).unwrap_or_default();
            Ok(Job {
                id: r.get(0)?,
                is_move: r.get::<_, i64>(1)? != 0,
                srcs: srcs.into_iter().map(std::path::PathBuf::from).collect(),
                dest: std::path::PathBuf::from(r.get::<_, String>(3)?),
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect::<Vec<_>>())
    })
    .unwrap_or_default()
}


#[cfg(test)]
mod legacy_migration_tests {
    use super::migrate_legacy_database;
    use rusqlite::{Connection, OptionalExtension};
    use std::time::{SystemTime, UNIX_EPOCH};


    #[test]
    fn only_first_legacy_database_is_migrated_during_startup() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("myexplorer-db-first-migration-{}-{nonce}", std::process::id()));
        let first_dir = root.join("first");
        let second_dir = root.join("second");
        std::fs::create_dir_all(&first_dir).unwrap();
        std::fs::create_dir_all(&second_dir).unwrap();
        for dir in [&first_dir, &second_dir] {
            let conn = Connection::open(dir.join("FileExplorerNext.db")).unwrap();
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL); INSERT INTO settings(key,value) VALUES('theme','Dark');").unwrap();
        }
        let targets = [first_dir.join("MyExplorer.db"), second_dir.join("MyExplorer.db")];
        super::migrate_first_legacy_store(&targets);
        assert!(targets[0].is_file(), "highest-priority store should be migrated");
        assert!(!targets[1].exists(), "startup must not duplicate the same legacy database into later stores");
        assert!(first_dir.join("FileExplorerNext.db").exists());
        assert!(second_dir.join("FileExplorerNext.db").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn legacy_database_migration_preserves_settings() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("myexplorer-db-migration-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("FileExplorerNext.db");
        let target = dir.join("MyExplorer.db");
        {
            let conn = Connection::open(&source).unwrap();
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL); INSERT INTO settings(key,value) VALUES('theme','Dark');").unwrap();
        }
        migrate_legacy_database(&source, &target).unwrap();
        let conn = Connection::open(&target).unwrap();
        let value: Option<String> = conn.query_row("SELECT value FROM settings WHERE key='theme'", [], |row| row.get(0)).optional().unwrap();
        assert_eq!(value.as_deref(), Some("Dark"));
        assert!(source.exists(), "legacy database remains intact until the user confirms the new app works");
        drop(conn);
        let _ = std::fs::remove_dir_all(dir);
    }
}
