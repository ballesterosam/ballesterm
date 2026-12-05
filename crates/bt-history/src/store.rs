//! Almacén SQLite (§6.8): un fichero, WAL, esquema versionado con `user_version`.

use std::path::Path;

use rusqlite::{params, Connection};

pub use rusqlite::Error;
pub type Result<T> = rusqlite::Result<T>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub command: String,
    pub cwd: String,
    pub exit_code: Option<i32>,
    /// Milisegundos desde la época Unix.
    pub started_at: i64,
    pub duration_ms: i64,
    pub pane_id: String,
    pub shell: String,
}

pub struct Store {
    conn: Connection,
}

const SCHEMA_VERSION: i32 = 1;

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(conn)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        let s = Self { conn };
        s.migrate()?;
        Ok(s)
    }

    fn migrate(&self) -> Result<()> {
        let v: i32 = self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if v < 1 {
            self.conn.execute_batch(
                "BEGIN;
                 CREATE TABLE IF NOT EXISTS commands(
                     id INTEGER PRIMARY KEY,
                     command TEXT NOT NULL,
                     cwd TEXT NOT NULL DEFAULT '',
                     exit_code INTEGER,
                     started_at INTEGER NOT NULL,
                     duration_ms INTEGER NOT NULL DEFAULT 0,
                     pane_id TEXT NOT NULL DEFAULT '',
                     shell TEXT NOT NULL DEFAULT ''
                 );
                 CREATE INDEX IF NOT EXISTS commands_command ON commands(command);
                 CREATE INDEX IF NOT EXISTS commands_cwd_started ON commands(cwd, started_at);
                 CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 COMMIT;",
            )?;
        }
        if v < SCHEMA_VERSION {
            self.conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i32> {
        self.conn.pragma_query_value(None, "user_version", |r| r.get(0))
    }

    pub fn add(&self, e: &Entry) -> Result<()> {
        self.conn.execute(
            "INSERT INTO commands(command, cwd, exit_code, started_at, duration_ms, pane_id, shell) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![e.command, e.cwd, e.exit_code, e.started_at, e.duration_ms, e.pane_id, e.shell],
        )?;
        Ok(())
    }

    pub fn add_many(&mut self, entries: &[Entry]) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare(
                "INSERT INTO commands(command, cwd, exit_code, started_at, duration_ms, pane_id, shell) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )?;
            for e in entries {
                st.execute(params![e.command, e.cwd, e.exit_code, e.started_at, e.duration_ms, e.pane_id, e.shell])?;
            }
        }
        tx.commit()
    }

    /// Las `limit` entradas más recientes, de la más antigua a la más reciente.
    pub fn recent(&self, limit: usize) -> Result<Vec<Entry>> {
        let mut st = self.conn.prepare(
            "SELECT command, cwd, exit_code, started_at, duration_ms, pane_id, shell FROM commands ORDER BY started_at DESC, id DESC LIMIT ?1",
        )?;
        let mut v: Vec<Entry> = st
            .query_map([limit as i64], |r| {
                Ok(Entry {
                    command: r.get(0)?,
                    cwd: r.get(1)?,
                    exit_code: r.get(2)?,
                    started_at: r.get(3)?,
                    duration_ms: r.get(4)?,
                    pane_id: r.get(5)?,
                    shell: r.get(6)?,
                })
            })?
            .collect::<Result<_>>()?;
        v.reverse();
        Ok(v)
    }

    pub fn count(&self) -> Result<usize> {
        self.conn.query_row("SELECT COUNT(*) FROM commands", [], |r| r.get::<_, i64>(0)).map(|n| n as usize)
    }

    /// Deja como mucho `max` entradas (las más recientes). Devuelve las borradas.
    pub fn prune(&self, max: usize) -> Result<usize> {
        self.conn.execute(
            "DELETE FROM commands WHERE id NOT IN (SELECT id FROM commands ORDER BY started_at DESC, id DESC LIMIT ?1)",
            [max as i64],
        )
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        match self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)) {
            Ok(v) => Ok(Some(v)),
            Err(Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT INTO meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [key, value])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn entry(cmd: &str, cwd: &str, t: i64) -> Entry {
        Entry { command: cmd.into(), cwd: cwd.into(), exit_code: Some(0), started_at: t, duration_ms: 5, pane_id: "p".into(), shell: "zsh".into() }
    }

    #[test]
    fn migracion_y_ciclo() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.schema_version().unwrap(), 1);
        s.add(&entry("ls", "/a", 1)).unwrap();
        s.add(&entry("pwd", "/b", 2)).unwrap();
        let r = s.recent(10).unwrap();
        assert_eq!(r.iter().map(|e| e.command.as_str()).collect::<Vec<_>>(), ["ls", "pwd"]);
        assert_eq!(s.count().unwrap(), 2);
    }

    #[test]
    fn migrar_dos_veces_es_inocuo() {
        let dir = std::env::temp_dir().join(format!("bt-hist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("h.db");
        {
            let s = Store::open(&p).unwrap();
            s.add(&entry("ls", "/a", 1)).unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.schema_version().unwrap(), 1);
        assert_eq!(s.count().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn poda_conserva_lo_reciente() {
        let mut s = Store::in_memory().unwrap();
        s.add_many(&(0..10).map(|i| entry(&format!("c{i}"), "/", i)).collect::<Vec<_>>()).unwrap();
        assert_eq!(s.prune(3).unwrap(), 7);
        let r = s.recent(10).unwrap();
        assert_eq!(r.iter().map(|e| e.command.as_str()).collect::<Vec<_>>(), ["c7", "c8", "c9"]);
    }

    #[test]
    fn meta() {
        let s = Store::in_memory().unwrap();
        assert_eq!(s.meta("x").unwrap(), None);
        s.set_meta("x", "1").unwrap();
        s.set_meta("x", "2").unwrap();
        assert_eq!(s.meta("x").unwrap().as_deref(), Some("2"));
    }
}
