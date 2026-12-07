//! Trade search orchestration (`Engine`) for ChaosCube, Traderie (opt-in), and Inven links (ports `sites.py`).

pub mod chaoscube;
#[cfg(windows)]
pub mod http_win;
/// Non-Windows (Android) transport: same API as `http_win`, backed by reqwest + rustls.
#[cfg(not(windows))]
#[path = "http_reqwest.rs"]
pub mod http_win;
pub mod traderie;

pub use chaoscube::{CatalogEntry, Link};

use chrono::{DateTime, Utc};
use d2r_core::model::{Dictionary, Item, Listing, Query, filter_rows, label_of, sort_rows};
use d2r_core::text::normalized;
use d2r_store::{Settings, Store, utc_now};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SiteResult {
    pub status: String,
    pub message: String,
    pub http_code: Option<u16>,
    pub items: Vec<Listing>,
    pub read_count: usize,
    pub result_count: usize,
    pub supports_observed: IndexMap<String, bool>,
    pub cached_age: Option<i64>,
    pub relaxed_count: usize,
    pub excluded: IndexMap<String, usize>,
    pub adapter_excluded: IndexMap<String, usize>,
    pub filter_summary: String,
    #[serde(default)]
    pub matched_category: String,
}

const TRADERIE_ADAPTER_STAGES: &[(&str, &str)] = &[
    ("item_mismatch", "상품 ID"),
    ("state_or_side_excluded", "상태/거래 방향"),
    ("completion_unconfirmed", "완료 미확인"),
    ("market_mismatch", "래더·모드·기기"),
    ("unmarked_excluded", "시장 미표기(응답)"),
];

const TRADERIE_LOCAL_STAGES: &[(&str, &str)] = &[
    ("state_or_side", "상태/거래 방향(앱)"),
    ("unmarked_market", "시장 미표기"),
    ("market", "래더·모드·기기(앱)"),
    ("kind", "품목 종류"),
    ("name", "품목명"),
    ("runeword_base", "룬워드 베이스"),
    ("sockets", "홈 수"),
    ("ethereal", "무형"),
    ("superior", "고급"),
    ("ranges", "수치 범위"),
    ("duplicate", "중복"),
    ("limit", "표시 한도"),
];

pub trait HttpTransport: Send + Sync {
    fn get_public(&self, url: &str) -> (String, Option<u16>, String, String);
    fn fetch_traderie(&self, url: &str) -> (String, Option<u16>, String, Option<Value>);
    fn fetch_cube_api(&self, path: &str, payload: Option<&Value>) -> (String, Option<u16>, String, Option<Value>);

    fn get_public_cancel(&self, url: &str, _cancel: &AtomicBool) -> (String, Option<u16>, String, String) {
        self.get_public(url)
    }
    fn fetch_traderie_cancel(&self, url: &str, _cancel: &AtomicBool) -> (String, Option<u16>, String, Option<Value>) {
        self.fetch_traderie(url)
    }
    fn fetch_cube_api_cancel(
        &self,
        path: &str,
        payload: Option<&Value>,
        _cancel: &AtomicBool,
    ) -> (String, Option<u16>, String, Option<Value>) {
        self.fetch_cube_api(path, payload)
    }
}

#[derive(Debug, Default)]
pub struct LiveTransport;

impl HttpTransport for LiveTransport {
    fn get_public(&self, url: &str) -> (String, Option<u16>, String, String) {
        chaoscube::get_public(url)
    }
    fn fetch_traderie(&self, url: &str) -> (String, Option<u16>, String, Option<Value>) {
        traderie::get_json(url)
    }
    fn fetch_cube_api(&self, path: &str, payload: Option<&Value>) -> (String, Option<u16>, String, Option<Value>) {
        chaoscube::cube_api_json(path, payload)
    }
    fn get_public_cancel(&self, url: &str, cancel: &AtomicBool) -> (String, Option<u16>, String, String) {
        chaoscube::get_public_with_cancel(url, Some(cancel))
    }
    fn fetch_traderie_cancel(&self, url: &str, cancel: &AtomicBool) -> (String, Option<u16>, String, Option<Value>) {
        traderie::get_json_with_cancel(url, Some(cancel))
    }
    fn fetch_cube_api_cancel(
        &self,
        path: &str,
        payload: Option<&Value>,
        cancel: &AtomicBool,
    ) -> (String, Option<u16>, String, Option<Value>) {
        chaoscube::cube_api_json_with_cancel(path, payload, Some(cancel))
    }
}

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let bytes = h.finalize();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn traderie_cache_key(route: &str, url: &str) -> String {
    let prefix = if route == "listings" { "traderie:v5:" } else { "traderie:v2:" };
    format!("{prefix}{}", sha256_hex(url))
}

fn cache_age_secs(stamp: &str) -> Option<f64> {
    let dt = DateTime::parse_from_rfc3339(stamp).ok()?;
    Some((Utc::now() - dt.with_timezone(&Utc)).num_milliseconds() as f64 / 1000.0)
}

fn sleep_or_cancel(cancel: &AtomicBool, dur: Duration) -> bool {
    if dur.is_zero() {
        return cancel.load(Ordering::Relaxed);
    }
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        let remain = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remain.min(Duration::from_millis(50)));
    }
    cancel.load(Ordering::Relaxed)
}

pub fn links_for_site(site: &str, q: &Query) -> Vec<Link> {
    match site {
        "traderie" => chaoscube::traderie_links(q),
        "chaoscube" => chaoscube::chaoscube_links(q),
        "inven" => chaoscube::inven_links(q),
        _ => Vec::new(),
    }
}

pub struct Engine<T: HttpTransport = LiveTransport> {
    pub store: Store,
    pub transport: T,
    pub traderie_last_request: Option<Instant>,
    pub traderie_blocked: Option<(Option<u16>, String)>,
    pub last_request: Option<Instant>,
    pub blocked: Option<(Option<u16>, String)>,
    pub skip_rate_sleep: bool,
}

impl Engine<LiveTransport> {
    pub fn new(store: Store) -> Self {
        Self::with_transport(store, LiveTransport)
    }
}

impl<T: HttpTransport> Engine<T> {
    pub fn with_transport(store: Store, transport: T) -> Self {
        Self {
            store,
            transport,
            traderie_last_request: None,
            traderie_blocked: None,
            last_request: None,
            blocked: None,
            skip_rate_sleep: false,
        }
    }

    fn wait_gap(&self, cancel: &AtomicBool, last: Option<Instant>, secs: u64) -> bool {
        if self.skip_rate_sleep {
            return cancel.load(Ordering::Relaxed);
        }
        let Some(prev) = last else {
            return cancel.load(Ordering::Relaxed);
        };
        let target = Duration::from_secs(secs);
        let elapsed = prev.elapsed();
        if elapsed < target {
            sleep_or_cancel(cancel, target - elapsed)
        } else {
            cancel.load(Ordering::Relaxed)
        }
    }

