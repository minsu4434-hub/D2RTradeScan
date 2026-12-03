#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use d2r_core::appraisal::{Appraisal, appraise_item};
use d2r_core::model::{
    Dictionary, Item, KINDS, Listing, Query, data_warnings, label_of,
};
use d2r_core::pricing::{KeyRoll, MatchScore, item_key_rolls, score_listing, summarize_prices};
use d2r_core::text::{OPTIONS, option_key};
use d2r_data::{DataBundle, TooltipSpec};
use d2r_net::{Engine, Link, LiveTransport, SiteResult, links_for_site, traderie::TERMS_NOTICE};
use d2r_ocr::{PaddleOcrV5, decode_rgb_bytes, recognize_image};
use d2r_store::{HistoryRow, RunRecord, Settings, Store, TraderieTermRow};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

struct AppState {
    app_root: PathBuf,
    dict: Arc<Dictionary>,
    tooltips: IndexMap<String, TooltipSpec>,
    ocr: Arc<OnceLock<Result<PaddleOcrV5, String>>>,
    /// Independent Store handle (opens short-lived SQLite connections with 8s busy timeout)
    /// so UI commands (history, runs, settings, backup) never block on an active search mutex.
    store: Store,
    engine: Arc<Mutex<Engine<LiveTransport>>>,
    cancel_flag: Arc<AtomicBool>,
    net_busy: Arc<AtomicBool>,
}

struct BusyGuard(Arc<AtomicBool>);
impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Normalize UI filter keys (e.g., "시전 속도" -> "fcr") at the Rust boundary before search or link building.
fn normalize_query_filters(q: &mut Query) {
    for (key, _, _) in &mut q.filters {
        let canon = option_key(key);
        if !canon.is_empty() {
            *key = canon;
        }
    }
}

impl AppState {
    fn ensure_ocr(&self) -> Result<&PaddleOcrV5, String> {
        let res = self.ocr.get_or_init(|| {
            let ppocr_dir = self.app_root.join("models").join("ppocr");
            let dll_path = resolve_ort_dll(&self.app_root);
            PaddleOcrV5::load(&ppocr_dir, &dll_path).map_err(|e| format!("OCR 모델 로드 실패: {e}"))
        });
        res.as_ref().map_err(|e| e.clone())
    }
}

fn resolve_app_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("data").join("items.csv").is_file() {
                return dir.to_path_buf();
            }
        }
    }
    // Development fallback: workspace root relative to CARGO_MANIFEST_DIR
    let dev_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    if dev_root.join("data").join("items.csv").is_file() {
        return dev_root;
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn resolve_ort_dll(app_root: &Path) -> PathBuf {
    let beside_exe = app_root.join("onnxruntime.dll");
    if beside_exe.is_file() {
        return beside_exe;
    }
    app_root.join("models").join("onnxruntime.dll")
}

fn resolve_store_dir(app_root: &Path) -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("D2R_DATA") {
        if !custom.trim().is_empty() {
            return Some(PathBuf::from(custom));
        }
    }
    // Portable mode when running from a packaged portable folder containing `onnxruntime.dll` beside the exe
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("onnxruntime.dll").is_file() {
                return Some(dir.join("userdata"));
            }
        }
    }
    let _ = app_root;
    None
}

#[derive(Serialize)]
struct BootstrapData {
    app_version: String,
    settings: Settings,
    tooltips: IndexMap<String, TooltipSpec>,
    kinds: Vec<(String, String)>,
    options_catalog: Vec<(String, String)>,
    options_aliases: Vec<(String, Vec<String>)>,
    runs: Vec<RunRecord>,
    ocr_ready: bool,
    ocr_error: Option<String>,
    traderie_notice: String,
    data_dir: String,
}

#[derive(Serialize)]
struct OcrResponse {
    item: Item,
    engine_info: String,
    appraisal: Appraisal,
    key_rolls: Vec<KeyRoll>,
    warnings: Vec<String>,
    elapsed_ms: u64,
}

#[derive(Serialize)]
struct LookupCandidate {
    kind: String,
    kind_label: String,
    ko: String,
    en: String,
    tier: String,
}

#[derive(Serialize)]
struct LookupResponse {
    candidates: Vec<LookupCandidate>,
    item: Option<Item>,
    appraisal: Option<Appraisal>,
    key_rolls: Vec<KeyRoll>,
}

#[derive(Serialize)]
struct AppraiseResponse {
    appraisal: Appraisal,
    key_rolls: Vec<KeyRoll>,
    warnings: Vec<String>,
}

