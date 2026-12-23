//! Local SQLite store: settings, font keys and history.
//!
//! The database lives in the app data folder (`uncapture.db`). Nothing leaves
//! the machine. Schema changes go through `PRAGMA user_version` migrations.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use uncapture_core::document::DocumentOptions;
use uncapture_core::mark::SiteSettings;
use uncapture_core::social::SocialOptions;

/// Oldest entries beyond this are pruned.
const HISTORY_LIMIT: i64 = 500;

const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE font_keys (
        id         INTEGER PRIMARY KEY,
        code       TEXT NOT NULL UNIQUE,
        label      TEXT NOT NULL DEFAULT '',
        created_at INTEGER NOT NULL
    );
    CREATE TABLE history (
        id         INTEGER PRIMARY KEY,
        mode       TEXT NOT NULL CHECK (mode IN ('social', 'web', 'document')),
        created_at INTEGER NOT NULL,
        title      TEXT NOT NULL,
        input      TEXT NOT NULL,
        output     TEXT NOT NULL,
        family     TEXT,
        style      TEXT,
        font       BLOB,
        key_label  TEXT,
        stats      TEXT NOT NULL DEFAULT '{}'
    );
    CREATE INDEX history_created ON history (created_at DESC);",
];

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub struct Db {
    conn: Connection,
}

/// Text sizes the UI offers, in percent (matches TEXT_SIZES in ui/app.js).
pub const TEXT_SIZES: [u16; 7] = [80, 90, 100, 110, 120, 135, 150];

/// Longest wording for the plain text button.
pub const READER_LABEL_CHARS: usize = 80;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    /// Interface text size in percent, one of TEXT_SIZES.
    pub text_size: u16,
    pub last_view: String,
    pub keep_history: bool,
    pub notice_enabled: bool,
    pub notice_text: String,
    pub keys_enabled: bool,
    pub selected_key: Option<i64>,
    pub web_style: String,
    /// Time split for web texts: 0 (off), 2 or 3 frames.
    pub web_frames: u8,
    /// Put a plain text button above web texts.
    pub web_reader: bool,
    pub reader_label: String,
    pub social: SocialOptions,
    pub document: DocumentOptions,
    /// The "Your site" page (Mark files and Gate). The gate secret is kept separately.
    pub site: SiteSettings,
    pub template_path: Option<String>,
    pub draft_social: String,
    pub draft_web: String,
}

#[derive(Clone, Debug)]
pub struct KeyRow {
    pub id: i64,
    pub code: String,
    pub label: String,
    pub created_at: i64,
}

pub struct NewHistory<'a> {
    pub mode: &'a str,
    pub title: String,
    pub input: &'a str,
    pub output: &'a str,
    pub family: Option<&'a str>,
    pub style: Option<&'a str>,
    pub font: Option<&'a [u8]>,
    pub key_label: Option<String>,
    pub stats: serde_json::Value,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    pub id: i64,
    pub mode: String,
    pub created_at: i64,
    pub title: String,
    pub key_label: Option<String>,
    pub stats: serde_json::Value,
}

#[derive(Clone, Debug)]
pub struct HistoryFull {
    pub row: HistoryRow,
    pub input: String,
    pub output: String,
    pub family: Option<String>,
    pub style: Option<String>,
    pub font: Option<Vec<u8>>,
}