    pub fn run(
        &mut self,
        q: &Query,
        dict: &Dictionary,
        force: bool,
        allow_traderie: bool,
        cancel: &AtomicBool,
        mut progress: impl FnMut(&str, &str),
    ) -> (Vec<Listing>, IndexMap<String, SiteResult>) {
        let settings = self.store.settings().unwrap_or_default();
        let mut results: IndexMap<String, SiteResult> = IndexMap::new();
        let mut allrows: Vec<Listing> = Vec::new();

        for key in &q.sites {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            progress(key, "조회 중…");
            let mut result = if key == "traderie" {
                self.traderie(q, dict, &settings, cancel, &mut progress, allow_traderie)
            } else if key != "chaoscube" {
                SiteResult {
                    status: "blocked".into(),
                    message: "자동 조회 불가 (거래 게시판 성인인증 / 로그인 필요) · 래더 축 미지원(자동) · 모드 축 미지원(자동)".into(),
                    ..SiteResult::default()
                }
            } else {
                let mut r = self.cube(q, dict, &settings, force, cancel, &mut progress);
                let mut terms = dict.terms(&q.item);
                if !r.matched_category.is_empty() {
                    terms.insert(0, r.matched_category.clone());
                }
                r.items = filter_rows(&r.items, q, &terms, None, &[]);
                r.result_count = r.items.len();
                if r.status == "ok" && r.items.is_empty() {
                    r.status = "empty".into();
                }
                r
            };
            allrows.extend(result.items.clone());
            progress(key, &result.status);
            results.insert(key.clone(), std::mem::take(&mut result));
        }

        sort_rows(&mut allrows, q);
        let mut st_map: IndexMap<String, Value> = IndexMap::new();
        for (k, r) in &results {
            st_map.insert(
                k.clone(),
                serde_json::json!({"status": r.status, "read": r.read_count, "matched": r.result_count}),
            );
        }
        let _ = self.store.record(q, &allrows, &st_map, Some(&dict.game), None);
        (allrows, results)
    }