#[derive(Serialize)]
struct ScoredListing {
    listing: Listing,
    score: MatchScore,
}

#[derive(Serialize)]
struct SearchResponse {
    rows: Vec<ScoredListing>,
    summary_my: String,
    summary_price: String,
    statuses: IndexMap<String, SiteResult>,
    links: IndexMap<String, Vec<Link>>,
    appraisal: Appraisal,
}

#[derive(Serialize)]
struct CompletedResponse {
    rows: Vec<Listing>,
    status: SiteResult,
    history: Vec<HistoryRow>,
    traderie_history: Vec<TraderieTermRow>,
}

#[derive(Serialize)]
struct HistoryResponse {
    history: Vec<HistoryRow>,
    traderie_history: Vec<TraderieTermRow>,
}

#[derive(Deserialize)]
struct CropRect {
    x1: u32,
    y1: u32,
    x2: u32,
    y2: u32,
}

#[tauri::command]
fn cmd_bootstrap(state: State<'_, AppState>) -> Result<BootstrapData, String> {
    let settings = state.store.settings().unwrap_or_default();
    let runs = state.store.runs().unwrap_or_default();
    let data_dir = state.store.home.to_string_lossy().into_owned();
    let kinds = KINDS
        .iter()
        .map(|&k| (k.to_string(), label_of(k).to_string()))
        .collect();
    let options_catalog = OPTIONS
        .iter()
        .map(|(k, aliases)| ((*k).to_string(), aliases.first().copied().unwrap_or(*k).to_string()))
        .collect();
    let options_aliases = OPTIONS
        .iter()
        .map(|(k, aliases)| ((*k).to_string(), aliases.iter().map(|s| (*s).to_string()).collect()))
        .collect();
    let ocr_ready = state.ocr.get().is_some_and(|r| r.is_ok());
    let ocr_error = state.ocr.get().and_then(|r| r.as_ref().err().cloned());
    Ok(BootstrapData {
        app_version: "2.0.0-rust".to_string(),
        settings,
        tooltips: state.tooltips.clone(),
        kinds,
        options_catalog,
        options_aliases,
        runs,
        ocr_ready,
        ocr_error,
        traderie_notice: TERMS_NOTICE.to_string(),
        data_dir,
    })
}

