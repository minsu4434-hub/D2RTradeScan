//! Local SQLite persistence for D2R Trade Scan (100% schema-compatible with Python V15 `store.py`).

pub mod sqlite_ffi;

use chrono::{DateTime, Duration, Local, NaiveDate, SecondsFormat, Utc};
use d2r_core::game_data::GameData;
use d2r_core::model::{Item, Listing, Query};
use d2r_core::pricing::{json_val_as_f64, json_val_truthy};
use d2r_core::text::compact;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use sqlite_ffi::{SQLITE_ROW, SqlVal, SqliteDb, SqliteError};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS runs (id INTEGER PRIMARY KEY, time TEXT NOT NULL, query TEXT NOT NULL, count INTEGER NOT NULL, statuses TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS price_snapshot (
 run_id INTEGER NOT NULL, item_key TEXT NOT NULL, variant TEXT NOT NULL, time TEXT NOT NULL, day TEXT NOT NULL,
 site TEXT NOT NULL, listing_id TEXT NOT NULL, season TEXT NOT NULL, mode TEXT NOT NULL,
 side TEXT NOT NULL, platform TEXT NOT NULL, edition TEXT NOT NULL, currency TEXT NOT NULL,
 source TEXT NOT NULL, price_raw TEXT NOT NULL, price REAL NOT NULL, PRIMARY KEY(run_id,item_key,site,listing_id,source)
);
CREATE TABLE IF NOT EXISTS cache (key TEXT PRIMARY KEY, time TEXT NOT NULL, data TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS snapshots_period ON price_snapshot(item_key, day, season, mode);
CREATE TABLE IF NOT EXISTS traderie_terms (
 item_key TEXT NOT NULL, variant TEXT NOT NULL, observed TEXT NOT NULL, day TEXT NOT NULL, listing_id TEXT NOT NULL,
 season TEXT NOT NULL, mode TEXT NOT NULL, side TEXT NOT NULL, platform TEXT NOT NULL, edition TEXT NOT NULL,
 completed INTEGER NOT NULL, quantity INTEGER, terms TEXT NOT NULL,
 UNIQUE (item_key,variant,day,listing_id,season,mode,side,platform,edition,completed,terms)
);
"#;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] SqliteError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "def_site_gap")]
    pub site_gap: i64,
    #[serde(default = "def_gap")]
    pub gap: i64,
    #[serde(default = "def_ttl")]
    pub ttl: i64,
    #[serde(default = "def_true")]
    pub ko: bool,
    #[serde(default = "def_true")]
    pub en: bool,
    #[serde(default = "def_log_days")]
    pub log_days: i64,
    #[serde(default = "def_name_display")]
    pub name_display: String,
    #[serde(default = "def_true")]
    pub traderie_enabled: bool,
}

fn def_site_gap() -> i64 { 3 }
fn def_gap() -> i64 { 2 }
fn def_ttl() -> i64 { 10 }
fn def_true() -> bool { true }
fn def_log_days() -> i64 { 30 }
fn def_name_display() -> String { "both".to_string() }

impl Default for Settings {
    fn default() -> Self {
        Self {
            site_gap: 3,
            gap: 2,
            ttl: 10,
            ko: true,
            en: true,
            log_days: 30,
            name_display: "both".to_string(),
            traderie_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: i64,
    pub time: String,
    pub query: Query,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryRow {
    pub day: String,
    pub site: String,
    pub season: String,
    pub mode: String,
    pub side: String,
    pub platform: String,
    pub edition: String,
    pub currency: String,
    pub source: String,
    pub variant: String,
    pub median: f64,
    pub avg: f64,
    pub min: f64,
    pub max: f64,
    pub n: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TraderieTermRow {
    pub item_key: String,
    pub variant: String,
    pub observed: String,
    pub day: String,
    pub listing_id: String,
    pub season: String,
    pub mode: String,
    pub side: String,
    pub platform: String,
    pub edition: String,
    pub completed: i64,
    pub quantity: Option<i64>,
    pub terms: String,
}

pub fn utc_now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn local_day_from_iso(stamp_text: &str) -> Option<String> {
    let raw = stamp_text.trim();
    if raw.is_empty() {
        return None;
    }
    let s = raw.replace(' ', "T");
    let norm = if let Some(stripped) = s.strip_suffix('Z') {
        format!("{stripped}+00:00")
    } else {
        s.clone()
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(&norm) {
        return Some(dt.with_timezone(&Local).format("%Y-%m-%d").to_string());
    }
    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S") {
        return Some(ndt.date().format("%Y-%m-%d").to_string());
    }
    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M") {
        return Some(ndt.date().format("%Y-%m-%d").to_string());
    }
    if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        return Some(s[..10].to_string());
    }
    None
}

pub fn variant(item: &Item) -> String {
    let mut parts: Vec<String> = Vec::new();
    if matches!(item.kind.as_str(), "runeword" | "base") {
        let cb = compact(&item.base);
        if !cb.is_empty() {
            parts.push(cb);
        }
    }
    if item.sockets > 0 {
        parts.push(format!("{}홈", item.sockets));
    }
    if item.ethereal {
        parts.push("무형".to_string());
    }
    if item.superior {
        parts.push("고급".to_string());
    }
    if item.kind == "rune" {
        if let Some(q) = item.quantity {
            if q > 0 {
                parts.push(format!("{q}개"));
            }
        }
    }
    if item.kind == "charm" && !item.options.is_empty() {
        parts.push(format!("{:?}", item.options));
    }
    parts.join(" · ")
}

pub fn listing_variant(item: &Item, listing: &Listing, game: Option<&GameData>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if matches!(item.kind.as_str(), "runeword" | "base") && !listing.base.is_empty() {
        let raw_base = listing.base.split('/').next().unwrap_or("").trim();
        let base_txt = if let Some(g) = game {
            if let Some(bc) = g.base_code(raw_base, false) {
                g.all_bases
                    .get(&bc)
                    .map(|b| compact(&b.1))
                    .unwrap_or_else(|| compact(raw_base))
            } else {
                compact(raw_base)
            }
        } else {
            compact(raw_base)
        };
        if !base_txt.is_empty() {
            parts.push(base_txt);
        }
    }
    let socks = listing
        .options
        .get("sockets")
        .and_then(json_val_as_f64)
        .map(|v| v as i32)
        .unwrap_or(0);
    if socks > 0 {
        parts.push(format!("{socks}홈"));
    }
    if listing.options.get("ethereal").is_some_and(json_val_truthy) {
        parts.push("무형".to_string());
    }
    if listing.options.get("superior").is_some_and(json_val_truthy) {
        parts.push("고급".to_string());
    }
    if item.kind == "rune" {
        if let Some(q) = listing.quantity {
            if q > 0 {
                parts.push(format!("{q}개"));
            }
        }
    }
    parts.join(" · ")
}

pub fn prune_logs(home: &Path, days: i64, today: Option<NaiveDate>) {
    if !matches!(days, 7 | 30 | 90) {
        return;
    }
    let base_day = today.unwrap_or_else(|| Local::now().date_naive());
    let start = base_day - Duration::days(days - 1);
    let logs_dir = home.join("logs");
    let Ok(rd) = std::fs::read_dir(&logs_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_symlink() || !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(rest) = name.strip_prefix("app-").and_then(|s| s.strip_suffix(".log")) {
            if rest.len() == 8 && rest.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(d) = NaiveDate::parse_from_str(rest, "%Y%m%d") {
                    if d < start {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
        }
    }
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("D2R_DATA") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    // Portable mode: if a `data` dir sits next to the exe, prefer exe-adjacent `userdata` unless LOCALAPPDATA is desired.
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return PathBuf::from(local).join("D2RTradeScan");
        }
    }
    PathBuf::from("D2RTradeScan")
}

#[derive(Debug, Clone)]
pub struct Store {
    pub home: PathBuf,
    pub path: PathBuf,
}

impl Store {
    pub fn open(home: Option<PathBuf>) -> Result<Self, StoreError> {
        let home = home.unwrap_or_else(default_data_dir);
        std::fs::create_dir_all(&home)?;
        let path = home.join("data.db");
        let store = Self { home, path };
        let db = store.db()?;
        db.exec_batch(SCHEMA)?;

        // Migrate legacy price_snapshot primary key if present (matches store.py lines 117-130)
        let mut stmt = db.prepare("SELECT sql FROM sqlite_master WHERE type='table' AND name='price_snapshot'")?;
        if stmt.step()? == SQLITE_ROW {
            let create_sql = stmt.col_text(0);
            drop(stmt);
            if create_sql.replace(' ', "").contains("PRIMARYKEY(run_id,site,listing_id,source)") {
                db.exec_batch(
                    r#"
                    CREATE TABLE price_snapshot_new (
                     run_id INTEGER NOT NULL, item_key TEXT NOT NULL, variant TEXT NOT NULL, time TEXT NOT NULL, day TEXT NOT NULL,
                     site TEXT NOT NULL, listing_id TEXT NOT NULL, season TEXT NOT NULL, mode TEXT NOT NULL,
                     side TEXT NOT NULL, platform TEXT NOT NULL, edition TEXT NOT NULL, currency TEXT NOT NULL,
                     source TEXT NOT NULL, price_raw TEXT NOT NULL, price REAL NOT NULL, PRIMARY KEY(run_id,item_key,site,listing_id,source)
                    );
                    INSERT OR IGNORE INTO price_snapshot_new SELECT * FROM price_snapshot;
                    DROP TABLE price_snapshot;
                    ALTER TABLE price_snapshot_new RENAME TO price_snapshot;
                    CREATE INDEX IF NOT EXISTS snapshots_period ON price_snapshot(item_key, day, season, mode);
                    "#,
                )?;
            }
        }
        Ok(store)
    }

    fn db(&self) -> Result<SqliteDb, StoreError> {
        Ok(SqliteDb::open(&self.path)?)
    }

    pub fn settings(&self) -> Result<Settings, StoreError> {
        let db = self.db()?;
        let mut stmt = db.prepare("SELECT key, value FROM setting")?;
        let mut map = serde_json::to_value(Settings::default())?;
        let obj = map.as_object_mut().unwrap();
        while stmt.step()? == SQLITE_ROW {
            let k = stmt.col_text(0);
            let v_raw = stmt.col_text(1);
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&v_raw) {
                obj.insert(k, v);
            }
        }
        Ok(serde_json::from_value(map).unwrap_or_default())
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<(), StoreError> {
        let val = serde_json::to_value(settings)?;
        let obj = val.as_object().unwrap();
        let db = self.db()?;
        db.transaction(|db| {
            let mut stmt = db.prepare("INSERT OR REPLACE INTO setting VALUES (?, ?)")?;
            for (k, v) in obj {
                let v_str = serde_json::to_string(v).unwrap_or_default();
                stmt.reset()?;
                stmt.bind_all(&[SqlVal::Text(k), SqlVal::Text(&v_str)])?;
                stmt.step()?;
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn cache(&self, key: &str) -> Result<Option<(String, serde_json::Value)>, StoreError> {
        let db = self.db()?;
        let mut stmt = db.prepare("SELECT time, data FROM cache WHERE key = ?")?;
        stmt.bind_all(&[SqlVal::Text(key)])?;
        if stmt.step()? == SQLITE_ROW {
            let t = stmt.col_text(0);
            let d_raw = stmt.col_text(1);
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&d_raw) {
                return Ok(Some((t, v)));
            }
        }
        Ok(None)
    }

    pub fn cache_put(&self, key: &str, stamp: &str, data: &serde_json::Value) -> Result<(), StoreError> {
        let data_str = serde_json::to_string(data)?;
        let cutoff = (Utc::now() - Duration::hours(24)).to_rfc3339_opts(SecondsFormat::Secs, false);
        let db = self.db()?;
        db.transaction(|db| {
            db.execute(
                "INSERT OR REPLACE INTO cache VALUES (?, ?, ?)",
                &[SqlVal::Text(key), SqlVal::Text(stamp), SqlVal::Text(&data_str)],
            )?;
            db.execute("DELETE FROM cache WHERE time < ?", &[SqlVal::Text(&cutoff)])?;
            Ok(())
        })?;
        Ok(())
    }

    pub fn clear_cache(&self) -> Result<(), StoreError> {
        let db = self.db()?;
        db.execute("DELETE FROM cache", &[])?;
        Ok(())
    }

    pub fn record(
        &self,
        q: &Query,
        rows: &[Listing],
        statuses: &IndexMap<String, serde_json::Value>,
        game: Option<&GameData>,
        timestamp: Option<&str>,
    ) -> Result<i64, StoreError> {
        let stamp = timestamp.map(str::to_string).unwrap_or_else(utc_now);
        let mut q_clean = q.clone();
        q_clean.item.raw.clear();
        let q_json = serde_json::to_string(&q_clean)?;
        let st_json = serde_json::to_string(statuses)?;
        let item_key = q.item.key();

        let db = self.db()?;
        let cid = db.transaction(|db| {
            // Allocate a strictly monotonic run ID above both `runs.id` and `price_snapshot.run_id`
            // so deleting past runs never causes ID reuse / PK collision in `price_snapshot`.
            let next_id = {
                let mut id_stmt = db.prepare(
                    "SELECT MAX(m) + 1 FROM (\
                        SELECT IFNULL(MAX(id), 0) AS m FROM runs \
                        UNION ALL \
                        SELECT IFNULL(MAX(run_id), 0) AS m FROM price_snapshot\
                    )",
                )?;
                if id_stmt.step()? == SQLITE_ROW {
                    id_stmt.col_i64(0).max(1)
                } else {
                    1
                }
            };
            db.execute(
                "INSERT INTO runs(id, time, query, count, statuses) VALUES (?, ?, ?, ?, ?)",
                &[
                    SqlVal::Int(next_id),
                    SqlVal::Text(&stamp),
                    SqlVal::Text(&q_json),
                    SqlVal::Int(rows.len() as i64),
                    SqlVal::Text(&st_json),
                ],
            )?;
            let cid = next_id;

            let mut snap_stmt = db.prepare(
                "INSERT OR IGNORE INTO price_snapshot VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            let mut tr_stmt = db.prepare(
                "INSERT OR IGNORE INTO traderie_terms VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
            )?;

            for r in rows {
                if r.site == "traderie" {
                    if !r.price_raw.is_empty() {
                        let observed = if !r.observed.is_empty() {
                            r.observed.as_str()
                        } else {
                            stamp.as_str()
                        };
                        let day = local_day_from_iso(observed)
                            .or_else(|| local_day_from_iso(&stamp))
                            .unwrap_or_else(|| Local::now().format("%Y-%m-%d").to_string());
                        let mut item_var = q.item.clone();
                        if matches!(item_var.kind.as_str(), "base" | "runeword") {
                            item_var.base = r.base.clone();
                            item_var.sockets = r
                                .options
                                .get("sockets")
                                .and_then(json_val_as_f64)
                                .map(|v| v as i32)
                                .unwrap_or(0);
                            item_var.ethereal =
                                r.options.get("ethereal").is_some_and(json_val_truthy);
                            item_var.superior =
                                r.options.get("superior").is_some_and(json_val_truthy);
                        }
                        let v_str = variant(&item_var);
                        tr_stmt.reset()?;
                        tr_stmt.bind_all(&[
                            SqlVal::Text(&item_key),
                            SqlVal::Text(&v_str),
                            SqlVal::Text(observed),
                            SqlVal::Text(&day),
                            SqlVal::Text(&r.id),
                            SqlVal::Text(&r.season),
                            SqlVal::Text(&r.mode),
                            SqlVal::Text(&r.side),
                            SqlVal::Text(&r.platform),
                            SqlVal::Text(&r.edition),
                            SqlVal::Int(i64::from(r.completed)),
                            SqlVal::from(r.quantity),
                            SqlVal::Text(&r.price_raw),
                        ])?;
                        tr_stmt.step()?;
                    }
                    continue;
                }
                let Some(price) = r.price else {
                    continue;
                };
                let (observed, day) = if r.completed {
                    let Some(d) = local_day_from_iso(&r.observed)
                        .or_else(|| local_day_from_iso(&r.posted))
                    else {
                        continue;
                    };
                    let obs = if !r.observed.is_empty() {
                        r.observed.as_str()
                    } else if !r.posted.is_empty() {
                        r.posted.as_str()
                    } else {
                        stamp.as_str()
                    };
                    (obs, d)
                } else {
                    let obs = if !r.observed.is_empty() {
                        r.observed.as_str()
                    } else {
                        stamp.as_str()
                    };
                    let d = local_day_from_iso(obs)
                        .or_else(|| local_day_from_iso(&stamp))
                        .unwrap_or_else(|| Local::now().format("%Y-%m-%d").to_string());
                    (obs, d)
                };
                let v_str = listing_variant(&q.item, r, game);
                let src = if r.completed { "site" } else { "local" };
                snap_stmt.reset()?;
                snap_stmt.bind_all(&[
                    SqlVal::Int(cid),
                    SqlVal::Text(&item_key),
                    SqlVal::Text(&v_str),
                    SqlVal::Text(observed),
                    SqlVal::Text(&day),
                    SqlVal::Text(&r.site),
                    SqlVal::Text(&r.id),
                    SqlVal::Text(&r.season),
                    SqlVal::Text(&r.mode),
                    SqlVal::Text(&r.side),
                    SqlVal::Text(&r.platform),
                    SqlVal::Text(&r.edition),
                    SqlVal::Text(&r.currency),
                    SqlVal::Text(src),
                    SqlVal::Text(&r.price_raw),
                    SqlVal::Real(price),
                ])?;
                snap_stmt.step()?;
            }
            Ok(cid)
        })?;
        Ok(cid)
    }

    pub fn record_completed(
        &self,
        item: &Item,
        rows: &[Listing],
        game: Option<&GameData>,
        timestamp: Option<&str>,
    ) -> Result<(), StoreError> {
        let stamp = timestamp.map(str::to_string).unwrap_or_else(utc_now);
        let item_key = item.key();
        let db = self.db()?;
        db.transaction(|db| {
            let mut snap_stmt = db.prepare(
                "INSERT OR IGNORE INTO price_snapshot VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            )?;
            for r in rows {
                if r.site == "traderie" {
                    continue;
                }
                let Some(price) = r.price else {
                    continue;
                };
                let Some(day) = local_day_from_iso(&r.observed) else {
                    continue;
                };
                let v_str = listing_variant(item, r, game);
                snap_stmt.reset()?;
                snap_stmt.bind_all(&[
                    SqlVal::Int(0),
                    SqlVal::Text(&item_key),
                    SqlVal::Text(&v_str),
                    SqlVal::Text(&r.observed),
                    SqlVal::Text(&day),
                    SqlVal::Text(&r.site),
                    SqlVal::Text(&r.id),
                    SqlVal::Text(&r.season),
                    SqlVal::Text(&r.mode),
                    SqlVal::Text(&r.side),
                    SqlVal::Text(&r.platform),
                    SqlVal::Text(&r.edition),
                    SqlVal::Text(&r.currency),
                    SqlVal::Text("site"),
                    SqlVal::Text(&r.price_raw),
                    SqlVal::Real(price),
                ])?;
                snap_stmt.step()?;
            }
            Ok(())
        })?;
        let val = serde_json::to_value(rows)?;
        self.cache_put(&format!("completed:v1:{item_key}"), &stamp, &val)?;
        Ok(())
    }

    pub fn runs(&self) -> Result<Vec<RunRecord>, StoreError> {
        let db = self.db()?;
        let mut stmt = db.prepare("SELECT id, time, query, count FROM runs ORDER BY id DESC LIMIT 500")?;
        let mut out = Vec::new();
        while stmt.step()? == SQLITE_ROW {
            let id = stmt.col_i64(0);
            let time = stmt.col_text(1);
            let q_raw = stmt.col_text(2);
            let count = stmt.col_i64(3).max(0) as usize;
            if let Ok(query) = serde_json::from_str::<Query>(&q_raw) {
                out.push(RunRecord { id, time, query, count });
            }
        }
        Ok(out)
    }

    pub fn delete_runs(&self, ids: Option<&[i64]>) -> Result<(), StoreError> {
        let db = self.db()?;
        db.transaction(|db| {
            match ids {
                None => db.execute("DELETE FROM runs", &[])?,
                Some(list) => {
                    let mut stmt = db.prepare("DELETE FROM runs WHERE id = ?")?;
                    for &id in list {
                        stmt.reset()?;
                        stmt.bind_all(&[SqlVal::Int(id)])?;
                        stmt.step()?;
                    }
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn history(
        &self,
        item_key: &str,
        days: i64,
        sources: &[&str],
        season: &str,
        mode: &str,
        today: Option<NaiveDate>,
    ) -> Result<Vec<HistoryRow>, StoreError> {
        if sources.is_empty() {
            return Ok(Vec::new());
        }
        let base_day = today.unwrap_or_else(|| Local::now().date_naive());
        let start = (base_day - Duration::days(days - 1)).format("%Y-%m-%d").to_string();
        let placeholders = vec!["?"; sources.len()].join(",");
        let sql = format!(
            "SELECT DISTINCT day, site, listing_id, season, mode, side, platform, edition, currency, source, variant, price \
             FROM price_snapshot \
             WHERE item_key = ? AND day >= ? AND source IN ({placeholders}) \
               AND (? = 'all' OR season = ?) AND (? = 'all' OR mode = ?)"
        );
        let db = self.db()?;
        let mut stmt = db.prepare(&sql)?;
        let mut params: Vec<SqlVal<'_>> = Vec::with_capacity(6 + sources.len());
        params.push(SqlVal::Text(item_key));
        params.push(SqlVal::Text(&start));
        for s in sources {
            params.push(SqlVal::Text(s));
        }
        params.push(SqlVal::Text(season));
        params.push(SqlVal::Text(season));
        params.push(SqlVal::Text(mode));
        params.push(SqlVal::Text(mode));
        stmt.bind_all(&params)?;

        type GroupKey = (String, String, String, String, String, String, String, String, String, String);
        let mut groups: BTreeMap<GroupKey, Vec<f64>> = BTreeMap::new();
        while stmt.step()? == SQLITE_ROW {
            let key: GroupKey = (
                stmt.col_text(0),  // day
                stmt.col_text(1),  // site
                stmt.col_text(3),  // season
                stmt.col_text(4),  // mode
                stmt.col_text(5),  // side
                stmt.col_text(6),  // platform
                stmt.col_text(7),  // edition
                stmt.col_text(8),  // currency
                stmt.col_text(9),  // source
                stmt.col_text(10), // variant
            );
            let price = stmt.col_f64(11);
            groups.entry(key).or_default().push(price);
        }

        let mut out: Vec<HistoryRow> = groups
            .into_iter()
            .map(|(k, mut vals)| {
                vals.sort_by(|a, b| a.total_cmp(b));
                let n = vals.len();
                let median = if n % 2 == 1 {
                    vals[n / 2]
                } else {
                    (vals[n / 2 - 1] + vals[n / 2]) / 2.0
                };
                let avg = vals.iter().sum::<f64>() / (n as f64);
                let min = vals[0];
                let max = vals[n - 1];
                HistoryRow {
                    day: k.0,
                    site: k.1,
                    season: k.2,
                    mode: k.3,
                    side: k.4,
                    platform: k.5,
                    edition: k.6,
                    currency: k.7,
                    source: k.8,
                    variant: k.9,
                    median,
                    avg,
                    min,
                    max,
                    n,
                }
            })
            .collect();
        // ORDER BY day DESC, site ASC, season ASC, mode ASC, currency ASC
        out.sort_by(|a, b| {
            b.day
                .cmp(&a.day)
                .then_with(|| a.site.cmp(&b.site))
                .then_with(|| a.season.cmp(&b.season))
                .then_with(|| a.mode.cmp(&b.mode))
                .then_with(|| a.currency.cmp(&b.currency))
        });
        Ok(out)
    }

    pub fn traderie_history(
        &self,
        item_key: &str,
        days: i64,
        sources: &[&str],
        season: &str,
        mode: &str,
        today: Option<NaiveDate>,
    ) -> Result<Vec<TraderieTermRow>, StoreError> {
        let base_day = today.unwrap_or_else(|| Local::now().date_naive());
        let start = (base_day - Duration::days(days - 1)).format("%Y-%m-%d").to_string();
        let want_local = i64::from(sources.contains(&"local"));
        let want_site = i64::from(sources.contains(&"site"));
        let db = self.db()?;
        let mut stmt = db.prepare(
            "SELECT item_key, variant, observed, day, listing_id, season, mode, side, platform, edition, completed, quantity, terms \
             FROM traderie_terms \
             WHERE item_key = ? AND day >= ? AND (? = 'all' OR season = ?) \
               AND (? = 'all' OR mode = ?) AND ((completed = 0 AND ?) OR (completed = 1 AND ?)) \
             ORDER BY observed DESC, listing_id LIMIT 500",
        )?;
        stmt.bind_all(&[
            SqlVal::Text(item_key),
            SqlVal::Text(&start),
            SqlVal::Text(season),
            SqlVal::Text(season),
            SqlVal::Text(mode),
            SqlVal::Text(mode),
            SqlVal::Int(want_local),
            SqlVal::Int(want_site),
        ])?;
        let mut out = Vec::new();
        while stmt.step()? == SQLITE_ROW {
            out.push(TraderieTermRow {
                item_key: stmt.col_text(0),
                variant: stmt.col_text(1),
                observed: stmt.col_text(2),
                day: stmt.col_text(3),
                listing_id: stmt.col_text(4),
                season: stmt.col_text(5),
                mode: stmt.col_text(6),
                side: stmt.col_text(7),
                platform: stmt.col_text(8),
                edition: stmt.col_text(9),
                completed: stmt.col_i64(10),
                quantity: stmt.col_opt_i64(11),
                terms: stmt.col_text(12),
            });
        }
        Ok(out)
    }

    pub fn backup(&self, dst: &Path) -> Result<(), StoreError> {
        let src_canon = std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let dst_canon = std::fs::canonicalize(dst).unwrap_or_else(|_| dst.to_path_buf());
        if src_canon == dst_canon {
            return Err(StoreError::Invalid("원본과 다른 파일을 선택해 주세요.".to_string()));
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let src_db = self.db()?;
        let dst_db = SqliteDb::open(dst)?;
        src_db.backup_to(&dst_db)?;
        Ok(())
    }

    pub fn export_listings_csv(path: &Path, rows: &[Listing]) -> Result<(), StoreError> {
        let mut out = String::from("\u{FEFF}사이트,구분,래더,모드,플랫폼,제목,가격,통화,작성시각,완료여부,링크\r\n");
        let esc = |s: &str| -> String {
            // Neutralize Excel/Calc CSV formula injection (OWASP: leading =, +, -, @, tab, CR)
            let neutralized = match s.chars().next() {
                Some('=' | '+' | '-' | '@' | '\t' | '\r') => format!("'{s}"),
                _ => s.to_string(),
            };
            if neutralized.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", neutralized.replace('"', "\"\""))
            } else {
                neutralized
            }
        };
        for r in rows {
            let line = [
                esc(&r.site),
                esc(&r.side),
                esc(&r.season),
                esc(&r.mode),
                esc(&r.platform),
                esc(&r.title),
                esc(&r.price_raw),
                esc(&r.currency),
                esc(&r.posted),
                esc(if r.completed { "완료" } else { "진행중" }),
                esc(&r.url),
            ]
            .join(",");
            out.push_str(&line);
            out.push_str("\r\n");
        }
        std::fs::write(path, out.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("d2r_store_test_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn store_roundtrip_settings_cache_runs_history_and_backup() {
        let home = temp_home("roundtrip");
        let store = Store::open(Some(home.clone())).expect("open store");

        // 1. Settings roundtrip
        let mut st = store.settings().expect("default settings");
        assert!(st.traderie_enabled);
        assert_eq!(st.ttl, 10);
        st.ttl = 20;
        st.traderie_enabled = false;
        store.save_settings(&st).expect("save settings");
        let st2 = store.settings().expect("reload settings");
        assert_eq!(st2.ttl, 20);
        assert!(!st2.traderie_enabled);

        // 2. Cache roundtrip
        store
            .cache_put("k1", &utc_now(), &serde_json::json!({"ok": 42}))
            .expect("cache put");
        let (_, cv) = store.cache("k1").expect("cache get").expect("hit");
        assert_eq!(cv["ok"], 42);

        // 3. Record run + history median aggregation
        let item = Item {
            ko: "슬픔".into(),
            en: "Grief".into(),
            kind: "runeword".into(),
            base: "버서커 액스 / Berserker Axe".into(),
            sockets: 5,
            ..Item::default()
        };
        let q = Query::new(item.clone());
        let rows = vec![
            Listing {
                id: "101".into(),
                title: "슬픔 (버서커 액스)".into(),
                url: "https://example.test/101".into(),
                site: "chaoscube".into(),
                side: "sell".into(),
                season: "ladder".into(),
                mode: "sc".into(),
                platform: "pc".into(),
                price_raw: "10,000".into(),
                currency: "CP".into(),
                price: Some(10000.0),
                observed: "2026-12-03T01:00:00+00:00".into(),
                base: "버서커 액스".into(),
                ..Listing::default()
            },
            Listing {
                id: "102".into(),
                title: "슬픔 (버서커 액스)".into(),
                url: "https://example.test/102".into(),
                site: "chaoscube".into(),
                side: "sell".into(),
                season: "ladder".into(),
                mode: "sc".into(),
                platform: "pc".into(),
                price_raw: "30,000".into(),
                currency: "CP".into(),
                price: Some(30000.0),
                observed: "2026-12-03T02:00:00+00:00".into(),
                base: "버서커 액스".into(),
                ..Listing::default()
            },
            Listing {
                id: "tr1".into(),
                title: "Grief".into(),
                url: "https://traderie.com/listing/tr1".into(),
                site: "traderie".into(),
                side: "sell".into(),
                season: "ladder".into(),
                mode: "sc".into(),
                platform: "pc".into(),
                price_raw: "2× Jah Rune".into(),
                observed: "2026-12-03T02:00:00+00:00".into(),
                ..Listing::default()
            },
        ];
        let mut statuses = IndexMap::new();
        statuses.insert("chaoscube".into(), serde_json::json!({"status": "ok"}));
        let run_id = store
            .record(&q, &rows, &statuses, None, Some("2026-12-03T02:00:00+00:00"))
            .expect("record run");
        assert!(run_id > 0);

        let runs = store.runs().expect("runs");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].count, 3);

        let hist = store
            .history(
                &item.key(),
                30,
                &["local"],
                "all",
                "all",
                Some(NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()),
            )
            .expect("history");
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].n, 2);
        assert!((hist[0].median - 20000.0).abs() < 1e-6);

        let tr_hist = store
            .traderie_history(
                &item.key(),
                30,
                &["local"],
                "all",
                "all",
                Some(NaiveDate::from_ymd_opt(2026, 12, 3).unwrap()),
            )
            .expect("tr history");
        assert_eq!(tr_hist.len(), 1);
        assert_eq!(tr_hist[0].terms, "2× Jah Rune");

        // 4. Backup & CSV export (including formula injection guard)
        let bak = home.join("backup.db");
        store.backup(&bak).expect("backup");
        assert!(bak.is_file());
        let mut csv_rows = rows.clone();
        csv_rows[0].title = "=HYPERLINK(\"http://evil\",\"click\")".into();
        let csv = home.join("out.csv");
        Store::export_listings_csv(&csv, &csv_rows).expect("csv");
        let csv_text = std::fs::read_to_string(&csv).unwrap();
        assert!(csv_text.contains("'=HYPERLINK("), "CSV formula must be prefixed with apostrophe: {csv_text}");

        // 5. Deleting runs must NEVER reuse run_id and drop new price snapshots
        store.delete_runs(Some(&[run_id])).expect("delete run");
        let mut updated_rows = vec![rows[0].clone()];
        updated_rows[0].price = Some(55000.0);
        updated_rows[0].price_raw = "55,000".into();
        updated_rows[0].observed = "2026-12-04T01:00:00+00:00".into();
        let run_id_2 = store
            .record(&q, &updated_rows, &statuses, None, Some("2026-12-04T01:00:00+00:00"))
            .expect("second record");
        assert!(run_id_2 > run_id, "new run_id {run_id_2} must exceed deleted {run_id}");
        let hist2 = store
            .history(
                &item.key(),
                30,
                &["local"],
                "all",
                "all",
                Some(NaiveDate::from_ymd_opt(2026, 12, 4).unwrap()),
            )
            .expect("history after delete");
        assert!(
            hist2.iter().any(|h| h.day == "2026-12-04" && (h.median - 55000.0).abs() < 1e-6),
            "new price snapshot after run delete must be persisted: {:?}", hist2
        );

        let _ = std::fs::remove_dir_all(&home);
    }
}