    fn traderie(
        &mut self,
        q_in: &Query,
        dict: &Dictionary,
        settings: &Settings,
        cancel: &AtomicBool,
        progress: &mut impl FnMut(&str, &str),
        allowed: bool,
    ) -> SiteResult {
        let fallback = " · 기존 브라우저 링크에서 직접 확인하세요.";
        if !settings.traderie_enabled {
            return SiteResult {
                status: "blocked".into(),
                message: format!("트레더리 자동 조회 꺼짐{fallback}"),
                ..SiteResult::default()
            };
        }
        if let Some((code, ref reason)) = self.traderie_blocked {
            return SiteResult {
                status: "limited".into(),
                message: format!("{reason} · 이 앱 실행에서는 다시 요청하지 않습니다{fallback}"),
                http_code: code,
                ..SiteResult::default()
            };
        }
        if !allowed {
            return SiteResult {
                status: "unsupported".into(),
                message: format!("트레더리는 검색 버튼으로만 조회합니다{fallback}"),
                ..SiteResult::default()
            };
        }

        let base_target = traderie::resolve_base_target(&q_in.item);
        let rare_mode = base_target.is_some();
        let mut rare_label = String::new();
        let mut rare_base_en = "";
        let mut rare_base_ko = "";
        let mut item_id = String::new();
        if let Some((id, ben, bko)) = base_target {
            item_id = id.to_string();
            rare_base_en = ben;
            rare_base_ko = bko;
            let prefix = match q_in.item.kind.as_str() {
                "rare" => "레어 ",
                "magic" => "매직 ",
                _ => "",
            };
            rare_label = format!("{prefix}{bko}");
        } else {
            let term = normalized(&q_in.item.en);
            if term.is_empty() || term.len() > 150 {
                return SiteResult {
                    status: "unsupported".into(),
                    message: format!("확정된 영문 품목명 또는 지원되는 레어·매직 베이스가 필요합니다{fallback}"),
                    ..SiteResult::default()
                };
            }
        }

        let supplied = if q_in.ignore_options { 0 } else { q_in.filters.len() };
        let mut q = q_in.clone();
        q.filters = traderie::roll_filters(q_in, &dict.game);

        let mut rows: Vec<Listing> = Vec::new();
        let mut stats: IndexMap<&str, (usize, IndexMap<String, usize>)> = IndexMap::new();
        let mut ages: Vec<f64> = Vec::new();
        let mut read = 0usize;
        let mut last_code: Option<u16> = None;
        let mut server_filtered = false;

        let fail = |this: &mut Self, status: &str, msg: &str, code: Option<u16>, read: usize| -> SiteResult {
            if status == "blocked" {
                this.traderie_blocked = Some((code, msg.to_string()));
                return SiteResult {
                    status: "limited".into(),
                    message: format!("{msg}{fallback}"),
                    http_code: code,
                    read_count: read,
                    ..SiteResult::default()
                };
            }
            if status == "cancelled" {
                return SiteResult {
                    status: "unsupported".into(),
                    message: "중지됨".into(),
                    http_code: code,
                    read_count: read,
                    ..SiteResult::default()
                };
            }
            SiteResult {
                status: "error".into(),
                message: format!("{msg}{fallback}"),
                http_code: code,
                read_count: read,
                ..SiteResult::default()
            }
        };

        // Helper closure-style logic for cached Traderie GET
        let mut fetch_cached = |this: &mut Self,
                                route: &str,
                                params: &[(String, String)],
                                parse_fn: &dyn Fn(&Value, &str) -> Result<Value, String>|
         -> (String, String, Option<Value>) {
            let url = traderie::api_url(route, params);
            let key = traderie_cache_key(route, &url);
            if cancel.load(Ordering::Relaxed) {
                return ("cancelled".into(), "중지됨".into(), None);
            }
            if let Ok(Some((stamp, cached))) = this.store.cache(&key) {
                if let Some(age) = cache_age_secs(&stamp) {
                    if (0.0..600.0).contains(&age) {
                        ages.push(age);
                        return ("ok".into(), String::new(), Some(cached));
                    }
                }
            }
            if this.wait_gap(cancel, this.traderie_last_request, 3) {
                return ("cancelled".into(), "중지됨".into(), None);
            }
            this.traderie_last_request = Some(Instant::now());
            let (status, code, msg, payload) = this.transport.fetch_traderie_cancel(&url, cancel);
            last_code = code;
            if status != "ok" {
                return (status, msg, None);
            }
            let stamp = utc_now();
            let parsed = match payload.as_ref().ok_or_else(|| "empty".to_string()).and_then(|p| parse_fn(p, &stamp)) {
                Ok(v) => v,
                Err(_) => return ("blocked".into(), "JSON 응답 형식 변경".into(), None),
            };
            if cancel.load(Ordering::Relaxed) {
                return ("cancelled".into(), "중지됨".into(), None);
            }
            let _ = this.store.cache_put(&key, &stamp, &parsed);
            ("ok".into(), String::new(), Some(parsed))
        };

        if !rare_mode {
            let term = normalized(&q.item.en);
            if q.item.kind == "rune" {
                if let Some(rid) = traderie::rune_id(&term) {
                    item_id = rid.to_string();
                }
            }
            if item_id.is_empty() {
                progress("traderie", "영문 품목 ID 확인");
                let params = vec![("search".into(), q.item.en.clone()), ("tags".into(), "true".into())];
                let q_ref = &q;
                let (st, msg, data) = fetch_cached(self, "items", &params, &|payload, _| {
                    let id = traderie::product(payload, q_ref)?;
                    Ok(serde_json::json!({"id": id}))
                });
                if st != "ok" {
                    return fail(self, &st, &msg, last_code, read);
                }
                match data.and_then(|d| d.get("id").and_then(|v| v.as_str()).map(str::to_string)) {
                    Some(id) if !id.is_empty() => item_id = id,
                    _ => {
                        return SiteResult {
                            status: "unsupported".into(),
                            message: format!("트레더리 품목 ID의 정확한 일치를 찾지 못했습니다{fallback}"),
                            http_code: last_code,
                            ..SiteResult::default()
                        };
                    }
                }
            }
        }

        let mut kinds: Vec<&str> = ["sell", "buy"]
            .into_iter()
            .filter(|&k| q.side == "both" || q.side == k)
            .collect();
        if q.completed {
            kinds.push("completed");
        }
        let auto_filter_labels: Vec<String> = if rare_mode && !q.ignore_options {
            traderie::rare_auto_filters(&q.item)
                .into_iter()
                .map(|(_, val, lbl)| format!("{lbl} {val}+"))
                .collect()
        } else {
            Vec::new()
        };

        for kind in kinds {
            let p_lbl = if !rare_label.is_empty() { rare_label.as_str() } else { kind };
            progress("traderie", &format!("트레더리 {p_lbl} 첫 페이지"));
            let mut lookup_q = q.clone();
            if kind == "completed" {
                lookup_q.side = "both".into();
            }
            lookup_q.unknown_season = true;
            lookup_q.unknown_mode = true;
            let params = traderie::listing_query(&q, &item_id, kind, rare_mode, &dict.game);
            if params.iter().any(|(k, _)| k.ends_with("Min") || k.ends_with("Max")) {
                server_filtered = true;
            }
            let iid = item_id.as_str();
            let rl = rare_label.as_str();
            let game_ref = &dict.game;
            let (st, msg, data) = fetch_cached(self, "listings", &params, &|payload, stamp| {
                let (parsed, n, tally) =
                    traderie::listings(payload, &lookup_q, iid, kind, stamp, rl, rare_base_en, game_ref)?;
                Ok(serde_json::json!({"rows": parsed, "read": n, "tally": tally}))
            });
            if st != "ok" {
                return fail(self, &st, &msg, last_code, read);
            }
            let data = data.unwrap_or(Value::Null);
            let mut parsed_rows: Vec<Listing> = data
                .get("rows")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let n = data.get("read").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let tally: IndexMap<String, usize> = data
                .get("tally")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            for r in &mut parsed_rows {
                if rare_mode {
                    r.title = rare_label.clone();
                    r.names = [
                        rare_label.as_str(),
                        rare_base_en,
                        rare_base_ko,
                        q.item.en.as_str(),
                        q.item.ko.as_str(),
                    ]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                } else {
                    r.title = q.item.en.clone();
                    r.names = [q.item.en.as_str(), q.item.ko.as_str()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                }
                r.kind = q.item.kind.clone();
            }
            rows.extend(parsed_rows);
            read += n;
            stats.insert(kind, (n, tally));
        }

        let mut terms = dict.terms(&q.item);
        if rare_mode {
            let mut pref: Vec<String> = [rare_label.as_str(), rare_base_en, rare_base_ko]
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            pref.extend(terms);
            terms = pref;
        }
        let mut base_names = Vec::new();
        if q.strict_runeword_base && q.item.kind == "runeword" {
            for base in q.item.base.split('/') {
                let b = base.trim();
                if !b.is_empty() {
                    let (matches, _) = dict.find(b, false, Some("base"), true);
                    if matches.len() == 1 {
                        base_names.push(matches[0].ko.clone());
                        base_names.push(matches[0].en.clone());
                    }
                }
            }
        }
        let mut excluded: IndexMap<String, usize> = IndexMap::new();
        let visible = filter_rows(&rows, &q, &terms, Some(&mut excluded), &base_names);
        let mut relaxed = 0usize;
        if visible.is_empty()
            && !rows.is_empty()
            && (q.strict_runeword_base || q.strict_ocr_traits || (!q.filters.is_empty() && !q.ignore_options))
        {
            let mut rq = q.clone();
            rq.strict_runeword_base = false;
            rq.strict_ocr_traits = false;
            rq.ignore_options = true;
            relaxed = filter_rows(&rows, &rq, &terms, None, &[]).len();
        }

        let mut adapter_excluded: IndexMap<String, usize> = IndexMap::new();
        for (_, tally) in stats.values() {
            for &(k, _) in TRADERIE_ADAPTER_STAGES {
                if let Some(&c) = tally.get(k) {
                    if c > 0 {
                        *adapter_excluded.entry(k.to_string()).or_insert(0) += c;
                    }
                }
            }
        }
        let mut summary_parts = Vec::new();
        for &(k, lbl) in TRADERIE_ADAPTER_STAGES {
            if let Some(&c) = adapter_excluded.get(k) {
                if c > 0 {
                    summary_parts.push(format!("{lbl} {c}행"));
                }
            }
        }
        for &(k, lbl) in TRADERIE_LOCAL_STAGES {
            if let Some(&c) = excluded.get(k) {
                if c > 0 {
                    summary_parts.push(format!("{lbl} {c}행"));
                }
            }
        }
        let filter_summary = format!(
            "제외/한도: {}",
            if summary_parts.is_empty() { "0행".into() } else { summary_parts.join(" · ") }
        );

        let mut shown: BTreeMap<&str, usize> = BTreeMap::new();
        for r in &visible {
            let bk = if r.completed { "completed" } else if r.side == "buy" { "buy" } else { "sell" };
            *shown.entry(bk).or_insert(0) += 1;
        }
        let mut notes = Vec::new();
        if rare_mode {
            let tag = if auto_filter_labels.is_empty() {
                rare_label.clone()
            } else {
                format!("{rare_label} · {}", auto_filter_labels.join(" · "))
            };
            notes.push(format!("{tag} (ID 1회 조회)"));
        }
        for (kind, (n, _)) in &stats {
            let kn = match *kind {
                "sell" => "판매",
                "buy" => "구매",
                _ => "완료글",
            };
            let sc = shown.get(kind).copied().unwrap_or(0);
            notes.push(format!("{kn} {n}행 검사 → {sc}행"));
        }
        notes.push("첫 페이지 표본 · 완료글의 룬 표기는 체결가 아님".into());
        let max_age = ages.into_iter().reduce(f64::max);
        if let Some(ma) = max_age {
            notes.push(format!("캐시 포함 (최대 {}분 전)", (ma as i64) / 60));
        }
        if !q.filters.is_empty() && !q.ignore_options {
            notes.push("확인된 옵션만 비교".into());
        }
        if supplied > q.filters.len() {
            notes.push(format!("고정·미검증·범위 밖 수치 조건 {}개 제외", supplied - q.filters.len()));
        }
        if server_filtered {
            notes.push("서버에 전달한 변동 범위는 같은 페이지에서 완화되지 않음".into());
        }
        if relaxed > 0 {
            notes.push(format!("조건 완화 결과 {relaxed}건 있음 (같은 페이지·시장 조건 유지)"));
        }

        let res_count = visible.len();
        SiteResult {
            status: if res_count > 0 { "ok" } else { "empty" }.into(),
            message: notes.join(" · "),
            http_code: last_code,
            items: visible,
            read_count: read,
            result_count: res_count,
            supports_observed: IndexMap::new(),
            cached_age: max_age.map(|v| v as i64),
            relaxed_count: relaxed,
            excluded,
            adapter_excluded,
            filter_summary,
            matched_category: String::new(),
        }
    }

    pub fn cube_fil_entry(
        &mut self,
        item: &Item,
        dict: &Dictionary,
        settings: &Settings,
        cancel: &AtomicBool,
        progress: &mut impl FnMut(&str, &str),
    ) -> (Option<i64>, String) {
        let fil_key = "chaoscube:v1:fil";
        let mut catalog: Option<Vec<CatalogEntry>> = None;
        if let Ok(Some((stamp, val))) = self.store.cache(fil_key) {
            if let Some(age) = cache_age_secs(&stamp) {
                if (0.0..86400.0).contains(&age) {
                    catalog = serde_json::from_value(val).ok();
                }
            }
        }
        if catalog.is_none() {
            let gap = settings.site_gap.clamp(3, 15) as u64;
            if self.wait_gap(cancel, self.last_request, gap) {
                return (None, String::new());
            }
            progress("chaoscube", "품목 카탈로그 확인");
            self.last_request = Some(Instant::now());
            let (status, code, msg, body) = self.transport.fetch_cube_api_cancel("/fast-item-list", None, cancel);
            if status != "ok" {
                if status == "blocked" {
                    self.blocked = Some((code, msg));
                }
                return (None, String::new());
            }
            let Some(raw_list) = body
                .as_ref()
                .and_then(|b| b.get("rval"))
                .and_then(|r| r.get("data"))
                .and_then(|d| d.as_array())
            else {
                return (None, String::new());
            };
            let parsed: Vec<CatalogEntry> = raw_list
                .iter()
                .filter_map(|x| {
                    let id = x.get("id")?.as_i64()?;
                    let ko = x.get("ko").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let en = x.get("en").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let rarity = x.get("itemRarityType").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let aliases = x
                        .get("aliasesKo")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .split(',')
                        .map(|a| a.trim().to_string())
                        .filter(|a| !a.is_empty())
                        .collect();
                    Some(CatalogEntry { id, ko, en, rarity, aliases })
                })
                .collect();
            if let Ok(v) = serde_json::to_value(&parsed) {
                let _ = self.store.cache_put(fil_key, &utc_now(), &v);
            }
            catalog = Some(parsed);
        }
        chaoscube::resolve_cube_fil_entry(catalog.as_deref().unwrap_or(&[]), item, &dict.game)
    }

    fn cube_market_combos(season: &str, mode: &str) -> Vec<(&'static str, &'static str)> {
        let supported = [("ladder", "sc"), ("nonladder", "sc"), ("ladder", "hc")];
        let mut combos: Vec<(&'static str, &'static str)> = supported
            .into_iter()
            .filter(|&(s, m)| (season == "all" || s == season) && (mode == "all" || m == mode))
            .collect();
        if combos.is_empty() {
            if let (Some(s), Some(m)) = (
                match season {
                    "ladder" => Some("ladder"),
                    "nonladder" => Some("nonladder"),
                    _ => None,
                },
                match mode {
                    "sc" => Some("sc"),
                    "hc" => Some("hc"),
                    _ => None,
                },
            ) {
                combos.push((s, m));
            }
        }
        combos
    }

    pub fn cube_completed_history(
        &mut self,
        item: &Item,
        dict: &Dictionary,
        season: &str,
        mode: &str,
        platform: &str,
        force: bool,
        cancel: &AtomicBool,
        mut progress: impl FnMut(&str, &str),
    ) -> (Vec<Listing>, SiteResult) {
        let settings = self.store.settings().unwrap_or_default();
        if let Some((code, ref msg)) = self.blocked {
            return (
                Vec::new(),
                SiteResult {
                    status: "blocked".into(),
                    message: format!("{msg} 이 실행에서는 다시 요청하지 않습니다."),
                    http_code: code,
                    ..SiteResult::default()
                },
            );
        }
        let (fid_opt, fil_label) = self.cube_fil_entry(item, dict, &settings, cancel, &mut progress);
        if let Some((code, ref msg)) = self.blocked {
            return (
                Vec::new(),
                SiteResult {
                    status: "blocked".into(),
                    message: format!("{msg} 이 실행에서는 다시 요청하지 않습니다."),
                    http_code: code,
                    ..SiteResult::default()
                },
            );
        }
        let Some(fid) = fid_opt else {
            return (
                Vec::new(),
                SiteResult {
                    status: "empty".into(),
                    message: "카오스큐브 거래소 품목 목록에서 이 아이템을 찾지 못했습니다.".into(),
                    ..SiteResult::default()
                },
            );
        };
        let combos = Self::cube_market_combos(season, mode);
        let plat = chaoscube::cc_platform(platform);
        let mut data: Vec<Listing> = Vec::new();
        let mut read = 0usize;
        let mut ages: Vec<f64> = Vec::new();
        let mut issues: Vec<(String, String)> = Vec::new();
        let mut last_code: Option<u16> = None;

        for (s, m) in combos {
            if cancel.load(Ordering::Relaxed) || self.blocked.is_some() {
                break;
            }
            let payload = serde_json::json!({
                "d2REXGameType": "REIGN_OF_THE_WARLOCK",
                "d2REXPlatformType": plat,
                "d2REXServerLocation": "ASIA",
                "d2REXLadderType": chaoscube::cc_ladder(s).unwrap_or("LADDER"),
                "d2REXGameModeType": chaoscube::cc_mode(m).unwrap_or("SOFTCORE"),
                "onSalesBasicStatus": "TRADE_COMPLETED",
                "fastItemListId": fid,
                "pageable": {"page": 0, "size": 30},
                "sortable": {"column": "end_date", "direction": "DESC"},
            });
            let ckey = format!("chaoscube:v4:completed:{}", &sha256_hex(&payload.to_string())[..20]);
            if !force {
                if let Ok(Some((stamp, cached))) = self.store.cache(&ckey) {
                    if let Some(age) = cache_age_secs(&stamp) {
                        if age >= 0.0 && age < (settings.ttl * 60) as f64 {
                            ages.push(age);
                            read += cached.get("read").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            if let Some(arr) = cached.get("items") {
                                if let Ok(items) = serde_json::from_value::<Vec<Listing>>(arr.clone()) {
                                    data.extend(items);
                                }
                            }
                            continue;
                        }
                    }
                }
            }
            let gap = settings.site_gap.clamp(3, 15) as u64;
            if self.wait_gap(cancel, self.last_request, gap) {
                break;
            }
            progress("chaoscube", &format!("{} · {} 거래완료 내역 불러오는 중…", label_of(s), label_of(m)));
            self.last_request = Some(Instant::now());
            let (status, code, msg, body) = self.transport.fetch_cube_api_cancel("/add-item-conditions", Some(&payload), cancel);
            last_code = code;
            if status != "ok" {
                if status != "cancelled" {
                    issues.push((status.clone(), msg.clone()));
                }
                if status == "blocked" {
                    self.blocked = Some((code, msg));
                }
                break;
            }
            let now = utc_now();
            match body
                .as_ref()
                .ok_or_else(|| "empty".to_string())
                .and_then(|b| chaoscube::parse_cube_api_items(b, &now, true))
            {
                Ok((items, n)) => {
                    read += n;
                    let _ = self.store.cache_put(&ckey, &now, &serde_json::json!({"read": n, "items": items}));
                    data.extend(items);
                }
                Err(_) => {
                    issues.push(("error".into(), "카오스큐브 거래완료 응답 형식이 변경되었습니다.".into()));
                    break;
                }
            }
        }

        let mut terms = dict.terms(item);
        if !fil_label.is_empty() && matches!(item.kind.as_str(), "rare" | "magic" | "charm" | "jewel" | "other") {
            terms.insert(0, fil_label.clone());
        }
        let mut vq = Query::new(item.clone());
        vq.sites = vec!["chaoscube".into()];
        vq.side = "sell".into();
        vq.season = season.into();
        vq.mode = mode.into();
        vq.platform = platform.into();
        vq.completed = true;
        vq.ignore_options = true;
        vq.limit = 100;
        let validated = filter_rows(&data, &vq, &terms, None, &[]);
        let mut seen: IndexMap<String, Listing> = IndexMap::new();
        for r in validated {
            seen.entry(r.id.clone()).or_insert(r);
        }
        let mut rows: Vec<Listing> = seen.into_values().collect();
        rows.sort_by(|a, b| b.posted.cmp(&a.posted));
        if !rows.is_empty() {
            let _ = self.store.record_completed(item, &rows, Some(&dict.game), None);
        }
        let fl_part = if !fil_label.is_empty() { format!(" · {fil_label}") } else { String::new() };
        let mut notes = vec![format!("카오스큐브 실제 거래완료 {}건 조회{fl_part} (PC · 아시아)", rows.len())];
        let max_age = ages.into_iter().reduce(f64::max);
        if let Some(ma) = max_age {
            notes.push(format!("캐시 포함 ({}분 전)", (ma as i64) / 60));
        }
        if let Some((_, imsg)) = issues.last() {
            notes.push(imsg.clone());
        }
        let st = if !issues.is_empty() && rows.is_empty() {
            issues.last().unwrap().0.clone()
        } else if !rows.is_empty() {
            "ok".into()
        } else {
            "empty".into()
        };
        let res = SiteResult {
            status: st,
            message: notes.join(" · "),
            http_code: last_code,
            items: rows.clone(),
            read_count: read,
            result_count: rows.len(),
            cached_age: max_age.map(|v| v as i64),
            ..SiteResult::default()
        };
        (rows, res)
    }

    fn cube_api_search(
        &mut self,
        q: &Query,
        dict: &Dictionary,
        settings: &Settings,
        force: bool,
        cancel: &AtomicBool,
        progress: &mut impl FnMut(&str, &str),
    ) -> Option<SiteResult> {
        if q.side == "buy" {
            return None;
        }
        let (fid_opt, fil_label) = self.cube_fil_entry(&q.item, dict, settings, cancel, progress);
        if let Some((code, ref msg)) = self.blocked {
            return Some(SiteResult {
                status: "blocked".into(),
                message: format!("{msg} 이 실행에서는 다시 요청하지 않습니다."),
                http_code: code,
                ..SiteResult::default()
            });
        }
        let fid = fid_opt?;
        let combos = Self::cube_market_combos(&q.season, &q.mode);
        let plat = chaoscube::cc_platform(&q.platform);
        let mut statuses = vec![("IN_PROGRESS_SALE", false)];
        if q.completed {
            statuses.push(("TRADE_COMPLETED", true));
        }
        let mut data: Vec<Listing> = Vec::new();
        let mut read = 0usize;
        let mut ages: Vec<f64> = Vec::new();
        let mut issues: Vec<(String, String)> = Vec::new();
        let mut last_code: Option<u16> = None;
        let mut stop_all = false;

        for (s, m) in combos {
            if stop_all || cancel.load(Ordering::Relaxed) || self.blocked.is_some() {
                break;
            }
            for &(st_code, is_comp) in &statuses {
                if cancel.load(Ordering::Relaxed) || self.blocked.is_some() {
                    stop_all = true;
                    break;
                }
                let payload = serde_json::json!({
                    "d2REXGameType": "REIGN_OF_THE_WARLOCK",
                    "d2REXPlatformType": plat,
                    "d2REXServerLocation": "ASIA",
                    "d2REXLadderType": chaoscube::cc_ladder(s).unwrap_or("LADDER"),
                    "d2REXGameModeType": chaoscube::cc_mode(m).unwrap_or("SOFTCORE"),
                    "onSalesBasicStatus": st_code,
                    "fastItemListId": fid,
                    "pageable": {"page": 0, "size": 30},
                    "sortable": {"column": if is_comp { "end_date" } else { "create_date" }, "direction": "DESC"},
                });
                let ckey = format!("chaoscube:v3:api:{}", &sha256_hex(&payload.to_string())[..20]);
                if !force {
                    if let Ok(Some((stamp, cached))) = self.store.cache(&ckey) {
                        if let Some(age) = cache_age_secs(&stamp) {
                            if age >= 0.0 && age < (settings.ttl * 60) as f64 {
                                ages.push(age);
                                read += cached.get("read").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                                if let Some(arr) = cached.get("items") {
                                    if let Ok(items) = serde_json::from_value::<Vec<Listing>>(arr.clone()) {
                                        data.extend(items);
                                    }
                                }
                                continue;
                            }
                        }
                    }
                }
                let gap = settings.site_gap.clamp(3, 15) as u64;
                if self.wait_gap(cancel, self.last_request, gap) {
                    stop_all = true;
                    break;
                }
                let lbl = format!("{} · {}{}", label_of(s), label_of(m), if is_comp { " 완료글" } else { " 판매" });
                progress("chaoscube", &format!("{lbl} 검색 중…"));
                self.last_request = Some(Instant::now());
                let (status, code, msg, body) = self.transport.fetch_cube_api_cancel("/add-item-conditions", Some(&payload), cancel);
                last_code = code;
                if status != "ok" {
                    if status != "cancelled" {
                        issues.push((status.clone(), msg.clone()));
                    }
                    if status == "blocked" {
                        self.blocked = Some((code, msg));
                    }
                    stop_all = true;
                    break;
                }
                let now = utc_now();
                match body
                    .as_ref()
                    .ok_or_else(|| "empty".to_string())
                    .and_then(|b| chaoscube::parse_cube_api_items(b, &now, is_comp))
                {
                    Ok((items, n)) => {
                        read += n;
                        let _ = self.store.cache_put(&ckey, &now, &serde_json::json!({"read": n, "items": items}));
                        data.extend(items);
                    }
                    Err(_) => {
                        issues.push(("error".into(), "카오스큐브 거래소 응답 형식이 변경되었습니다.".into()));
                        stop_all = true;
                        break;
                    }
                }
            }
        }

        let is_cat_kind = matches!(q.item.kind.as_str(), "rare" | "magic" | "charm" | "jewel" | "other");
        let fl_part = if !fil_label.is_empty() && is_cat_kind {
            format!(" · {fil_label}")
        } else {
            String::new()
        };
        let mut notes = vec![format!("거래소 매물 {read}건 확인{fl_part} (PC · 아시아)")];
        if q.completed {
            notes.push("완료글 포함".into());
        }
        let max_age = ages.into_iter().reduce(f64::max);
        if let Some(ma) = max_age {
            notes.push(format!("캐시 포함 (최대 {}분 전)", (ma as i64) / 60));
        }
        if cancel.load(Ordering::Relaxed) {
            notes.push("중지됨".into());
        }
        if let Some((_, imsg)) = issues.last() {
            notes.push(imsg.clone());
        }
        let mut supported = IndexMap::new();
        supported.insert("ladder".into(), true);
        supported.insert("mode".into(), true);
        supported.insert("platform".into(), true);
        supported.insert("side".into(), false);
        supported.insert("history".into(), q.completed);
        supported.insert("numeric_search".into(), true);
        let st = if !issues.is_empty() && data.is_empty() {
            issues.last().unwrap().0.clone()
        } else {
            "ok".into()
        };
        Some(SiteResult {
            status: st,
            message: notes.join(" · "),
            http_code: last_code,
            items: data,
            read_count: read,
            result_count: 0,
            supports_observed: supported,
            cached_age: max_age.map(|v| v as i64),
            matched_category: if is_cat_kind { fil_label } else { String::new() },
            ..SiteResult::default()
        })
    }

    fn cube(
        &mut self,
        q: &Query,
        dict: &Dictionary,
        settings: &Settings,
        force: bool,
        cancel: &AtomicBool,
        progress: &mut impl FnMut(&str, &str),
    ) -> SiteResult {
        if let Some((code, ref msg)) = self.blocked {
            return SiteResult {
                status: "blocked".into(),
                message: format!("{msg} 이 실행에서는 다시 요청하지 않습니다."),
                http_code: code,
                ..SiteResult::default()
            };
        }
        if let Some(api_res) = self.cube_api_search(q, dict, settings, force, cancel, progress) {
            return api_res;
        }
        if let Some((code, ref msg)) = self.blocked {
            return SiteResult {
                status: "blocked".into(),
                message: format!("{msg} 이 실행에서는 다시 요청하지 않습니다."),
                http_code: code,
                ..SiteResult::default()
            };
        }

        let mut routes: Vec<(Option<&str>, Option<&str>, String, String)> = chaoscube::chaoscube_routes(q)
            .into_iter()
            .map(|(s, m, k, u)| (Some(s), Some(m), k.to_string(), u))
            .collect();
        let board_url = chaoscube::chaoscube_board_route(q);
        if routes.is_empty() && board_url.is_none() {
            return SiteResult {
                status: "unsupported".into(),
                message: "자동 조회 불가: 이 구매/모드/플랫폼 조건은 브라우저에서 확인해 주세요.".into(),
                ..SiteResult::default()
            };
        }
        let term = chaoscube::chaoscube_board_term(q);
        if let Some(bu) = board_url {
            routes.push((None, None, format!("board-{}", &sha256_hex(&term)[..16]), bu));
        }

        let mut data: Vec<Listing> = Vec::new();
        let mut read = 0usize;
        let mut exchange_read = 0usize;
        let mut board_read = 0usize;
        let mut ages: Vec<f64> = Vec::new();
        let mut issues: Vec<(String, String)> = Vec::new();
        let mut last_code: Option<u16> = None;

        for (s_opt, m_opt, key, url) in &routes {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let ckey = format!("chaoscube:v1:{key}");
            if !force {
                if let Ok(Some((stamp, cached))) = self.store.cache(&ckey) {
                    if let Some(age) = cache_age_secs(&stamp) {
                        if age >= 0.0 && age < (settings.ttl * 60) as f64 {
                            ages.push(age);
                            let n = cached.get("read").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                            read += n;
                            if s_opt.is_some() { exchange_read += n; } else { board_read += n; }
                            if let Some(arr) = cached.get("items") {
                                if let Ok(items) = serde_json::from_value::<Vec<Listing>>(arr.clone()) {
                                    data.extend(items);
                                }
                            }
                            continue;
                        }
                    }
                }
            }
            let gap = settings.site_gap.clamp(3, 15) as u64;
            if self.wait_gap(cancel, self.last_request, gap) {
                break;
            }
            if let (Some(s), Some(m)) = (*s_opt, *m_opt) {
                progress("chaoscube", &format!("{} · {} 첫 페이지", label_of(s), label_of(m)));
            } else {
                progress("chaoscube", "통합 게시글 검색 첫 페이지");
            }
            self.last_request = Some(Instant::now());
            let (status, code, msg, body) = self.transport.get_public_cancel(url, cancel);
            last_code = code;
            if status != "ok" {
                if status != "cancelled" {
                    issues.push((status.clone(), msg.clone()));
                }
                if status == "blocked" {
                    self.blocked = Some((code, msg));
                }
                break;
            }
            let stamp = utc_now();
            let parsed = if let (Some(s), Some(m)) = (*s_opt, *m_opt) {
                chaoscube::parse_exchange(&body, (s, m), &stamp)
            } else {
                chaoscube::parse_board(&body, &term, &stamp)
            };
            match parsed {
                Ok((items, n)) => {
                    read += n;
                    if s_opt.is_some() { exchange_read += n; } else { board_read += n; }
                    let _ = self.store.cache_put(&ckey, &stamp, &serde_json::json!({"read": n, "items": items}));
                    data.extend(items);
                }
                Err(_) => {
                    issues.push((
                        "error".into(),
                        "카오스큐브 결과를 읽는 중 문제가 생겼습니다. 사이트 구조가 바뀌었을 수 있습니다.".into(),
                    ));
                    break;
                }
            }
        }

        let mut notes = vec![
            format!("공개 거래소 {exchange_read}행 / 통합 게시글 {board_read}행 검사 · 전체 시장 건수 아님"),
            "게시판은 방향이 명시된 거래글만 · 기기 미표기 · 완료가 미확인".into(),
        ];
        if routes.iter().any(|(s, _, _, _)| s.is_some()) {
            notes.push("거래소: PC/아시아/DLC 프리셋".into());
        }
        if matches!(q.season.as_str(), "all" | "nonladder") && matches!(q.mode.as_str(), "all" | "hc") {
            notes.push("비래더 하드 거래소 미확인".into());
        }
        let max_age = ages.into_iter().reduce(f64::max);
        if let Some(ma) = max_age {
            notes.push(format!("캐시 포함 (최대 {}분 전)", (ma as i64) / 60));
        }
        if cancel.load(Ordering::Relaxed) {
            notes.push("중지됨".into());
        }
        if let Some((_, imsg)) = issues.last() {
            notes.push(imsg.clone());
        }
        let mut supported = IndexMap::new();
        supported.insert("ladder".into(), read > 0);
        supported.insert("mode".into(), read > 0);
        supported.insert("platform".into(), exchange_read > 0);
        supported.insert("side".into(), board_read > 0);
        supported.insert("history".into(), false);
        supported.insert("numeric_search".into(), false);

        SiteResult {
            status: issues.last().map(|(s, _)| s.clone()).unwrap_or_else(|| "ok".into()),
            message: notes.join(" · "),
            http_code: last_code,
            items: data,
            read_count: read,
            supports_observed: supported,
            cached_age: max_age.map(|v| v as i64),
            ..SiteResult::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use d2r_data::DataBundle;
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct MockTransport {
        cube_fil: Value,
        cube_items: Value,
        cube_completed: Value,
        traderie_resp: Mutex<Option<(String, Option<u16>, String, Option<Value>)>>,
        calls: Mutex<Vec<String>>,
    }

    impl HttpTransport for MockTransport {
        fn get_public(&self, url: &str) -> (String, Option<u16>, String, String) {
            self.calls.lock().unwrap().push(format!("PUBLIC:{url}"));
            ("error".into(), Some(404), "mock".into(), String::new())
        }
        fn fetch_traderie(&self, url: &str) -> (String, Option<u16>, String, Option<Value>) {
            self.calls.lock().unwrap().push(format!("TRADERIE:{url}"));
            self.traderie_resp
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(("blocked".into(), Some(403), "챌린지 또는 서버 접근 제한".into(), None))
        }
        fn fetch_cube_api(&self, path: &str, payload: Option<&Value>) -> (String, Option<u16>, String, Option<Value>) {
            self.calls.lock().unwrap().push(format!("CUBE:{path}"));
            if path == "/fast-item-list" {
                return ("ok".into(), Some(200), String::new(), Some(self.cube_fil.clone()));
            }
            let is_comp = payload
                .and_then(|p| p.get("onSalesBasicStatus"))
                .and_then(|v| v.as_str())
                == Some("TRADE_COMPLETED");
            let body = if is_comp {
                self.cube_completed.clone()
            } else {
                self.cube_items.clone()
            };
            ("ok".into(), Some(200), String::new(), Some(body))
        }
    }

    fn load_dict() -> Dictionary {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
        Dictionary::from_bundle(&bundle)
    }

    #[test]
    fn chaoscube_maps_rotw_jewel_pierce_and_mastery_options() {
        let opt = |name: &str, v: f64| {
            serde_json::json!({
                "on_sales_item_option_filter_name_ko": name,
                "on_sales_item_option_modifier_name_ko": name,
                "on_sales_item_option_is_fixed_value": false,
                "on_sales_item_option_values": [{"item_option_value_number_value": v, "item_option_value_range_value": format!("{name} {v}")}]
            })
        };
        let payload = serde_json::json!({"rval": {"totalCount": 1, "data": [{
            "id": 1, "onSalesBasicStatus": "IN_PROGRESS_SALE", "onSaleMarketType": "SELLOFF", "amount": 1000,
            "onSalesItemBasicNameKo": "감시자의 빛", "onSalesItemBasicNameEn": "Guardian's Light",
            "onSalesItemBasicNameBaseKo": "주얼", "onSalesItemBasicNameBaseEn": "Jewel",
            "onSalesItemBasicItemRarityType": "UNIQUE", "d2REXLadderType": "LADDER",
            "d2REXGameModeType": "SOFTCORE", "d2REXPlatformType": "PC", "createDate": "2026-12-03T01:00:00Z",
            "onSalesItemOptions": [
                opt("마법 기술 피해", 7.0), opt("적 마법 저항", -8.0),
                opt("적 물리 피해 저항", -9.0), opt("독 기술 피해", 6.0), opt("모든 능력치", 6.0)
            ]
        }]}});
        let (rows, _) = chaoscube::parse_cube_api_items(&payload, "2026-12-05", false).expect("parse");
        let o = &rows[0].options;
        assert_eq!(o.get("passive_mag_mastery").and_then(|v| v.as_f64()), Some(7.0), "{o:?}");
        assert_eq!(o.get("passive_mag_pierce").and_then(|v| v.as_f64()), Some(-8.0), "{o:?}");
        assert_eq!(o.get("passive_dmg_pierce").and_then(|v| v.as_f64()), Some(-9.0), "{o:?}");
        assert_eq!(o.get("passive_pois_mastery").and_then(|v| v.as_f64()), Some(6.0), "{o:?}");
        assert_eq!(o.get("all_stats").and_then(|v| v.as_f64()), Some(6.0), "{o:?}");
        assert!(!o.contains_key("dmg"), "{o:?}");
    }

    #[test]
    fn chaoscube_maps_experience_and_vendor_price_options() {
        let opt = |fko: &str, mko: &str, v: f64| {
            serde_json::json!({
                "on_sales_item_option_filter_name_ko": fko,
                "on_sales_item_option_modifier_name_ko": mko,
                "on_sales_item_option_is_fixed_value": false,
                "on_sales_item_option_values": [{"item_option_value_number_value": v, "item_option_value_range_value": ""}]
            })
        };
        let row = |id: i64, ko: &str, en: &str, opts: Vec<Value>| {
            serde_json::json!({
                "id": id, "onSalesBasicStatus": "IN_PROGRESS_SALE", "onSaleMarketType": "SELLOFF", "amount": 1000,
                "onSalesItemBasicNameKo": ko, "onSalesItemBasicNameEn": en,
                "onSalesItemBasicItemRarityType": "UNIQUE", "d2REXLadderType": "LADDER",
                "d2REXGameModeType": "SOFTCORE", "d2REXPlatformType": "PC", "createDate": "2026-12-03T01:00:00Z",
                "onSalesItemOptions": opts
            })
        };
        let payload = serde_json::json!({"rval": {"totalCount": 3, "data": [
            row(1, "어나이얼러스", "Annihilus", vec![opt("경험치 획득량", "경험치 획득량 +$0%", 8.0), opt("모든 저항", "모든 저항 +$0", 16.0)]),
            row(2, "보호자의 서리", "Protector's Frost", vec![opt("경험치 획득량", "경험치 획득량 +$0%", 5.0), opt("적의 냉기 저항", "적의 냉기 저항 -$0%", -10.0)]),
            row(3, "기드의 행운", "Gheed's Fortune", vec![opt("상점 물품 가격", "상점 물품 가격 $0% 하락", 12.0), opt("괴물에게서 얻는 금화", "괴물에게서 얻는 금화 $0% 증가", 120.0)]),
        ]}});
        let (rows, _) = chaoscube::parse_cube_api_items(&payload, "2026-12-05", false).expect("parse");
        let get = |i: usize, k: &str| rows[i].options.get(k).and_then(|v| v.as_f64());
        assert_eq!(get(0, "item_addexperience"), Some(8.0), "{:?}", rows[0].options);
        assert_eq!(get(0, "@res"), Some(16.0), "{:?}", rows[0].options);
        assert_eq!(get(1, "item_addexperience"), Some(5.0), "{:?}", rows[1].options);
        assert_eq!(get(1, "passive_cold_pierce"), Some(-10.0), "{:?}", rows[1].options);
        assert_eq!(get(2, "item_reducedprices"), Some(12.0), "{:?}", rows[2].options);
        assert_eq!(get(2, "gf"), Some(120.0), "{:?}", rows[2].options);
    }

    #[test]
    fn traderie_single_skill_line_is_not_its_skill_tree() {
        let rare = |line: &str| Item {
            ko: "분노의 바이저".into(),
            kind: "rare".into(),
            base: "퓨리 바이저 / Fury Visor".into(),
            options: vec![[line.into(), "3".into(), "".into()]],
            ..Item::default()
        };
        // War Cry (single skill) must never become the Warcries tree filter (prop 406).
        for line in ["+3 전장의 함성 (야만용사 전용)", "+3 to War Cry (Barbarian Only)"] {
            let picks = traderie::rare_auto_filters(&rare(line));
            assert!(picks.iter().all(|(pid, _, _)| *pid != 406), "{line}: {picks:?}");
        }
        // A bare tree name in single-skill shape stays the tree.
        for line in ["+3 함성 (야만용사 전용)", "함성 기술 +3 (야만용사 전용)"] {
            let picks = traderie::rare_auto_filters(&rare(line));
            assert_eq!(picks.first().map(|p| (p.0, p.1)), Some((406, 3)), "{line}: {picks:?}");
        }
    }

    #[test]
    fn offline_chaoscube_api_active_and_completed_and_traderie_opt_in_policy() {
        let dict = load_dict();
        let home = std::env::temp_dir().join(format!("d2r_net_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let store = Store::open(Some(home.clone())).expect("store");

        let transport = MockTransport {
            cube_fil: serde_json::json!({
                "rval": {
                    "data": [
                        {"id": 501, "ko": "슬픔", "en": "Grief", "itemRarityType": "RUNE_WORD", "aliasesKo": "고뇌"},
                        {"id": 901, "ko": "레어 써클릿 악마술사 스킬", "en": "", "itemRarityType": "RARE", "aliasesKo": "워록 써클릿"},
                        {"id": 902, "ko": "레어 써클릿 원소술사 스킬", "en": "", "itemRarityType": "RARE", "aliasesKo": "소서 써클릿"}
                    ]
                }
            }),
            cube_items: serde_json::json!({
                "rval": {
                    "totalCount": 1,
                    "data": [{
                        "id": 77701,
                        "onSalesBasicStatus": "IN_PROGRESS_SALE",
                        "onSaleMarketType": "SELLOFF",
                        "amount": 25000,
                        "onSalesItemBasicNameKo": "슬픔",
                        "onSalesItemBasicNameEn": "Grief",
                        "onSalesItemBasicNameBaseKo": "버서커 액스",
                        "onSalesItemBasicNameBaseEn": "Berserker Axe",
                        "onSalesItemBasicItemRarityType": "RUNE_WORD",
                        "onSalesItemBasicSocketCount": 5,
                        "d2REXLadderType": "LADDER",
                        "d2REXGameModeType": "SOFTCORE",
                        "d2REXPlatformType": "PC",
                        "createDate": "2026-12-03T01:00:00Z",
                        "onSalesItemOptions": [
                            {
                                "on_sales_item_option_filter_name_ko": "피해 +",
                                "on_sales_item_option_modifier_name_ko": "피해 +$0",
                                "on_sales_item_option_is_fixed_value": false,
                                "on_sales_item_option_values": [{"item_option_value_number_value": 385, "item_option_value_range_value": "피해 +385"}]
                            }
                        ]
                    }]
                }
            }),
            cube_completed: serde_json::json!({
                "rval": {
                    "totalCount": 1,
                    "data": [{
                        "id": 88801,
                        "onSalesBasicStatus": "TRADE_COMPLETED",
                        "onSaleMarketType": "SELLOFF",
                        "amount": 22000,
                        "onSalesItemBasicNameKo": "슬픔",
                        "onSalesItemBasicNameEn": "Grief",
                        "onSalesItemBasicNameBaseKo": "버서커 액스",
                        "onSalesItemBasicItemRarityType": "RUNE_WORD",
                        "d2REXLadderType": "LADDER",
                        "d2REXGameModeType": "SOFTCORE",
                        "d2REXPlatformType": "PC",
                        "endDate": "2026-12-02T14:00:00Z",
                        "onSalesItemOptions": []
                    }]
                }
            }),
            traderie_resp: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
        };

        let mut engine = Engine::with_transport(store, transport);
        engine.skip_rate_sleep = true;

        // 1. Grief search: verify opt-out guard when traderie_enabled is explicitly turned OFF
        let mut st_off = engine.store.settings().unwrap();
        st_off.traderie_enabled = false;
        engine.store.save_settings(&st_off).unwrap();
        let grief = Item {
            ko: "슬픔".into(),
            en: "Grief".into(),
            kind: "runeword".into(),
            base: "버서커 액스 / Berserker Axe".into(),
            sockets: 5,
            ..Item::default()
        };
        let mut q = Query::new(grief.clone());
        q.season = "ladder".into();
        q.mode = "sc".into();
        q.platform = "pc".into();
        let cancel = AtomicBool::new(false);
        let (rows, res) = engine.run(&q, &dict, false, true, &cancel, |_, _| {});
        assert_eq!(res["chaoscube"].status, "ok");
        assert_eq!(res["traderie"].status, "blocked");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].price, Some(25000.0));
        assert_eq!(rows[0].options.get("dmg").and_then(|v| v.as_f64()), Some(385.0));

        // 2. Completed history fetches TRADE_COMPLETED and records real endDate
        let (comp_rows, comp_res) = engine.cube_completed_history(&grief, &dict, "ladder", "sc", "pc", false, &cancel, |_, _| {});
        assert_eq!(comp_res.status, "ok");
        assert_eq!(comp_rows.len(), 1);
        assert!(comp_rows[0].completed);
        assert_eq!(comp_rows[0].price, Some(22000.0));

        // 3. Rare Warlock Circlet category + Traderie direct URL + 403 fail-closed
        let circlet = Item {
            ko: "구울관모".into(),
            kind: "rare".into(),
            base: "써클릿 / Circlet".into(),
            options: vec![
                ["기괴 기술 +2 (악마술사 전용)".into(), "2".into(), "".into()],
                ["시전 속도".into(), "20".into(), "%".into()],
                ["모든 저항".into(), "18".into(), "".into()],
            ],
            ..Item::default()
        };
        let mut qc = Query::new(circlet.clone());
        qc.season = "ladder".into();
        qc.mode = "sc".into();
        qc.platform = "pc".into();
        let tr_links = links_for_site("traderie", &qc);
        assert!(tr_links[0].label.contains("필터 직행 (레어 써클릿)"));
        assert!(tr_links[0].url.contains("3694218278"));
        assert!(tr_links[0].url.contains("prop_1547Min=2"));
        assert!(tr_links[0].url.contains("prop_520Min=20"));

        // Enable Traderie -> hits mock 403 -> session blocked, second search makes 0 Traderie calls
        let mut st = engine.store.settings().unwrap();
        st.traderie_enabled = true;
        engine.store.save_settings(&st).unwrap();
        let (_, res1) = engine.run(&qc, &dict, true, true, &cancel, |_, _| {});
        assert_eq!(res1["traderie"].status, "limited");
        let calls_after_1 = engine.transport.calls.lock().unwrap().iter().filter(|c| c.starts_with("TRADERIE:")).count();
        assert_eq!(calls_after_1, 1);
        let (_, res2) = engine.run(&qc, &dict, true, true, &cancel, |_, _| {});
        assert_eq!(res2["traderie"].status, "limited");
        let calls_after_2 = engine.transport.calls.lock().unwrap().iter().filter(|c| c.starts_with("TRADERIE:")).count();
        assert_eq!(calls_after_2, 1, "must NOT retry Traderie after 403 in same session");

        // 4. Nuxt decoder handles `,fetch:` inside string literals cleanly
        let nuxt_html = r#"<script>window.__NUXT__=(function(a){return {layout:"default",data:[{enteredSearchText:a,total:1,items:[{id:1,title:"Grief,fetch:offer"}]}],fetch:{},error:null}}( "Grief" ));</script>"#;
        let decoded = chaoscube::decode_nuxt(nuxt_html).expect("decode_nuxt with ,fetch: in string");
        assert_eq!(decoded["items"][0]["title"], "Grief,fetch:offer");

        // 5. Traderie amount > i32::MAX must become None, never wrap negative
        let tr_payload = serde_json::json!({
            "listings": [{
                "id": "abc123",
                "item_id": "3694218278",
                "selling": true,
                "active": true,
                "completed": false,
                "amount": 2147483648_i64,
                "properties": [
                    {"name": "ladder", "type": "bool", "bool": true},
                    {"name": "mode", "type": "string", "string": "softcore"},
                    {"name": "platform", "type": "string", "string": "PC"}
                ],
                "prices": []
            }]
        });
        let (tr_rows, _, _) = traderie::listings(&tr_payload, &qc, "3694218278", "sell", "2026-12-03T00:00:00Z", "레어 써클릿", "Circlet", &dict.game).expect("traderie parse");
        assert_eq!(tr_rows.len(), 1);
        assert_eq!(tr_rows[0].quantity, None, "amount > i32::MAX must map to None");

        // 6. ChaosCube rare board route & term helper must agree on "레어 써클릿"
        let mut q_rare_buy = qc.clone();
        q_rare_buy.side = "buy".into();
        let bterm = chaoscube::chaoscube_board_term(&q_rare_buy);
        assert_eq!(bterm, "레어 써클릿");
        let broute = chaoscube::chaoscube_board_route(&q_rare_buy).expect("board route");
        assert!(broute.contains("%EB%A0%88%EC%96%B4%20%EC%8D%A8%ED%81%B4%EB%A6%BF"));

        // 7. WinHTTP pre-cancelled request aborts immediately without making network I/O
        let cancelled = AtomicBool::new(true);
        let cancel_res = http_win::request_with_cancel(
            "GET",
            "https://example.invalid/",
            &[],
            None,
            1024,
            true,
            5000,
            Some(&cancelled),
        );
        assert_eq!(cancel_res.unwrap_err(), "cancelled");

        // 8. Rare mode with side="both" must request both selling=true and selling=false on Traderie
        struct BothRareTransport {
            urls: std::sync::Mutex<Vec<String>>,
        }
        impl HttpTransport for BothRareTransport {
            fn get_public(&self, _url: &str) -> (String, Option<u16>, String, String) {
                ("ok".into(), Some(200), String::new(), String::new())
            }
            fn fetch_traderie(&self, url: &str) -> (String, Option<u16>, String, Option<Value>) {
                self.urls.lock().unwrap().push(url.to_string());
                ("ok".into(), Some(200), String::new(), Some(serde_json::json!({"listings": []})))
            }
            fn fetch_cube_api(&self, _path: &str, _payload: Option<&Value>) -> (String, Option<u16>, String, Option<Value>) {
                ("ok".into(), Some(200), String::new(), Some(serde_json::json!({"rval": {"data": []}})))
            }
        }
        let home2 = std::env::temp_dir().join(format!("d2r-net-both-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home2);
        let store2 = Store::open(Some(home2.clone())).unwrap();
        let mut eng2 = Engine::with_transport(store2, BothRareTransport { urls: std::sync::Mutex::new(Vec::new()) });
        eng2.skip_rate_sleep = true;
        let mut q_both = qc.clone();
        q_both.sites = vec!["traderie".into()];
        q_both.side = "both".into();
        let (_, _) = eng2.run(&q_both, &dict, true, true, &cancel, |_, _| {});
        let urls = eng2.transport.urls.lock().unwrap();
        assert!(urls.iter().any(|u| u.contains("selling=true")), "missing selling=true in {:?}", *urls);
        assert!(urls.iter().any(|u| u.contains("selling=false")), "missing selling=false in {:?}", *urls);
        drop(urls);
        drop(eng2);
        let _ = std::fs::remove_dir_all(&home2);

        let _ = std::fs::remove_dir_all(&home);
    }
}