fn run_ocr_on_rgb(
    mut rgb: image::RgbImage,
    crop: Option<CropRect>,
    langs: &[String],
    state: &AppState,
) -> Result<OcrResponse, String> {
    if let Some(c) = crop {
        let w = rgb.width();
        let h = rgb.height();
        let x1 = c.x1.min(w.saturating_sub(1));
        let y1 = c.y1.min(h.saturating_sub(1));
        let x2 = c.x2.min(w);
        let y2 = c.y2.min(h);
        if x2 > x1 + 4 && y2 > y1 + 4 {
            rgb = image::imageops::crop_imm(&rgb, x1, y1, x2 - x1, y2 - y1).to_image();
        }
    }
    let t0 = Instant::now();
    let ocr = state.ensure_ocr()?;
    let lang_refs: Vec<&str> = if langs.is_empty() {
        vec!["ko", "en"]
    } else {
        langs.iter().map(|s| s.as_str()).collect()
    };
    let (item, engine_info) =
        recognize_image(&rgb, &lang_refs, &state.dict, ocr).map_err(|e| format!("OCR 실패: {e}"))?;
    let appraisal = appraise_item(&item, &state.dict.game);
    let key_rolls = item_key_rolls(&item, &state.dict.game);
    let warnings = data_warnings(&item);
    Ok(OcrResponse {
        item,
        engine_info,
        appraisal,
        key_rolls,
        warnings,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

#[tauri::command]
async fn cmd_ocr_bytes(
    request: tauri::ipc::Request<'_>,
    state: State<'_, AppState>,
) -> Result<OcrResponse, String> {
    let bytes: Vec<u8> = match request.body() {
        tauri::ipc::InvokeBody::Raw(b) => b.clone(),
        tauri::ipc::InvokeBody::Json(serde_json::Value::Array(arr)) => {
            arr.iter()
                .map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| "이미지 바이트 배열 형식이 올바르지 않습니다.".to_string())?
        }
        tauri::ipc::InvokeBody::Json(v) => {
            return Err(format!("지원하지 않는 이미지 IPC 형식입니다: {}", v.is_object()));
        }
    };
    if bytes.is_empty() || bytes.len() > 40_000_000 {
        return Err("이미지 크기가 비어 있거나 40MB를 초과했습니다.".into());
    }
    let crop = request
        .headers()
        .get("x-d2r-crop")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            let nums: Vec<u32> = s.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            if nums.len() == 4 {
                Some(CropRect { x1: nums[0], y1: nums[1], x2: nums[2], y2: nums[3] })
            } else {
                None
            }
        });
    let langs: Vec<String> = request
        .headers()
        .get("x-d2r-langs")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect())
        .unwrap_or_else(|| vec!["ko".into(), "en".into()]);

    let app_root = state.app_root.clone();
    let dict = Arc::clone(&state.dict);
    let ocr = Arc::clone(&state.ocr);
    tauri::async_runtime::spawn_blocking(move || {
        // Enforce 28MP dimension guard BEFORE allocating decoded RGB buffer
        let mut rgb = decode_rgb_bytes(&bytes).map_err(|e| format!("이미지 디코딩 실패: {e}"))?;
        let res = ocr.get_or_init(|| {
            let ppocr_dir = app_root.join("models").join("ppocr");
            let dll_path = resolve_ort_dll(&app_root);
            PaddleOcrV5::load(&ppocr_dir, &dll_path).map_err(|e| format!("OCR 모델 로드 실패: {e}"))
        });
        let engine = res.as_ref().map_err(|e| e.clone())?;
        if let Some(c) = crop {
            let w = rgb.width();
            let h = rgb.height();
            let x1 = c.x1.min(w.saturating_sub(1));
            let y1 = c.y1.min(h.saturating_sub(1));
            let x2 = c.x2.min(w);
            let y2 = c.y2.min(h);
            if x2 > x1 + 4 && y2 > y1 + 4 {
                rgb = image::imageops::crop_imm(&rgb, x1, y1, x2 - x1, y2 - y1).to_image();
            }
        }
        let t0 = Instant::now();
        let lang_refs: Vec<&str> = if langs.is_empty() {
            vec!["ko", "en"]
        } else {
            langs.iter().map(|s| s.as_str()).collect()
        };
        let (item, engine_info) =
            recognize_image(&rgb, &lang_refs, &dict, engine).map_err(|e| format!("OCR 실패: {e}"))?;
        let appraisal = appraise_item(&item, &dict.game);
        let key_rolls = item_key_rolls(&item, &dict.game);
        let warnings = data_warnings(&item);
        Ok(OcrResponse {
            item,
            engine_info,
            appraisal,
            key_rolls,
            warnings,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        })
    })
    .await
    .map_err(|e| format!("OCR 워커 오류: {e}"))?
}

#[tauri::command]
fn cmd_ocr_file(
    path: String,
    crop: Option<CropRect>,
    langs: Vec<String>,
    state: State<'_, AppState>,
) -> Result<OcrResponse, String> {
    let rgb = d2r_ocr::load_rgb_image(Path::new(&path)).map_err(|e| format!("이미지 열기 실패: {e}"))?;
    run_ocr_on_rgb(rgb, crop, &langs, &state)
}

#[tauri::command]
fn cmd_lookup_item(
    query_text: String,
    kind: Option<String>,
    state: State<'_, AppState>,
) -> Result<LookupResponse, String> {
    let text = query_text.trim();
    if text.is_empty() {
        return Ok(LookupResponse {
            candidates: Vec::new(),
            item: None,
            appraisal: None,
            key_rolls: Vec::new(),
        });
    }
    let (hits, _conf) = state.dict.find(text, true, kind.as_deref(), true);
    let candidates: Vec<LookupCandidate> = hits
        .iter()
        .take(20)
        .map(|e| LookupCandidate {
            kind: e.kind.clone(),
            kind_label: label_of(&e.kind).to_string(),
            ko: e.ko.clone(),
            en: e.en.clone(),
            tier: e.tier.clone(),
        })
        .collect();
    let (item, appraisal, key_rolls) = if let Some(first) = hits.first() {
        let mut it = Item {
            ko: first.ko.clone(),
            en: first.en.clone(),
            kind: first.kind.clone(),
            tier: first.tier.clone(),
            confidence: "직접 입력".to_string(),
            ..Item::default()
        };
        if it.kind == "rune" {
            it.quantity = Some(1);
        }
        let ap = appraise_item(&it, &state.dict.game);
        let kr = item_key_rolls(&it, &state.dict.game);
        (Some(it), Some(ap), kr)
    } else {
        (None, None, Vec::new())
    };
    Ok(LookupResponse { candidates, item, appraisal, key_rolls })
}

