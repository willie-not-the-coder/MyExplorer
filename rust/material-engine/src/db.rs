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
use std::sync::atomic::{AtomicBool, Ordering};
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
static STARTUP_SNAPSHOT_RUNNING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static READER: RefCell<Option<Connection>> = const { RefCell::new(None) };
}

/// Opens (or creates) the database and starts the writer thread.
///
/// Launch-critical work is deliberately small: schema setup and one saved
/// settings row. Legacy pin/recent migration, cache statistics, and cache
/// pruning run on workers so a large historical DB cannot block window startup.
pub fn init() -> Result<(), String> {
    let candidates = db_path_candidates();
    let mut last_err = String::new();
    for path in candidates {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match open_writer(&path) {
            Ok(mut conn) => {
                // Preserve the user's theme/window preferences before Settings::load,
                // but do not enumerate potentially large pin/recent/cache tables here.
                import_legacy_settings(&mut conn, &path);
                let (tx, rx) = unbounded();
                std::thread::Builder::new()
                    .name("db-writer".into())
                    .spawn(move || writer_loop(conn, rx))
                    .map_err(|e| e.to_string())?;
                let _ = DB.set(Db { path: path.clone(), tx });
                crate::startup::log(format!("database opened at {}", path.display()));

                // Delay list/cache reads until after the first visible frame.
                // In particular, Home's recent list and Windows known-folder
                // discovery can touch slow redirected/network locations.
                schedule_startup_snapshot(Duration::from_millis(650));
                return Ok(());
            }
            Err(e) => last_err = format!("{}: {}", path.display(), e),
        }
    }
    Err(last_err)
}

/// Schedule the non-critical startup snapshot without blocking the UI thread.
/// A single worker coalesces initial-load and Home-refresh requests.
pub fn schedule_startup_snapshot(delay: Duration) {
    if STARTUP_SNAPSHOT_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("db-startup-snapshot".into())
        .spawn(move || {
            if !delay.is_zero() {
                std::thread::sleep(delay);
            }
            if let Some(path) = DB.get().map(|db| db.path.clone()) {
                import_legacy_lists(&path);
            }
            let stored_pins = get_pins().unwrap_or_default();
            let pins = if stored_pins.is_empty() {
                crate::fs::known::known_folders()
                    .iter()
                    .map(|folder| folder.path.to_string_lossy().into_owned())
                    .collect()
            } else {
                stored_pins
            };
            let recent = get_recent(40);
            // Jobs are small but may be locked while another instance is
            // exiting, so read them on this worker along with recents.
            let jobs = get_jobs();
            let thumb_count = thumb_count();
            crate::events::emit(crate::events::AppEvent::DbStartupData {
                pins,
                recent,
                thumb_count,
                jobs,
            });
            STARTUP_SNAPSHOT_RUNNING.store(false, Ordering::Release);
        })
        .map_err(|error| {
            STARTUP_SNAPSHOT_RUNNING.store(false, Ordering::Release);
            crate::startup::log(format!("could not spawn DB startup snapshot worker: {error}"));
        });
}

/// Writable candidates are MyExplorer-owned locations only. Never open the
/// previous product's database as the active writer merely because a preferred
/// MyExplorer directory is unavailable; legacy databases are read-only imports.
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

    let mut unique = Vec::new();
    for path in paths {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    unique
}

