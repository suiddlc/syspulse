use std::fs::{self, File, TryLockError};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};

use crate::{Error, ProcessId, Result, Snapshot};

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS sessions (
        id INTEGER PRIMARY KEY,
        profile TEXT NOT NULL,
        started_at INTEGER NOT NULL,
        ended_at INTEGER
    );
    CREATE TABLE IF NOT EXISTS metrics (
        session_id INTEGER NOT NULL REFERENCES sessions(id),
        taken_at INTEGER NOT NULL,
        cpu_percent REAL NOT NULL,
        used_memory_bytes INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS metrics_session ON metrics(session_id);
    CREATE TABLE IF NOT EXISTS suspended (
        pid INTEGER NOT NULL,
        start_time INTEGER NOT NULL,
        name TEXT NOT NULL,
        PRIMARY KEY (pid, start_time)
    );
";

pub struct Store {
    db: Connection,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionSummary {
    pub profile: String,
    /// Fecha y hora local, ya con formato.
    pub started_at: String,
    /// `None` si sigue activa o SysPulse no llegó a cerrarla.
    pub duration: Option<Duration>,
    pub average_cpu_percent: Option<f64>,
    pub max_memory_bytes: Option<u64>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        create_dir(dir)?;
        Self::init(Connection::open(dir.join("syspulse.db"))?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(db: Connection) -> Result<Self> {
        db.execute_batch(SCHEMA)?;
        Ok(Self { db })
    }

    pub(crate) fn begin_session(&self, profile: &str, now: SystemTime) -> Result<i64> {
        self.db.execute(
            "INSERT INTO sessions (profile, started_at) VALUES (?1, ?2)",
            params![profile, seconds(now)],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub(crate) fn end_session(&self, id: i64, now: SystemTime) -> Result<()> {
        self.db.execute(
            "UPDATE sessions SET ended_at = ?2 WHERE id = ?1",
            params![id, seconds(now)],
        )?;
        Ok(())
    }

    pub(crate) fn add_metrics(&self, session: i64, snapshot: &Snapshot) -> Result<()> {
        self.db.execute(
            "INSERT INTO metrics VALUES (?1, ?2, ?3, ?4)",
            params![
                session,
                seconds(snapshot.taken_at),
                snapshot.cpu_percent,
                snapshot.used_memory_bytes as i64,
            ],
        )?;
        Ok(())
    }

    pub(crate) fn add_suspended(&self, id: ProcessId, name: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO suspended VALUES (?1, ?2, ?3)",
            params![id.pid, id.start_time as i64, name],
        )?;
        Ok(())
    }

    pub(crate) fn remove_suspended(&self, id: ProcessId) -> Result<()> {
        self.db.execute(
            "DELETE FROM suspended WHERE pid = ?1 AND start_time = ?2",
            params![id.pid, id.start_time as i64],
        )?;
        Ok(())
    }

    pub(crate) fn suspended(&self) -> Result<Vec<(ProcessId, String)>> {
        let mut query = self
            .db
            .prepare("SELECT pid, start_time, name FROM suspended ORDER BY pid")?;
        let rows = query.query_map([], |row| {
            let id = ProcessId {
                pid: row.get(0)?,
                start_time: row.get::<_, i64>(1)? as u64,
            };
            Ok((id, row.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    #[cfg(test)]
    pub(crate) fn metrics_count(&self) -> i64 {
        self.db
            .query_row("SELECT COUNT(*) FROM metrics", [], |row| row.get(0))
            .unwrap()
    }

    /// Las sesiones más recientes primero.
    pub fn history(&self, limit: u32) -> Result<Vec<SessionSummary>> {
        let mut query = self.db.prepare(
            "SELECT profile, strftime('%Y-%m-%d %H:%M', started_at, 'unixepoch', 'localtime'),
                    ended_at - started_at, AVG(cpu_percent), MAX(used_memory_bytes)
             FROM sessions LEFT JOIN metrics ON session_id = id
             GROUP BY id ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = query.query_map([limit], |row| {
            let duration: Option<i64> = row.get(2)?;
            Ok(SessionSummary {
                profile: row.get(0)?,
                started_at: row.get(1)?,
                // El reloj puede atrasarse durante la sesión.
                duration: duration.map(|s| Duration::from_secs(s.max(0) as u64)),
                average_cpu_percent: row.get(3)?,
                max_memory_bytes: row.get::<_, Option<i64>>(4)?.map(|b| b as u64),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// Impide que dos SysPulse actúen a la vez: el segundo creería que los
/// procesos suspendidos por el primero son restos de un cierre inesperado.
/// Windows libera el bloqueo aunque el programa termine de golpe.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(dir: &Path) -> Result<Self> {
        create_dir(dir)?;
        let path = dir.join("syspulse.lock");
        let error = |source| Error::DataDir {
            path: path.clone(),
            source,
        };
        let file = File::create(&path).map_err(error)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(Error::AlreadyRunning),
            Err(TryLockError::Error(source)) => Err(error(source)),
        }
    }
}

fn create_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).map_err(|source| Error::DataDir {
        path: dir.to_owned(),
        source,
    })
}

fn seconds(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_summarizes_each_session() {
        let store = Store::in_memory().unwrap();
        let start = UNIX_EPOCH + Duration::from_secs(1_000);
        let first = store.begin_session("juego", start).unwrap();
        for (cpu_percent, used_memory_bytes) in [(20.0, 5), (40.0, 9)] {
            let snapshot = Snapshot {
                taken_at: start,
                cpu_percent,
                used_memory_bytes,
                total_memory_bytes: 10,
                processes: Vec::new(),
            };
            store.add_metrics(first, &snapshot).unwrap();
        }
        store
            .end_session(first, start + Duration::from_secs(60))
            .unwrap();
        store.begin_session("trabajo", start).unwrap();

        let history = store.history(10).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].profile, "trabajo");
        assert_eq!(history[0].duration, None);
        assert_eq!(history[0].average_cpu_percent, None);
        // La hora depende de la zona del equipo.
        assert!(history[1].started_at.starts_with("19"));
        assert_eq!(history[1].duration, Some(Duration::from_secs(60)));
        assert_eq!(history[1].average_cpu_percent, Some(30.0));
        assert_eq!(history[1].max_memory_bytes, Some(9));
        assert_eq!(store.history(1).unwrap().len(), 1);
    }

    #[test]
    fn data_survives_reopening_and_only_one_instance_runs() {
        let dir = std::env::temp_dir().join(format!("syspulse-test-{}", std::process::id()));
        let id = ProcessId {
            pid: 7,
            start_time: 1,
        };

        let lock = InstanceLock::acquire(&dir).unwrap();
        Store::open(&dir)
            .unwrap()
            .add_suspended(id, "a.exe")
            .unwrap();
        let second = InstanceLock::acquire(&dir);
        assert!(matches!(second, Err(Error::AlreadyRunning)));
        drop(lock);
        assert!(InstanceLock::acquire(&dir).is_ok());
        let rows = Store::open(&dir).unwrap().suspended().unwrap();
        assert_eq!(rows, [(id, "a.exe".to_string())]);

        fs::remove_dir_all(&dir).unwrap();
    }
}