#[tauri::command]
fn cmd_appraise(item: Item, state: State<'_, AppState>) -> Result<AppraiseResponse, String> {
    let appraisal = appraise_item(&item, &state.dict.game);
    let key_rolls = item_key_rolls(&item, &state.dict.game);
    let warnings = data_warnings(&item);
    Ok(AppraiseResponse { appraisal, key_rolls, warnings })
}

#[derive(Serialize, Clone)]
struct ProgressEvent {
    job_id: u64,
    phase: String,
    site: String,
    message: String,
    pct: Option<u8>,
}

#[tauri::command]
fn cmd_links(mut query: Query) -> IndexMap<String, Vec<Link>> {
    normalize_query_filters(&mut query);
    let mut out = IndexMap::new();
    for s in ["chaoscube", "traderie"] {
        out.insert(s.to_string(), links_for_site(s, &query));
    }
    out
}

#[tauri::command]
fn cmd_cancel_search(state: State<'_, AppState>) {
    state.cancel_flag.store(true, Ordering::Relaxed);
}

#[tauri::command]
async fn cmd_search(
    app: AppHandle,
    mut query: Query,
    force: bool,
    allow_traderie: bool,
    job_id: Option<u64>,
    state: State<'_, AppState>,
) -> Result<SearchResponse, String> {
    if state
        .net_busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("이미 시세 또는 거래완료 조회가 진행 중입니다. 잠시 후 다시 시도하세요.".into());
    }
    let _busy_guard = BusyGuard(Arc::clone(&state.net_busy));
    let jid = job_id.unwrap_or(0);
    normalize_query_filters(&mut query);
    // Filter out unused inven if ever passed from legacy history
    query.sites.retain(|s| s != "inven");
    state.cancel_flag.store(false, Ordering::Relaxed);
    let cancel = Arc::clone(&state.cancel_flag);
    let dict = Arc::clone(&state.dict);
    let engine_arc = Arc::clone(&state.engine);
    tauri::async_runtime::spawn_blocking(move || {
        let mut step = 0u8;
        let (rows, statuses) = {
            let mut engine = engine_arc.lock().map_err(|_| "engine busy".to_string())?;
            engine.run(&query, &dict, force, allow_traderie, &cancel, |site, msg| {
                step = step.saturating_add(1);
                let pct = (step as u16 * 15).min(92) as u8;
                let _ = app.emit(
                    "d2r-progress",
                    ProgressEvent {
                        job_id: jid,
                        phase: "search".into(),
                        site: label_of(site).to_string(),
                        message: msg.to_string(),
                        pct: Some(pct),
                    },
                );
            })
        };
        let _ = app.emit(
            "d2r-progress",
            ProgressEvent {
                job_id: jid,
                phase: "search".into(),
                site: String::new(),
                message: "유사도 계산 및 시세 요약 중…".into(),
                pct: Some(96),
            },
        );
        let key_rolls = item_key_rolls(&query.item, &dict.game);
        let mut score_map: IndexMap<(String, String), MatchScore> = IndexMap::new();
        let mut scored: Vec<ScoredListing> = Vec::with_capacity(rows.len());
        for r in &rows {
            let sc = score_listing(r, &query.item, &key_rolls);
            score_map.insert((r.site.clone(), r.id.clone()), sc.clone());
            scored.push(ScoredListing { listing: r.clone(), score: sc });
        }
        let (summary_my, summary_price) =
            summarize_prices(&rows, &query.item, &key_rolls, &score_map, &dict.game);
        let mut links = IndexMap::new();
        for s in ["chaoscube", "traderie"] {
            links.insert(s.to_string(), links_for_site(s, &query));
        }
        let appraisal = appraise_item(&query.item, &dict.game);
        Ok(SearchResponse {
            rows: scored,
            summary_my,
            summary_price,
            statuses,
            links,
            appraisal,
        })
    })
    .await
    .map_err(|e| format!("검색 워커 오류: {e}"))?
}

