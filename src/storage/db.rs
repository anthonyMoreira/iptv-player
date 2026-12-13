use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::xtream::{
    Category, LiveStream, SeriesItem, VodStream, XtreamConnectionOptions,
};

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CatalogKind {
    Live,
    Vod,
    Series,
}

impl CatalogKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            CatalogKind::Live => "live",
            CatalogKind::Vod => "vod",
            CatalogKind::Series => "series",
        }
    }

    pub fn parse_kind(s: &str) -> Option<Self> {
        match s {
            "live" => Some(CatalogKind::Live),
            "vod" => Some(CatalogKind::Vod),
            "series" => Some(CatalogKind::Series),
            _ => None,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            CatalogKind::Live => "TV en direct",
            CatalogKind::Vod => "Films",
            CatalogKind::Series => "Séries",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountMeta {
    pub base_url: String,
    pub username: String,
    pub output_format: String,
    pub status: String,
    pub exp_date: Option<i64>,
    pub max_connections: Option<i64>,
    pub last_synced_at: Option<i64>,
}

impl AccountMeta {
    pub fn account_key(&self) -> String {
        format!("{}|{}", self.base_url, self.username)
    }
}

#[derive(Debug, Clone)]
pub struct CategoryRow {
    pub kind: CatalogKind,
    pub category_id: String,
    pub name: String,
    pub item_count: usize,
}

#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub kind: CatalogKind,
    pub item_id: i64,
    pub name: String,
    pub category_id: String,
    pub icon_url: Option<String>,
    pub container_ext: String,
    pub rating: Option<String>,
    pub plot: Option<String>,
    pub release_date: Option<String>,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CatalogCounts {
    pub live: usize,
    pub vod: usize,
    pub series: usize,
    pub favorites: usize,
}

pub struct CatalogDb {
    conn: Connection,
}

impl CatalogDb {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), StorageError> {
        self.conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA temp_store = MEMORY;

            CREATE TABLE IF NOT EXISTS account_meta (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                base_url TEXT NOT NULL,
                username TEXT NOT NULL,
                output_format TEXT NOT NULL,
                status TEXT NOT NULL,
                exp_date INTEGER,
                max_connections INTEGER,
                last_synced_at INTEGER
            );

            CREATE TABLE IF NOT EXISTS categories (
                kind TEXT NOT NULL,
                category_id TEXT NOT NULL,
                name TEXT NOT NULL,
                parent_id TEXT NOT NULL DEFAULT '0',
                sort_order INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (kind, category_id)
            );

            CREATE TABLE IF NOT EXISTS live_streams (
                stream_id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                category_id TEXT NOT NULL,
                stream_icon TEXT,
                num INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_live_cat ON live_streams(category_id, num);

            CREATE TABLE IF NOT EXISTS vod_streams (
                stream_id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                category_id TEXT NOT NULL,
                stream_icon TEXT,
                container_ext TEXT NOT NULL DEFAULT 'mkv',
                rating TEXT,
                num INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_vod_cat ON vod_streams(category_id, num);

            CREATE TABLE IF NOT EXISTS series (
                series_id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                category_id TEXT NOT NULL,
                cover TEXT,
                plot TEXT,
                rating TEXT,
                release_date TEXT,
                num INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_series_cat ON series(category_id, num);

            CREATE TABLE IF NOT EXISTS favorites (
                kind TEXT NOT NULL,
                item_id INTEGER NOT NULL,
                added_at INTEGER NOT NULL,
                PRIMARY KEY (kind, item_id)
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS catalog_fts USING fts5(
                kind UNINDEXED,
                item_id UNINDEXED,
                name,
                tokenize = 'unicode61'
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;
        Ok(())
    }

    pub fn save_account_meta(&self, meta: &AccountMeta) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO account_meta (id, base_url, username, output_format, status, exp_date, max_connections, last_synced_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                base_url = excluded.base_url,
                username = excluded.username,
                output_format = excluded.output_format,
                status = excluded.status,
                exp_date = excluded.exp_date,
                max_connections = excluded.max_connections,
                last_synced_at = excluded.last_synced_at",
            params![
                meta.base_url,
                meta.username,
                meta.output_format,
                meta.status,
                meta.exp_date,
                meta.max_connections,
                meta.last_synced_at,
            ],
        )?;
        Ok(())
    }

    pub fn load_account_meta(&self) -> Result<Option<AccountMeta>, StorageError> {
        self.conn
            .query_row(
                "SELECT base_url, username, output_format, status, exp_date, max_connections, last_synced_at
                 FROM account_meta WHERE id = 1",
                [],
                |row| {
                    Ok(AccountMeta {
                        base_url: row.get(0)?,
                        username: row.get(1)?,
                        output_format: row.get(2)?,
                        status: row.get(3)?,
                        exp_date: row.get(4)?,
                        max_connections: row.get(5)?,
                        last_synced_at: row.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn clear_account_and_catalog(&mut self) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "
            DELETE FROM account_meta;
            DELETE FROM categories;
            DELETE FROM live_streams;
            DELETE FROM vod_streams;
            DELETE FROM series;
            DELETE FROM catalog_fts;
            DELETE FROM app_settings WHERE key = 'connection_options';
            ",
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_connection_options(
        &self,
        options: &XtreamConnectionOptions,
    ) -> Result<(), StorageError> {
        let json = serde_json::to_string(options).unwrap_or_else(|_| "{}".to_string());
        self.conn.execute(
            "INSERT INTO app_settings (key, value) VALUES ('connection_options', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json],
        )?;
        Ok(())
    }

    pub fn load_connection_options(&self) -> Result<XtreamConnectionOptions, StorageError> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'connection_options'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn replace_full_catalog(
        &mut self,
        live_cats: &[Category],
        live_streams: &[LiveStream],
        vod_cats: &[Category],
        vod_streams: &[VodStream],
        series_cats: &[Category],
        series: &[SeriesItem],
        synced_at: i64,
    ) -> Result<(), StorageError> {
        let tx = self.conn.transaction()?;

        tx.execute_batch(
            "
            DELETE FROM categories;
            DELETE FROM live_streams;
            DELETE FROM vod_streams;
            DELETE FROM series;
            DELETE FROM catalog_fts;
            ",
        )?;

        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO categories (kind, category_id, name, parent_id, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (i, c) in live_cats.iter().enumerate() {
                stmt.execute(params!["live", c.category_id, c.category_name, c.parent_id, i as i64])?;
            }
            for (i, c) in vod_cats.iter().enumerate() {
                stmt.execute(params!["vod", c.category_id, c.category_name, c.parent_id, i as i64])?;
            }
            for (i, c) in series_cats.iter().enumerate() {
                stmt.execute(params!["series", c.category_id, c.category_name, c.parent_id, i as i64])?;
            }
        }

        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO live_streams (stream_id, name, category_id, stream_icon, num)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for s in live_streams {
                stmt.execute(params![s.stream_id, s.name, s.category_id, s.stream_icon, s.num])?;
            }
        }

        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO vod_streams (stream_id, name, category_id, stream_icon, container_ext, rating, num)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            for v in vod_streams {
                let ext = if v.container_extension.is_empty() {
                    "mkv"
                } else {
                    v.container_extension.as_str()
                };
                stmt.execute(params![
                    v.stream_id,
                    v.name,
                    v.category_id,
                    v.stream_icon,
                    ext,
                    v.rating,
                    v.num
                ])?;
            }
        }

        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO series (series_id, name, category_id, cover, plot, rating, release_date, num)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for s in series {
                stmt.execute(params![
                    s.series_id,
                    s.name,
                    s.category_id,
                    s.cover,
                    s.plot,
                    s.rating,
                    s.release_date,
                    s.num
                ])?;
            }
        }

        tx.execute_batch(
            "
            INSERT INTO catalog_fts (kind, item_id, name)
            SELECT 'live', stream_id, name FROM live_streams;

            INSERT INTO catalog_fts (kind, item_id, name)
            SELECT 'vod', stream_id, name FROM vod_streams;

            INSERT INTO catalog_fts (kind, item_id, name)
            SELECT 'series', series_id, name FROM series;
            ",
        )?;

        tx.execute(
            "UPDATE account_meta SET last_synced_at = ?1 WHERE id = 1",
            params![synced_at],
        )?;

        tx.commit()?;
        Ok(())
    }

    pub fn counts(&self) -> Result<CatalogCounts, StorageError> {
        let live: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM live_streams", [], |r| r.get(0))?;
        let vod: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM vod_streams", [], |r| r.get(0))?;
        let series: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM series", [], |r| r.get(0))?;
        let favorites: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM favorites", [], |r| r.get(0))?;
        Ok(CatalogCounts {
            live: live as usize,
            vod: vod as usize,
            series: series as usize,
            favorites: favorites as usize,
        })
    }

    pub fn categories(&self, kind: CatalogKind) -> Result<Vec<CategoryRow>, StorageError> {
        let sql = match kind {
            CatalogKind::Live => {
                "SELECT c.category_id, c.name, COUNT(s.stream_id)
                 FROM categories c
                 LEFT JOIN live_streams s ON s.category_id = c.category_id
                 WHERE c.kind = 'live'
                 GROUP BY c.category_id, c.name
                 ORDER BY c.sort_order ASC"
            }
            CatalogKind::Vod => {
                "SELECT c.category_id, c.name, COUNT(s.stream_id)
                 FROM categories c
                 LEFT JOIN vod_streams s ON s.category_id = c.category_id
                 WHERE c.kind = 'vod'
                 GROUP BY c.category_id, c.name
                 ORDER BY c.sort_order ASC"
            }
            CatalogKind::Series => {
                "SELECT c.category_id, c.name, COUNT(s.series_id)
                 FROM categories c
                 LEFT JOIN series s ON s.category_id = c.category_id
                 WHERE c.kind = 'series'
                 GROUP BY c.category_id, c.name
                 ORDER BY c.sort_order ASC"
            }
        };

        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(CategoryRow {
                kind,
                category_id: row.get(0)?,
                name: row.get(1)?,
                item_count: row.get::<_, i64>(2)? as usize,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn toggle_favorite(&self, kind: CatalogKind, item_id: i64) -> Result<bool, StorageError> {
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT item_id FROM favorites WHERE kind = ?1 AND item_id = ?2",
                params![kind.as_str(), item_id],
                |r| r.get(0),
            )
            .optional()?;
        if existing.is_some() {
            self.conn.execute(
                "DELETE FROM favorites WHERE kind = ?1 AND item_id = ?2",
                params![kind.as_str(), item_id],
            )?;
            Ok(false)
        } else {
            let now = chrono::Utc::now().timestamp();
            self.conn.execute(
                "INSERT INTO favorites (kind, item_id, added_at) VALUES (?1, ?2, ?3)",
                params![kind.as_str(), item_id, now],
            )?;
            Ok(true)
        }
    }

    pub fn query_entries(
        &self,
        kind: Option<CatalogKind>,
        category_id: Option<&str>,
        search: &str,
        favorites_only: bool,
        limit: usize,
    ) -> Result<Vec<CatalogEntry>, StorageError> {
        let trimmed = search.trim();
        let fts_expr = build_fts_query(trimmed);

        match kind {
            Some(CatalogKind::Live) => self.query_live(category_id, fts_expr.as_deref(), favorites_only, limit),
            Some(CatalogKind::Vod) => self.query_vod(category_id, fts_expr.as_deref(), favorites_only, limit),
            Some(CatalogKind::Series) => self.query_series(category_id, fts_expr.as_deref(), favorites_only, limit),
            None => {
                // Favorites or global search across all kinds
                let mut all = Vec::new();
                all.extend(self.query_live(None, fts_expr.as_deref(), favorites_only, limit)?);
                all.extend(self.query_vod(None, fts_expr.as_deref(), favorites_only, limit)?);
                all.extend(self.query_series(None, fts_expr.as_deref(), favorites_only, limit)?);
                if all.len() > limit {
                    all.truncate(limit);
                }
                Ok(all)
            }
        }
    }

    fn query_live(
        &self,
        category_id: Option<&str>,
        fts_query: Option<&str>,
        favorites_only: bool,
        limit: usize,
    ) -> Result<Vec<CatalogEntry>, StorageError> {
        let mut sql = String::from(
            "SELECT l.stream_id, l.name, l.category_id, l.stream_icon,
                    CASE WHEN f.item_id IS NOT NULL THEN 1 ELSE 0 END AS is_fav
             FROM live_streams l
             LEFT JOIN favorites f ON f.kind = 'live' AND f.item_id = l.stream_id
             WHERE 1=1 ",
        );
        if category_id.is_some() {
            sql.push_str("AND l.category_id = ?1 ");
        }
        if favorites_only {
            sql.push_str("AND f.item_id IS NOT NULL ");
        }
        if fts_query.is_some() {
            sql.push_str(
                "AND l.stream_id IN (SELECT item_id FROM catalog_fts WHERE kind = 'live' AND catalog_fts MATCH ?2) ",
            );
        }
        sql.push_str("ORDER BY l.num ASC, l.stream_id ASC LIMIT ?3");

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                category_id.unwrap_or(""),
                fts_query.unwrap_or(""),
                limit as i64
            ],
            |row| {
                Ok(CatalogEntry {
                    kind: CatalogKind::Live,
                    item_id: row.get(0)?,
                    name: row.get(1)?,
                    category_id: row.get(2)?,
                    icon_url: row.get(3)?,
                    container_ext: String::new(),
                    rating: None,
                    plot: None,
                    release_date: None,
                    is_favorite: row.get::<_, i64>(4)? != 0,
                })
            },
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn query_vod(
        &self,
        category_id: Option<&str>,
        fts_query: Option<&str>,
        favorites_only: bool,
        limit: usize,
    ) -> Result<Vec<CatalogEntry>, StorageError> {
        let mut sql = String::from(
            "SELECT v.stream_id, v.name, v.category_id, v.stream_icon, v.container_ext, v.rating,
                    CASE WHEN f.item_id IS NOT NULL THEN 1 ELSE 0 END AS is_fav
             FROM vod_streams v
             LEFT JOIN favorites f ON f.kind = 'vod' AND f.item_id = v.stream_id
             WHERE 1=1 ",
        );
        if category_id.is_some() {
            sql.push_str("AND v.category_id = ?1 ");
        }
        if favorites_only {
            sql.push_str("AND f.item_id IS NOT NULL ");
        }
        if fts_query.is_some() {
            sql.push_str(
                "AND v.stream_id IN (SELECT item_id FROM catalog_fts WHERE kind = 'vod' AND catalog_fts MATCH ?2) ",
            );
        }
        sql.push_str("ORDER BY v.num ASC, v.stream_id ASC LIMIT ?3");

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                category_id.unwrap_or(""),
                fts_query.unwrap_or(""),
                limit as i64
            ],
            |row| {
                Ok(CatalogEntry {
                    kind: CatalogKind::Vod,
                    item_id: row.get(0)?,
                    name: row.get(1)?,
                    category_id: row.get(2)?,
                    icon_url: row.get(3)?,
                    container_ext: row.get(4)?,
                    rating: row.get(5)?,
                    plot: None,
                    release_date: None,
                    is_favorite: row.get::<_, i64>(6)? != 0,
                })
            },
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    fn query_series(
        &self,
        category_id: Option<&str>,
        fts_query: Option<&str>,
        favorites_only: bool,
        limit: usize,
    ) -> Result<Vec<CatalogEntry>, StorageError> {
        let mut sql = String::from(
            "SELECT s.series_id, s.name, s.category_id, s.cover, s.rating, s.plot, s.release_date,
                    CASE WHEN f.item_id IS NOT NULL THEN 1 ELSE 0 END AS is_fav
             FROM series s
             LEFT JOIN favorites f ON f.kind = 'series' AND f.item_id = s.series_id
             WHERE 1=1 ",
        );
        if category_id.is_some() {
            sql.push_str("AND s.category_id = ?1 ");
        }
        if favorites_only {
            sql.push_str("AND f.item_id IS NOT NULL ");
        }
        if fts_query.is_some() {
            sql.push_str(
                "AND s.series_id IN (SELECT item_id FROM catalog_fts WHERE kind = 'series' AND catalog_fts MATCH ?2) ",
            );
        }
        sql.push_str("ORDER BY s.num ASC, s.series_id ASC LIMIT ?3");

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                category_id.unwrap_or(""),
                fts_query.unwrap_or(""),
                limit as i64
            ],
            |row| {
                Ok(CatalogEntry {
                    kind: CatalogKind::Series,
                    item_id: row.get(0)?,
                    name: row.get(1)?,
                    category_id: row.get(2)?,
                    icon_url: row.get(3)?,
                    container_ext: String::new(),
                    rating: row.get(4)?,
                    plot: row.get(5)?,
                    release_date: row.get(6)?,
                    is_favorite: row.get::<_, i64>(7)? != 0,
                })
            },
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}

/// Converts raw user input into a safe FTS5 prefix expression (e.g. `"bein" * AND "sport" *`).
pub fn build_fts_query(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|tok| {
            tok.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\"*"))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(tokens.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn bulk_sync_and_fts5_search_55k_items_fast() {
        let mut db = CatalogDb::open_in_memory().unwrap();

        let live_cats = vec![Category {
            category_id: "11".into(),
            category_name: "Sports".into(),
            parent_id: "0".into(),
        }];
        let vod_cats = vec![Category {
            category_id: "131".into(),
            category_name: "English Movies".into(),
            parent_id: "0".into(),
        }];
        let series_cats = vec![Category {
            category_id: "1386".into(),
            category_name: "رمضانيات مصرية".into(),
            parent_id: "1385".into(),
        }];

        let live: Vec<LiveStream> = (1..=9_000)
            .map(|i| LiveStream {
                num: i,
                name: if i == 304 {
                    "Bein Sports News HD".into()
                } else {
                    format!("Channel {i}")
                },
                stream_id: i,
                stream_icon: None,
                epg_channel_id: None,
                category_id: "11".into(),
                added: None,
            })
            .collect();

        let vods: Vec<VodStream> = (1..=33_000)
            .map(|i| VodStream {
                num: i,
                name: if i == 234 {
                    "Big Hero 6 2014".into()
                } else {
                    format!("Movie Title {i}")
                },
                stream_id: i,
                stream_icon: None,
                rating_5based: None,
                rating: Some("7.5".into()),
                category_id: "131".into(),
                container_extension: "mkv".into(),
                added: None,
            })
            .collect();

        let series: Vec<SeriesItem> = (1..=13_500)
            .map(|i| SeriesItem {
                num: i,
                name: if i == 13235 {
                    "قسمة العدل".into()
                } else {
                    format!("Series {i}")
                },
                series_id: i,
                cover: None,
                plot: None,
                cast: None,
                genre: None,
                release_date: None,
                rating: None,
                backdrop_path: vec![],
                category_id: "1386".into(),
            })
            .collect();

        db.replace_full_catalog(&live_cats, &live, &vod_cats, &vods, &series_cats, &series, 100)
            .unwrap();

        let counts = db.counts().unwrap();
        assert_eq!(counts.live, 9_000);
        assert_eq!(counts.vod, 33_000);
        assert_eq!(counts.series, 13_500);

        let t0 = Instant::now();
        let res = db
            .query_entries(Some(CatalogKind::Vod), None, "Big Hero", false, 50)
            .unwrap();
        let elapsed_ms = t0.elapsed().as_millis();
        assert_eq!(res.len(), 1);
        assert_eq!(res[0].item_id, 234);
        assert!(elapsed_ms < 250, "FTS5 query took {elapsed_ms}ms");

        let arabic_res = db
            .query_entries(Some(CatalogKind::Series), None, "قسمة", false, 50)
            .unwrap();
        assert_eq!(arabic_res.len(), 1);
        assert_eq!(arabic_res[0].item_id, 13235);

        // Favorites toggle
        assert!(db.toggle_favorite(CatalogKind::Live, 304).unwrap());
        let favs = db.query_entries(None, None, "", true, 50).unwrap();
        assert_eq!(favs.len(), 1);
        assert_eq!(favs[0].item_id, 304);
        assert!(!db.toggle_favorite(CatalogKind::Live, 304).unwrap());
        assert!(db.query_entries(None, None, "", true, 50).unwrap().is_empty());
    }

    #[test]
    fn connection_options_round_trip_and_clear() {
        let mut db = CatalogDb::open_in_memory().expect("in-memory db");
        assert!(db.load_connection_options().unwrap().is_default());

        let custom = XtreamConnectionOptions {
            bypass_proxy: true,
            custom_proxy: Some("http://127.0.0.1:8888".to_string()),
            user_agent: Some("IPTVSmartersPlayer".to_string()),
            accept_invalid_certs: true,
        };
        db.save_connection_options(&custom).unwrap();
        assert_eq!(db.load_connection_options().unwrap(), custom);

        db.clear_account_and_catalog().unwrap();
        assert!(db.load_connection_options().unwrap().is_default());
    }
}
