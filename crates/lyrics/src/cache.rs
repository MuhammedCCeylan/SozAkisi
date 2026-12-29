use rusqlite::{params, Connection};
use sozakisi_core::LyricDocument;
use std::path::Path;

pub struct LyricCache {
    conn: Connection,
}

impl LyricCache {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path).map_err(|e| format!("SQLite açılamadı: {e}"))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS lyrics_cache (
                track_key TEXT PRIMARY KEY,
                source TEXT NOT NULL,
                is_user_custom INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );",
        )
        .map_err(|e| format!("SQLite şema hatası: {e}"))?;
        Ok(Self { conn })
    }

    pub fn get(&self, track_key: &str) -> Option<LyricDocument> {
        let mut stmt = self
            .conn
            .prepare("SELECT payload_json FROM lyrics_cache WHERE track_key = ?1")
            .ok()?;
        let raw: String = stmt.query_row(params![track_key], |r| r.get(0)).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn put(&self, doc: &LyricDocument) -> Result<(), String> {
        let json = serde_json::to_string(doc).map_err(|e| e.to_string())?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.conn
            .execute(
                "INSERT INTO lyrics_cache (track_key, source, is_user_custom, payload_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(track_key) DO UPDATE SET
                   source = excluded.source,
                   is_user_custom = excluded.is_user_custom,
                   payload_json = excluded.payload_json,
                   updated_at = excluded.updated_at",
                params![doc.track_key, doc.source, doc.is_user_custom as i32, json, now],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn remove(&self, track_key: &str) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM lyrics_cache WHERE track_key = ?1", params![track_key])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn clear_all(&self) -> Result<usize, String> {
        let count = self
            .conn
            .execute("DELETE FROM lyrics_cache WHERE is_user_custom = 0", [])
            .map_err(|e| e.to_string())?;
        Ok(count)
    }
}