#[tauri::command]
async fn cmd_completed_history(
    app: AppHandle,
    item: Item,
    season: String,
    mode: String,
    platform: String,
    days: i64,
    sources: Vec<String>,
    force: bool,
    job_id: Option<u64>,
    state: State<'_, AppState>,
) -> Result<CompletedResponse, String> {
    if state
        .net_busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("이미 시세 또는 거래완료 조회가 진행 중입니다. 잠시 후 다시 시도하세요.".into());
    }
    let _busy_guard = BusyGuard(Arc::clone(&state.net_busy));
    let jid = job_id.unwrap_or(0);
    state.cancel_flag.store(false, Ordering::Relaxed);
    let cancel = Arc::clone(&state.cancel_flag);
    let dict = Arc::clone(&state.dict);
    let engine_arc = Arc::clone(&state.engine);
    let store = state.store.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut step = 0u8;
        let (rows, status) = {
            let mut engine = engine_arc.lock().map_err(|_| "engine busy".to_string())?;
            engine.cube_completed_history(
                &item, &dict, &season, &mode, &platform, force, &cancel, |site, msg| {
                    step = step.saturating_add(1);
                    let pct = (step as u16 * 22).min(92) as u8;
                    let _ = app.emit(
                        "d2r-progress",
                        ProgressEvent {
                            job_id: jid,
                            phase: "history".into(),
                            site: label_of(site).to_string(),
                            message: msg.to_string(),
                            pct: Some(pct),
                        },
                    );
                },
            )
        };
        let src_refs: Vec<&str> = sources.iter().map(|s| s.as_str()).collect();
        let key = item.key();
        let history = store
            .history(&key, days, &src_refs, &season, &mode, None)
            .unwrap_or_default();
        let traderie_history = store
            .traderie_history(&key, days, &src_refs, &season, &mode, None)
            .unwrap_or_default();
        Ok(CompletedResponse { rows, status, history, traderie_history })
    })
    .await
    .map_err(|e| format!("거래완료 조회 워커 오류: {e}"))?
}

#[tauri::command]
fn cmd_price_history(
    item_key: String,
    days: i64,
    sources: Vec<String>,
    season: String,
    mode: String,
    state: State<'_, AppState>,
) -> Result<HistoryResponse, String> {
    let src_refs: Vec<&str> = sources.iter().map(|s| s.as_str()).collect();
    let history = state
        .store
        .history(&item_key, days, &src_refs, &season, &mode, None)
        .map_err(|e| e.to_string())?;
    let traderie_history = state
        .store
        .traderie_history(&item_key, days, &src_refs, &season, &mode, None)
        .map_err(|e| e.to_string())?;
    Ok(HistoryResponse { history, traderie_history })
}

#[tauri::command]
fn cmd_get_runs(state: State<'_, AppState>) -> Result<Vec<RunRecord>, String> {
    state.store.runs().map_err(|e| e.to_string())
}

#[tauri::command]
fn cmd_delete_runs(ids: Option<Vec<i64>>, state: State<'_, AppState>) -> Result<Vec<RunRecord>, String> {
    state.store.delete_runs(ids.as_deref()).map_err(|e| e.to_string())?;
    state.store.runs().map_err(|e| e.to_string())
}

#[tauri::command]
fn cmd_save_settings(settings: Settings, state: State<'_, AppState>) -> Result<Settings, String> {
    state.store.save_settings(&settings).map_err(|e| e.to_string())?;
    d2r_store::prune_logs(&state.store.home, settings.log_days, None);
    state.store.settings().map_err(|e| e.to_string())
}

#[tauri::command]
fn cmd_clear_cache(state: State<'_, AppState>) -> Result<(), String> {
    state.store.clear_cache().map_err(|e| e.to_string())
}

#[tauri::command]
fn cmd_backup_db(state: State<'_, AppState>) -> Result<String, String> {
    let stamp = d2r_store::utc_now().replace([':', '+'], "-");
    let dst = state.store.home.join(format!("backup-{stamp}.db"));
    state.store.backup(&dst).map_err(|e| e.to_string())?;
    Ok(dst.to_string_lossy().into_owned())
}

#[tauri::command]
fn cmd_export_csv(rows: Vec<Listing>, state: State<'_, AppState>) -> Result<String, String> {
    let stamp = d2r_store::utc_now().replace([':', '+'], "-");
    let dst = state.store.home.join(format!("d2r-results-{stamp}.csv"));
    Store::export_listings_csv(&dst, &rows).map_err(|e| e.to_string())?;
    Ok(dst.to_string_lossy().into_owned())
}

#[tauri::command]
fn cmd_set_always_on_top(window: tauri::WebviewWindow, on_top: bool) -> Result<bool, String> {
    window
        .set_always_on_top(on_top)
        .map_err(|e| format!("항상 위 설정 실패: {e}"))?;
    Ok(on_top)
}

