use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

pub struct TranslationCache {
    conn: Mutex<Connection>,
}

impl TranslationCache {
    pub fn open<P: AsRef<Path>>(db_path: P) -> Result<Self, String> {
        if let Some(parent) = db_path.as_ref().parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS translations (
                game_id TEXT NOT NULL,
                source_hash TEXT NOT NULL,
                target_lang TEXT NOT NULL,
                source_text TEXT NOT NULL,
                translated_text TEXT NOT NULL,
                provider TEXT NOT NULL,
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (game_id, source_hash, target_lang)
            );",
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn hash_text(text: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(text.as_bytes());
        hex::encode(hasher.finalize())
    }

    pub fn get(&self, game_id: &str, source: &str, target_lang: &str) -> Option<String> {
        let hash = Self::hash_text(source);
        let conn = self.conn.lock().ok()?;
        conn.query_row(
            "SELECT translated_text FROM translations WHERE game_id = ?1 AND source_hash = ?2 AND target_lang = ?3",
            params![game_id, hash, target_lang],
            |row| row.get(0),
        )
        .ok()
    }

    pub fn put(
        &self,
        game_id: &str,
        source: &str,
        translated: &str,
        target_lang: &str,
        provider: &str,
    ) -> Result<(), String> {
        let hash = Self::hash_text(source);
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO translations (game_id, source_hash, target_lang, source_text, translated_text, provider, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, CURRENT_TIMESTAMP)
             ON CONFLICT(game_id, source_hash, target_lang)
             DO UPDATE SET translated_text = excluded.translated_text, provider = excluded.provider, updated_at = CURRENT_TIMESTAMP",
            params![game_id, hash, target_lang, source, translated, provider],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 单事务批量写入，彻底消除批量预翻译时逐条 fsync 导致的性能瓶颈
    pub fn put_batch(
        &self,
        game_id: &str,
        target_lang: &str,
        provider: &str,
        items: &[(String, String)],
    ) -> Result<usize, String> {
        if items.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut count = 0usize;
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO translations (game_id, source_hash, target_lang, source_text, translated_text, provider, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, CURRENT_TIMESTAMP)
                     ON CONFLICT(game_id, source_hash, target_lang)
                     DO UPDATE SET translated_text = excluded.translated_text, provider = excluded.provider, updated_at = CURRENT_TIMESTAMP",
                )
                .map_err(|e| e.to_string())?;
            for (src, dst) in items {
                if !src.is_empty() && !dst.is_empty() {
                    let hash = Self::hash_text(src);
                    stmt.execute(params![game_id, hash, target_lang, src, dst, provider])
                        .map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(count)
    }

    pub fn export_json(&self, game_id: &str, target_lang: &str) -> Result<HashMap<String, String>, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare("SELECT source_text, translated_text FROM translations WHERE game_id = ?1 AND target_lang = ?2")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![game_id, target_lang], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;

        let mut map = HashMap::new();
        for row in rows {
            let (k, v) = row.map_err(|e| e.to_string())?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn import_json(
        &self,
        game_id: &str,
        target_lang: &str,
        entries: HashMap<String, String>,
    ) -> Result<usize, String> {
        let mut conn = self.conn.lock().map_err(|e| e.to_string())?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut count = 0usize;
        {
            let mut stmt = tx
                .prepare_cached(
                    "INSERT INTO translations (game_id, source_hash, target_lang, source_text, translated_text, provider, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, CURRENT_TIMESTAMP)
                     ON CONFLICT(game_id, source_hash, target_lang)
                     DO UPDATE SET translated_text = excluded.translated_text, provider = excluded.provider, updated_at = CURRENT_TIMESTAMP",
                )
                .map_err(|e| e.to_string())?;
            for (src, dst) in entries {
                if !src.is_empty() && !dst.is_empty() {
                    let hash = Self::hash_text(&src);
                    stmt.execute(params![game_id, hash, target_lang, src, dst, "manual_import"])
                        .map_err(|e| e.to_string())?;
                    count += 1;
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(count)
    }

    pub fn clear_game(&self, game_id: &str) -> Result<usize, String> {
        let conn = self.conn.lock().map_err(|e| e.to_string())?;
        let affected = conn
            .execute(
                "DELETE FROM translations WHERE game_id = ?1",
                params![game_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(affected)
    }
}