fn flag(value: Option<String>, default: bool) -> bool {
    value.map_or(default, |v| v == "1")
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 3000;")?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn in_memory() -> rusqlite::Result<Self> {
        let db = Self { conn: Connection::open_in_memory()? };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> rusqlite::Result<()> {
        let version: usize = self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
            tx.commit()?;
        }
        Ok(())
    }

    // ---- settings ---------------------------------------------------------

    pub fn get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set(&self, key: &str, value: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn remove(&self, key: &str) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        let selected_key = self.get("selected_key").and_then(|v| v.parse().ok()).filter(|&id| self.key_code(id).is_some());
        Settings {
            theme: self.get("theme").filter(|t| matches!(t.as_str(), "light" | "dark")).unwrap_or_else(|| "system".into()),
            text_size: self.get("text_size").and_then(|v| v.parse().ok()).filter(|n| TEXT_SIZES.contains(n)).unwrap_or(100),
            last_view: self.get("last_view").unwrap_or_else(|| "social".into()),
            keep_history: flag(self.get("keep_history"), true),
            notice_enabled: flag(self.get("notice_enabled"), true),
            notice_text: self.get("notice_text").unwrap_or_else(|| uncapture_core::web::DEFAULT_NOTICE.into()),
            keys_enabled: flag(self.get("keys_enabled"), false) && selected_key.is_some(),
            selected_key,
            web_style: self.get("web_style").unwrap_or_else(|| "regular".into()),
            web_frames: self.get("web_frames").and_then(|v| v.parse().ok()).filter(|n| matches!(n, 0 | 2 | 3)).unwrap_or(0),
            web_reader: flag(self.get("web_reader"), false),
            reader_label: self.get("reader_label").unwrap_or_else(|| uncapture_core::reader::DEFAULT_LABEL.into()),
            social: SocialOptions {
                lookalikes: flag(self.get("social_lookalikes"), true),
                joiners: flag(self.get("social_joiners"), true),
                reorder: flag(self.get("social_reorder"), true),
            },
            document: DocumentOptions {
                decoys: flag(self.get("document_decoys"), false),
                shuffle: flag(self.get("document_shuffle"), false),
                rights_line: flag(self.get("document_rights"), true),
            },
            site: self.get("site_setup").and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default(),
            template_path: self.get("template_path"),
            draft_social: self.get("draft_social").unwrap_or_default(),
            draft_web: self.get("draft_web").unwrap_or_default(),
        }
    }

    // ---- font keys --------------------------------------------------------

    pub fn keys(&self) -> rusqlite::Result<Vec<KeyRow>> {
        let mut stmt = self.conn.prepare("SELECT id, code, label, created_at FROM font_keys ORDER BY created_at, id")?;
        let rows = stmt.query_map([], |r| {
            Ok(KeyRow { id: r.get(0)?, code: r.get(1)?, label: r.get(2)?, created_at: r.get(3)? })
        })?;
        rows.collect()
    }

    /// Adds a key, or returns the existing row's id if the code is already saved.
    pub fn add_key(&self, code: &str, label: &str) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO font_keys (code, label, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(code) DO NOTHING",
            params![code, label, now()],
        )?;
        self.conn.query_row("SELECT id FROM font_keys WHERE code = ?1", [code], |r| r.get(0))
    }

    pub fn key_code(&self, id: i64) -> Option<String> {
        self.conn.query_row("SELECT code FROM font_keys WHERE id = ?1", [id], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn key_label(&self, id: i64) -> Option<String> {
        self.conn.query_row("SELECT label FROM font_keys WHERE id = ?1", [id], |r| r.get(0)).optional().ok().flatten()
    }

    pub fn rename_key(&self, id: i64, label: &str) -> rusqlite::Result<()> {
        self.conn.execute("UPDATE font_keys SET label = ?2 WHERE id = ?1", params![id, label])?;
        Ok(())
    }

    pub fn delete_key(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM font_keys WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---- history ----------------------------------------------------------

    pub fn add_history(&self, entry: NewHistory<'_>) -> rusqlite::Result<i64> {
        self.conn.execute(
            "INSERT INTO history (mode, created_at, title, input, output, family, style, font, key_label, stats)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                entry.mode,
                now(),
                entry.title,
                entry.input,
                entry.output,
                entry.family,
                entry.style,
                entry.font,
                entry.key_label,
                entry.stats.to_string()
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute(
            "DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY created_at DESC, id DESC LIMIT ?1)",
            [HISTORY_LIMIT],
        )?;
        Ok(id)
    }

    pub fn list_history(&self, query: &str, mode: Option<&str>, limit: i64) -> rusqlite::Result<Vec<HistoryRow>> {
        let pattern = format!("%{}%", query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let mut stmt = self.conn.prepare(
            "SELECT id, mode, created_at, title, key_label, stats FROM history
             WHERE (?1 IS NULL OR mode = ?1) AND (title LIKE ?2 ESCAPE '\\' OR input LIKE ?2 ESCAPE '\\')
             ORDER BY created_at DESC, id DESC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![mode, pattern, limit], |r| {
            let stats: String = r.get(5)?;
            Ok(HistoryRow {
                id: r.get(0)?,
                mode: r.get(1)?,
                created_at: r.get(2)?,
                title: r.get(3)?,
                key_label: r.get(4)?,
                stats: serde_json::from_str(&stats).unwrap_or(serde_json::Value::Null),
            })
        })?;
        rows.collect()
    }

    pub fn history(&self, id: i64) -> rusqlite::Result<Option<HistoryFull>> {
        self.conn
            .query_row(
                "SELECT id, mode, created_at, title, key_label, stats, input, output, family, style, font
                 FROM history WHERE id = ?1",
                [id],
                |r| {
                    let stats: String = r.get(5)?;
                    Ok(HistoryFull {
                        row: HistoryRow {
                            id: r.get(0)?,
                            mode: r.get(1)?,
                            created_at: r.get(2)?,
                            title: r.get(3)?,
                            key_label: r.get(4)?,
                            stats: serde_json::from_str(&stats).unwrap_or(serde_json::Value::Null),
                        },
                        input: r.get(6)?,
                        output: r.get(7)?,
                        family: r.get(8)?,
                        style: r.get(9)?,
                        font: r.get(10)?,
                    })
                },
            )
            .optional()
    }

    pub fn delete_history(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM history WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_history(&self) -> rusqlite::Result<usize> {
        let n = self.conn.execute("DELETE FROM history", [])?;
        // Reclaim the space so cleared text doesn't linger in the file.
        self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry<'a>(mode: &'a str, title: &str, input: &'a str) -> NewHistory<'a> {
        NewHistory {
            mode,
            title: title.into(),
            input,
            output: "out",
            family: None,
            style: None,
            font: None,
            key_label: None,
            stats: serde_json::json!({ "n": 1 }),
        }
    }

    #[test]
    fn settings_default_and_persist() {
        let db = Db::in_memory().unwrap();
        let s = db.settings();
        assert_eq!(s.theme, "system");
        assert!(s.keep_history && s.social.lookalikes && s.document.rights_line);
        assert!(!s.document.decoys && !s.document.shuffle, "decoys and shuffle are opt-in extras");
        assert!(s.site.block_training && s.site.site.is_empty());
        assert!(!s.keys_enabled);
        assert_eq!(s.web_frames, 0, "time split is opt-in");
        assert!(!s.web_reader, "the plain text button is opt-in");
        assert_eq!(s.reader_label, "Read as plain text");
        assert_eq!(s.text_size, 100);
        db.set("theme", "dark").unwrap();
        db.set("text_size", "135").unwrap();
        db.set("social_joiners", "0").unwrap();
        db.set("web_frames", "3").unwrap();
        let s = db.settings();
        assert_eq!(s.theme, "dark");
        assert!(!s.social.joiners);
        assert_eq!(s.web_frames, 3);
        assert_eq!(s.text_size, 135);
        db.set("web_frames", "9").unwrap();
        db.set("text_size", "500").unwrap();
        let s = db.settings();
        assert_eq!(s.web_frames, 0, "damaged values fall back to off");
        assert_eq!(s.text_size, 100, "unknown text sizes fall back to 100%");
    }

    #[test]
    fn site_setup_round_trips_and_ignores_damage() {
        let db = Db::in_memory().unwrap();
        let site = SiteSettings { site: "https://writer.example".into(), block_assistants: false, ..Default::default() };
        db.set("site_setup", &serde_json::to_string(&site).unwrap()).unwrap();
        assert_eq!(db.settings().site, site);
        db.set("site_setup", "{not json").unwrap();
        assert_eq!(db.settings().site, SiteSettings::default());
    }

    #[test]
    fn keys_are_unique_and_selection_requires_a_key() {
        let db = Db::in_memory().unwrap();
        let a = db.add_key("0123-4567-89AB-CDEF-GHJK-MNPQ", "Blog").unwrap();
        let again = db.add_key("0123-4567-89AB-CDEF-GHJK-MNPQ", "Other").unwrap();
        assert_eq!(a, again);
        assert_eq!(db.keys().unwrap().len(), 1);
        db.set("selected_key", &a.to_string()).unwrap();
        db.set("keys_enabled", "1").unwrap();
        assert!(db.settings().keys_enabled);
        db.delete_key(a).unwrap();
        let s = db.settings();
        assert_eq!(s.selected_key, None);
        assert!(!s.keys_enabled);
    }

    #[test]
    fn history_lists_filters_and_clears() {
        let db = Db::in_memory().unwrap();
        db.add_history(entry("social", "Hello there", "Hello there")).unwrap();
        let web = db.add_history(entry("web", "100% organic", "100% organic text")).unwrap();
        assert_eq!(db.list_history("", None, 50).unwrap().len(), 2);
        assert_eq!(db.list_history("", Some("web"), 50).unwrap().len(), 1);
        // LIKE wildcards in the query are literal.
        assert_eq!(db.list_history("100%", None, 50).unwrap().len(), 1);
        assert_eq!(db.list_history("%", None, 50).unwrap().len(), 1);
        let full = db.history(web).unwrap().unwrap();
        assert_eq!(full.input, "100% organic text");
        assert_eq!(full.row.stats["n"], 1);
        assert_eq!(db.clear_history().unwrap(), 2);
        assert!(db.list_history("", None, 50).unwrap().is_empty());
    }

    #[test]
    fn history_is_pruned() {
        let db = Db::in_memory().unwrap();
        for i in 0..(HISTORY_LIMIT + 5) {
            db.add_history(entry("social", &format!("t{i}"), "x")).unwrap();
        }
        assert_eq!(db.list_history("", None, 10_000).unwrap().len() as i64, HISTORY_LIMIT);
    }
}