#[tauri::command]
fn cmd_open_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        return Err("안전한 HTTPS 링크만 열 수 있습니다.".into());
    }
    if trimmed.contains(['"', '\r', '\n', '&', '|', ';', '`']) {
        // Use Explorer directly via rundll32 url.dll,FileProtocolHandler to avoid cmd metacharacter parsing
    }
    #[cfg(windows)]
    {
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .spawn()
            .map_err(|e| format!("브라우저 열기 실패: {e}"))?;
    }
    Ok(())
}

fn main() {
    let app_root = resolve_app_root();
    let bundle = DataBundle::load_from_dir(app_root.join("data"))
        .expect("data/items.csv 등 필수 데이터 파일이 필요합니다");
    let tooltips = bundle.tooltips.clone();
    let dict = Arc::new(Dictionary::from_bundle(&bundle));
    let store = Store::open(resolve_store_dir(&app_root)).expect("SQLite 데이터베이스 초기화 실패");
    let webview_data_dir = store.home.join("webview2-data");
    let _ = std::fs::create_dir_all(&webview_data_dir);
    let ocr_cell: Arc<OnceLock<Result<PaddleOcrV5, String>>> = Arc::new(OnceLock::new());

    // Warm up PP-OCRv5 ONNX engine on a background thread right after startup for instant first OCR!
    {
        let root_bg = app_root.clone();
        let cell_bg = Arc::clone(&ocr_cell);
        std::thread::spawn(move || {
            let _ = cell_bg.get_or_init(|| {
                let ppocr_dir = root_bg.join("models").join("ppocr");
                let dll_path = resolve_ort_dll(&root_bg);
                PaddleOcrV5::load(&ppocr_dir, &dll_path).map_err(|e| format!("OCR 모델 로드 실패: {e}"))
            });
        });
    }

    let state = AppState {
        app_root,
        dict,
        tooltips,
        ocr: ocr_cell,
        store: store.clone(),
        engine: Arc::new(Mutex::new(Engine::new(store))),
        cancel_flag: Arc::new(AtomicBool::new(false)),
        net_busy: Arc::new(AtomicBool::new(false)),
    };

    tauri::Builder::default()
        .manage(state)
        .setup(move |app| {
            // Ensure portable exe-adjacent WebView2 user data directory by creating the main window explicitly if needed
            if app.get_webview_window("main").is_none() {
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title("D2R 시세검색 (Rust Edition)")
                    .inner_size(1220.0, 820.0)
                    .min_inner_size(960.0, 640.0)
                    .center()
                    .disable_drag_drop_handler()
                    .data_directory(webview_data_dir.clone())
                    .build()?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            cmd_bootstrap,
            cmd_ocr_bytes,
            cmd_ocr_file,
            cmd_lookup_item,
            cmd_appraise,
            cmd_links,
            cmd_cancel_search,
            cmd_search,
            cmd_completed_history,
            cmd_price_history,
            cmd_get_runs,
            cmd_delete_runs,
            cmd_save_settings,
            cmd_clear_cache,
            cmd_backup_db,
            cmd_export_csv,
            cmd_set_always_on_top,
            cmd_open_url,
        ])
        .run(tauri::generate_context!())
        .expect("error while running D2R Trade Scan");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_tooltips_and_url_security_guard() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
        let html = std::fs::read_to_string(root.join("app").join("ui").join("index.html")).expect("index.html");
        let mut checked = 0usize;
        for part in html.split("data-tip=\"").skip(1) {
            if let Some((code, _)) = part.split_once('"') {
                assert!(
                    bundle.tooltips.contains_key(code),
                    "index.html references unknown tooltip id {code}"
                );
                checked += 1;
            }
        }
        assert!(checked >= 20, "expected at least 20 tooltip bindings in index.html, found {checked}");
        assert!(cmd_open_url("http://evil.test".into()).is_err());
        assert!(cmd_open_url("javascript:alert(1)".into()).is_err());
        assert!(cmd_open_url("file:///C:/Windows/win.ini".into()).is_err());

        // Filter key normalization test (Finding #6)
        let mut q = Query::new(Item::default());
        q.filters.push(("시전 속도".into(), Some(20.0), None));
        q.filters.push(("모든 저항".into(), Some(15.0), Some(20.0)));
        normalize_query_filters(&mut q);
        assert_eq!(q.filters[0].0, "fcr");
        assert_eq!(q.filters[1].0, "@res");
    }
}
