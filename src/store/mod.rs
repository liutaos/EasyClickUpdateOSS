//! Local application registry backed by SQLite.
//! Each app references one storage profile by id (many apps may share a
//! profile; one app never spans two profiles).

use anyhow::Result;
use rusqlite::{Connection, params};

#[derive(Debug, Clone)]
pub struct AppEntry {
    pub id: i64,
    pub name: String,
    pub hot_path: String,
    pub force_path: String,
    pub remote_prefix: String,
    pub profile_id: i64,
    /// Latest successfully published version (client numeric protocol).
    pub version: String,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &std::path::Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS apps (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                hot_path TEXT NOT NULL DEFAULT '',
                force_path TEXT NOT NULL DEFAULT '',
                remote_prefix TEXT NOT NULL DEFAULT '',
                profile_id INTEGER NOT NULL DEFAULT 1,
                version TEXT NOT NULL DEFAULT ''
            )",
            [],
        )?;
        // Migrate databases created before profiles / version tracking existed.
        let cols: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(apps)")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if !cols.iter().any(|c| c == "profile_id") {
            conn.execute(
                "ALTER TABLE apps ADD COLUMN profile_id INTEGER NOT NULL DEFAULT 1",
                [],
            )?;
        }
        if !cols.iter().any(|c| c == "version") {
            conn.execute(
                "ALTER TABLE apps ADD COLUMN version TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        Ok(Self { conn })
    }

    pub fn list(&self) -> Result<Vec<AppEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, hot_path, force_path, remote_prefix, profile_id, version FROM apps ORDER BY id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AppEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                hot_path: row.get(2)?,
                force_path: row.get(3)?,
                remote_prefix: row.get(4)?,
                profile_id: row.get(5)?,
                version: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn add(
        &self,
        name: &str,
        hot_path: &str,
        force_path: &str,
        remote_prefix: &str,
        profile_id: i64,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO apps (name, hot_path, force_path, remote_prefix, profile_id)
             VALUES (?1,?2,?3,?4,?5)",
            params![name, hot_path, force_path, remote_prefix, profile_id],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update(&self, entry: &AppEntry) -> Result<()> {
        self.conn.execute(
            "UPDATE apps SET name=?1, hot_path=?2, force_path=?3, remote_prefix=?4, profile_id=?5
             WHERE id=?6",
            params![
                entry.name,
                entry.hot_path,
                entry.force_path,
                entry.remote_prefix,
                entry.profile_id,
                entry.id
            ],
        )?;
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM apps WHERE id=?1", params![id])?;
        Ok(())
    }

    /// Record the latest successfully published version for an app.
    pub fn set_version(&self, id: i64, version: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE apps SET version=?1 WHERE id=?2",
            params![version, id],
        )?;
        Ok(())
    }

    /// Number of apps currently pointing at a profile. Used to block deleting
    /// a profile that is still in use.
    pub fn count_for_profile(&self, profile_id: i64) -> Result<usize> {
        let n: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM apps WHERE profile_id=?1",
            params![profile_id],
            |row| row.get(0),
        )?;
        Ok(n as usize)
    }
}