/// Small synchronous compatibility import needed so existing preferences are
/// applied to the first window. It reads only one bounded JSON value.
fn import_legacy_settings(target: &mut Connection, target_path: &Path) {
    let has_settings = target
        .query_row("SELECT 1 FROM settings WHERE key='settings.v1' LIMIT 1", [], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some();
    if has_settings {
        return;
    }

    for source_path in legacy_source_candidates(target_path) {
        if !source_path.is_file() {
            continue;
        }
        let source = match Connection::open_with_flags(
            &source_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            Ok(conn) => conn,
            Err(error) => {
                crate::startup::log(format!("legacy settings DB skipped {}: {error}", source_path.display()));
                continue;
            }
        };
        let _ = source.busy_timeout(Duration::from_millis(80));
        let _ = source.execute_batch("PRAGMA query_only=ON;");
        let old_settings: Option<String> = source
            .query_row(
                "SELECT value FROM settings WHERE key='settings.v1' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None);
        if let Some(value) = old_settings.filter(|value| value.len() <= 1_048_576) {
            match target.execute(
                "INSERT OR IGNORE INTO settings(key,value) VALUES('settings.v1',?1)",
                params![value],
            ) {
                Ok(1) => {
                    crate::startup::log(format!("imported legacy settings from {}", source_path.display()));
                    break;
                }
                Ok(_) => {}
                Err(error) => crate::startup::log(format!("legacy settings import skipped: {error}")),
            }
        }
    }
}

/// Background migration for pins and recent files. No thumbnail, directory,
/// or search-index cache rows are ever copied from the old product DB.
fn import_legacy_lists(target_path: &Path) {
    let mut target = match Connection::open(target_path) {
        Ok(conn) => conn,
        Err(error) => {
            crate::startup::log(format!("legacy list import could not open target DB: {error}"));
            return;
        }
    };
    let _ = target.busy_timeout(Duration::from_millis(500));

    let has_pins = target
        .query_row("SELECT 1 FROM pins LIMIT 1", [], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some();
    let has_recent = target
        .query_row("SELECT 1 FROM recent LIMIT 1", [], |_| Ok(()))
        .optional()
        .ok()
        .flatten()
        .is_some();
    if has_pins && has_recent {
        return;
    }

    for source_path in legacy_source_candidates(target_path) {
        if !source_path.is_file() {
            continue;
        }
        let source = match Connection::open_with_flags(
            &source_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            Ok(conn) => conn,
            Err(error) => {
                crate::startup::log(format!("legacy lists DB skipped {}: {error}", source_path.display()));
                continue;
            }
        };
        let _ = source.busy_timeout(Duration::from_millis(300));
        let _ = source.execute_batch("PRAGMA query_only=ON;");
        let mut imported_pins = 0usize;
        let mut imported_recent = 0usize;

        if !has_pins {
            if let Ok(mut statement) = source.prepare("SELECT path FROM pins ORDER BY pos LIMIT 500") {
                if let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0)) {
                    for path in rows.flatten() {
                        imported_pins += target
                            .execute(
                                "INSERT OR IGNORE INTO pins(path,pos) VALUES(?1,?2)",
                                params![path, imported_pins as i64],
                            )
                            .unwrap_or(0);
                    }
                }
            }
        }

        if !has_recent {
            // rowid order is index-backed and avoids a full sort of old recent
            // records on the worker thread when the legacy table has no ts index.
            if let Ok(mut statement) = source.prepare("SELECT path,ts,is_dir FROM recent ORDER BY rowid DESC LIMIT 200") {
                if let Ok(rows) = statement.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))
                }) {
                    for row in rows.flatten() {
                        imported_recent += target
                            .execute(
                                "INSERT OR IGNORE INTO recent(path,ts,is_dir) VALUES(?1,?2,?3)",
                                params![row.0, row.1, row.2],
                            )
                            .unwrap_or(0);
                    }
                }
            }
        }

        if imported_pins + imported_recent > 0 {
            crate::startup::log(format!(
                "imported legacy lists from {} (pins={}, recent={}); cache will be regenerated",
                source_path.display(), imported_pins, imported_recent
            ));
            break;
        }
    }
}

fn legacy_source_candidates(target: &Path) -> Vec<PathBuf> {
    let mut paths = legacy_paths_for(target);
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
    paths.retain(|path| path != target);
    let mut unique = Vec::new();
    for path in paths {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    unique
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

fn open_writer(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_millis(500))?;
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
    // Build/repair potentially large cache indexes on the writer thread, never
    // on the GUI startup thread.
    let _ = conn.execute_batch("CREATE INDEX IF NOT EXISTS thumbs_atime ON thumbs(atime);");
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
            let _ = conn.busy_timeout(Duration::from_millis(120));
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
mod legacy_import_tests {
    use super::{import_legacy_lists, import_legacy_settings, open_writer};
    use rusqlite::{Connection, OptionalExtension};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(name: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        std::env::temp_dir().join(format!("myexplorer-db-{name}-{}-{nonce}", std::process::id()))
    }

    #[test]
    fn imports_preferences_without_copying_large_cache_tables() {
        let root = temp_root("bounded-legacy-import");
        std::fs::create_dir_all(&root).unwrap();
        let legacy_path = root.join("FileExplorerNext.db");
        let target_path = root.join("MyExplorer.db");
        {
            let legacy = Connection::open(&legacy_path).unwrap();
            legacy.execute_batch(
                "CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO settings(key,value) VALUES('settings.v1','{\"theme\":\"Dark\"}');
                 CREATE TABLE pins(path TEXT PRIMARY KEY, pos INTEGER NOT NULL);
                 INSERT INTO pins(path,pos) VALUES('C:/Pinned',0);
                 CREATE TABLE recent(path TEXT PRIMARY KEY, ts INTEGER NOT NULL, is_dir INTEGER NOT NULL);
                 INSERT INTO recent(path,ts,is_dir) VALUES('C:/Recent',123,1);
                 CREATE TABLE thumbs(path TEXT PRIMARY KEY, data BLOB NOT NULL);
                 INSERT INTO thumbs(path,data) VALUES('large-cache-placeholder',zeroblob(1048576));"
            ).unwrap();
        }
        let mut target = open_writer(&target_path).unwrap();
        import_legacy_settings(&mut target, &target_path);
        drop(target);
        import_legacy_lists(&target_path);
        let mut target = Connection::open(&target_path).unwrap();
        let settings: Option<String> = target.query_row(
            "SELECT value FROM settings WHERE key='settings.v1'", [], |row| row.get(0)
        ).optional().unwrap();
        assert_eq!(settings.as_deref(), Some("{\"theme\":\"Dark\"}"));
        let pin: String = target.query_row("SELECT path FROM pins ORDER BY pos LIMIT 1", [], |row| row.get(0)).unwrap();
        assert_eq!(pin, "C:/Pinned");
        let recent: String = target.query_row("SELECT path FROM recent ORDER BY ts DESC LIMIT 1", [], |row| row.get(0)).unwrap();
        assert_eq!(recent, "C:/Recent");
        let cache_tables_empty: i64 = target.query_row("SELECT COUNT(*) FROM thumbs", [], |row| row.get(0)).unwrap();
        assert_eq!(cache_tables_empty, 0, "large cache data must not be copied during startup");
        assert!(legacy_path.exists(), "legacy database must remain untouched");
        drop(target);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn existing_current_settings_are_not_overwritten_by_legacy_import() {
        let root = temp_root("existing-settings");
        std::fs::create_dir_all(&root).unwrap();
        let legacy_path = root.join("FileExplorerNext.db");
        let target_path = root.join("MyExplorer.db");
        {
            let legacy = Connection::open(&legacy_path).unwrap();
            legacy.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL); INSERT INTO settings(key,value) VALUES('settings.v1','legacy');").unwrap();
        }
        let mut target = open_writer(&target_path).unwrap();
        target.execute("INSERT INTO settings(key,value) VALUES('settings.v1','current')", []).unwrap();
        import_legacy_settings(&mut target, &target_path);
        drop(target);
        import_legacy_lists(&target_path);
        let mut target = Connection::open(&target_path).unwrap();
        let value: String = target.query_row("SELECT value FROM settings WHERE key='settings.v1'", [], |row| row.get(0)).unwrap();
        assert_eq!(value, "current");
        drop(target);
        let _ = std::fs::remove_dir_all(root);
    }
}
