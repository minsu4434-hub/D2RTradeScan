//! ChaosCube public API + Nuxt SSR parser + Inven/Traderie/ChaosCube link builders (ports `sites.py`).

use crate::traderie;
use chrono::{DateTime, Local};
use d2r_core::game_data::GameData;
use d2r_core::model::{Item, Listing, Query, label_of};
use d2r_core::pricing::class_skill_key;
use d2r_core::text::{compact, fmt_g, normalized, number_str, option_display_label, option_key};
use fancy_regex::Regex as FancyRegex;
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::LazyLock;
use url::form_urlencoded;

pub const CC: &str = "https://www.chaoscube.co.kr";
pub const CC_API: &str = "https://api.chaoscube.co.kr";
pub const TR: &str = "https://traderie.com/diablo2resurrected";
pub const IV: &str = "https://www.inven.co.kr/board/diablo2/";

pub const EXCHANGE: &[((&str, &str), &str)] = &[
    (("ladder", "sc"), "MmsnlUjedk"),
    (("nonladder", "sc"), "NffCJuRXpO"),
    (("ladder", "hc"), "oEJmfTTZln"),
];

pub fn cc_ladder(code: &str) -> Option<&'static str> {
    match code {
        "ladder" => Some("LADDER"),
        "nonladder" => Some("NON_LADDER"),
        _ => None,
    }
}

pub fn cc_mode(code: &str) -> Option<&'static str> {
    match code {
        "sc" => Some("SOFTCORE"),
        "hc" => Some("HARDCORE"),
        _ => None,
    }
}

pub fn cc_platform(code: &str) -> &'static str {
    match code {
        "ps" => "PLAYSTATION",
        "xbox" => "XBOX",
        "switch" => "SWITCH",
        _ => "PC",
    }
}

pub fn cc_rarity(code: &str) -> &'static str {
    match code {
        "UNIQUE" => "unique",
        "SET" => "set",
        "RUNE_WORD" => "runeword",
        "RUNE" => "rune",
        "NORMAL" => "base",
        "MAGIC" => "magic",
        "RARE" => "rare",
        "CRAFTED" => "other",
        _ => "",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub label: String,
    pub url: String,
    pub copy: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: i64,
    pub ko: String,
    pub en: String,
    pub rarity: String,
    pub aliases: Vec<String>,
}

fn encode_percent(key: &str, val: &str) -> String {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    ser.append_pair(key, val);
    ser.finish().replace('+', "%20")
}

pub fn traderie_links(q: &Query) -> Vec<Link> {
    let base_en = if q.item.base.contains('/') {
        q.item.base.split('/').next_back().unwrap_or("").trim()
    } else {
        ""
    };
    let term = if matches!(q.item.kind.as_str(), "rare" | "magic") && !base_en.is_empty() {
        base_en.to_string()
    } else if !q.item.en.is_empty() {
        q.item.en.clone()
    } else {
        q.item.ko.clone()
    };
    let mut params = vec![("search".to_string(), term.clone())];
    if q.season != "all" {
        params.push(("prop_Ladder".into(), if q.season == "ladder" { "true" } else { "false" }.into()));
    }
    if q.mode != "all" {
        params.push(("prop_Mode".into(), if q.mode == "sc" { "softcore" } else { "hardcore" }.into()));
    }
    if q.platform != "all" {
        if let Some(p) = match q.platform.as_str() {
            "pc" => Some("PC"),
            "ps" => Some("PlayStation"),
            "xbox" => Some("Xbox"),
            "switch" => Some("Switch"),
            _ => None,
        } {
            params.push(("prop_Platform".into(), p.into()));
        }
    }
    let tab = match q.side.as_str() {
        "buy" => "Looking For",
        "sell" => "Selling",
        _ => "Selling / Looking For",
    };
    let note = format!("품목을 열고 {tab} 확인. 검색 주소의 래더·모드·기기 전달은 미검증이므로 사이트에서 다시 선택하세요.");
    let mut out = Vec::new();
    if let Some((direct_url, direct_lbl, flabels)) = traderie::product_browser_url(q) {
        let f_note = if !flabels.is_empty() {
            format!("{} 필터 자동 적용.", flabels.join(" · "))
        } else {
            "베이스/등급 필터 자동 적용.".to_string()
        };
        out.push(Link {
            label: format!("필터 직행 ({direct_lbl})"),
            url: direct_url,
            copy: term.clone(),
            note: format!("{f_note} 사이트에서 {tab} 탭을 확인하세요."),
        });
    }
    let qs = traderie::encode_query_params(&params).replace('+', "%20");
    out.push(Link {
        label: "품목 검색".into(),
        url: format!("{TR}/products?{qs}"),
        copy: term.clone(),
        note,
    });
    out.push(Link {
        label: "Price Check".into(),
        url: format!("{TR}/price-check"),
        copy: term,
        note: "사이트에서 품목과 조건을 직접 선택하세요.".into(),
    });
    out
}

pub fn inven_links(q: &Query) -> Vec<Link> {
    let base_ko = q.item.base.split('/').next().unwrap_or("").trim();
    let term = if q.item.kind == "rare" && !base_ko.is_empty() {
        format!("레어 {base_ko}")
    } else if q.item.kind == "magic" && !base_ko.is_empty() {
        format!("매직 {base_ko}")
    } else if !q.item.ko.is_empty() {
        q.item.ko.clone()
    } else {
        q.item.en.clone()
    };
    let mut boards = Vec::new();
    if q.mode != "hc" {
        if q.season != "nonladder" {
            boards.push(("래더 거래 게시판", "6308"));
        }
        if q.season != "ladder" {
            boards.push(("스탠다드 거래 게시판", "5887"));
        }
    }
    if q.mode != "sc" {
        boards.push(("하드코어 거래 게시판", "5816"));
    }
    let side = match q.side.as_str() {
        "buy" => "구매글",
        "sell" => "판매글",
        _ => "구매·판매글",
    };
    boards
        .into_iter()
        .map(|(label, id)| Link {
            label: label.into(),
            url: format!("{IV}{id}"),
            copy: term.clone(),
            note: format!("검색어를 붙여넣고 {side}·래더/모드를 게시판에서 직접 확인하세요."),
        })
        .collect()
}

pub fn chaoscube_board_term(q: &Query) -> String {
    let base_ko = q.item.base.split('/').next().unwrap_or("").trim();
    if q.item.kind == "rare" && !base_ko.is_empty() {
        format!("레어 {base_ko}")
    } else if !q.item.ko.is_empty() {
        q.item.ko.clone()
    } else {
        q.item.en.clone()
    }
}

pub fn chaoscube_board_route(q: &Query) -> Option<String> {
    if !matches!(q.platform.as_str(), "all" | "pc") {
        return None;
    }
    let term = chaoscube_board_term(q);
    Some(format!("{CC}/board/search?{}", encode_percent("t", &term)))
}

pub fn chaoscube_routes(q: &Query) -> Vec<(&'static str, &'static str, &'static str, String)> {
    if q.side == "buy" || !matches!(q.platform.as_str(), "all" | "pc") {
        return Vec::new();
    }
    EXCHANGE
        .iter()
        .filter(|((s, m), _)| (q.season == "all" || q.season == *s) && (q.mode == "all" || q.mode == *m))
        .map(|&((s, m), key)| (s, m, key, format!("{CC}/exchange/list/{key}")))
        .collect()
}

pub fn chaoscube_links(q: &Query) -> Vec<Link> {
    let base_ko = q.item.base.split('/').next().unwrap_or("").trim();
    let term = if q.item.kind == "rare" && !base_ko.is_empty() {
        format!("레어 {base_ko}")
    } else if q.item.kind == "magic" && !base_ko.is_empty() {
        format!("매직 {base_ko}")
    } else if !q.item.ko.is_empty() {
        q.item.ko.clone()
    } else {
        q.item.en.clone()
    };
    let mut suffix: Vec<String> = Vec::new();
    if q.keyword_options {
        if q.item.kind == "runeword" && !base_ko.is_empty() {
            suffix.push(base_ko.to_string());
        }
        if q.item.sockets > 0 {
            suffix.push(format!("{}홈", q.item.sockets));
        }
        if q.item.ethereal {
            suffix.push("무형".into());
        }
        if !q.ignore_options {
            for (key, lo, hi) in &q.filters {
                let lbl = option_display_label(key).unwrap_or(key.as_str());
                if let (Some(l), Some(h)) = (*lo, *hi) {
                    if (l - h).abs() < 1e-9 {
                        suffix.push(format!("{lbl} {}", fmt_g(l)));
                        continue;
                    }
                }
                suffix.push(lbl.to_string());
            }
        }
    }
    if q.side == "buy" {
        suffix.push("삽니다".into());
    }
    let mut parts = vec![term.clone()];
    parts.extend(suffix);
    let keyword = parts.join(" ").trim().to_string();

    let mut links = Vec::new();
    if q.side != "buy" {
        for (s, m, _, url) in chaoscube_routes(q) {
            links.push(Link {
                label: format!("{} · {} 거래소", label_of(s), label_of(m)),
                url,
                copy: term.clone(),
                note: "사이트에서 품목과 조건을 선택하세요. 모드별 메뉴는 현재 공유 링크입니다.".into(),
            });
        }
        links.push(Link {
            label: "전체 거래소 · 조건 직접 선택".into(),
            url: format!("{CC}/exchange/list/all"),
            copy: term.clone(),
            note: "플랫폼·판본·소프트/하드코어 및 완료 여부는 사이트에서 직접 선택하세요.".into(),
        });
    }
    links.push(Link {
        label: "게시글 통합 검색".into(),
        url: format!("{CC}/board/search?{}", encode_percent("t", &keyword)),
        copy: term,
        note: "다른 게시판도 섞입니다. 게임·모드와 거래방향을 직접 확인하세요.".into(),
    });
    links
}

// ── Nuxt SSR decoder + Exchange/Board HTML parsers ──────────────────────────

static NUXT_STATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)window\.__NUXT__\s*=\s*(.*?)</script\s*>").unwrap());
static NUXT_FN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\(function\(([^()]*)\)\{").unwrap());
static TOKEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\{\}|"(?:[^"\\]|\\.)*"|void\s+0\b|[A-Za-z_$][\w$]*|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|[{}\[\]:,]|[^\s]"#)
        .unwrap()
});
static VOID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^void\s+0$").unwrap());
static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static RANGE_PAREN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\([^)]*~\s*[^)]*\)").unwrap());
static BOARD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^d2-rsrct-(ladd|std)Trd-(dlc)?(SC|HC)(item|cp)Trd(?:-\d+)?$").unwrap());
static BUY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)구매합니다|구매\s*희망|구매\s*원|구합니다|구해요|구함|삽니다|사요|\bwtb\b|\biso\b").unwrap()
});
static SELL_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?i)판매합니다|판매해요|판매\s*중|팝니다|팔아요|팜(?=\W|$)|\bwts\b").unwrap()
});
static CP_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?i)(?<![\d.,])(\d{1,3}(?:,\d{3})+|\d+)\s*CP\b").unwrap());
static DONE_TITLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"거래\s*완료|판매\s*완료|구매\s*완료|\[완료\]").unwrap());
static MULTI_PRICE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[/\n]|\d\s*~\s*\d").unwrap());
static CHALLENGE_HTML_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<title>\s*Just a moment|연령 확인이 필요한 페이지입니다|성인인증 절차가 필요합니다|^\s*<script>\s*login\(").unwrap()
});

fn decode_atom(tok: &str, env: &IndexMap<String, Value>) -> Result<Value, String> {
    if let Some(v) = env.get(tok) {
        return Ok(v.clone());
    }
    if VOID_RE.is_match(tok) {
        return Ok(Value::Null);
    }
    serde_json::from_str::<Value>(tok).map_err(|e| format!("bad atom {tok}: {e}"))
}

pub fn decode_nuxt(html: &str) -> Result<Value, String> {
    let caps = NUXT_STATE_RE.captures(html).ok_or("missing SSR")?;
    let s = caps[1].trim();
    if s.starts_with('{') {
        let v: Value = serde_json::from_str(s.trim_end_matches(';')).map_err(|e| e.to_string())?;
        return v
            .get("data")
            .and_then(|d| d.as_array())
            .and_then(|a| a.first())
            .cloned()
            .ok_or_else(|| "invalid data".into());
    }
    let fn_caps = NUXT_FN_RE.captures(s).ok_or("unknown Nuxt wrapper")?;
    let after_layout = s.split_once("return {layout:").ok_or("missing layout")?.1;
    let after_data = after_layout.split_once(",data:").ok_or("missing data")?.1.trim_start();
    // Extract the balanced `[...]` array literal for `data:` while respecting string literals & escapes
    // so item titles containing `,fetch:` never truncate the payload.
    let payload = {
        if !after_data.starts_with('[') {
            return Err("invalid data".into());
        }
        let bytes = after_data.as_bytes();
        let mut depth = 0i32;
        let mut in_str = false;
        let mut escaped = false;
        let mut end_idx = None;
        for (idx, &b) in bytes.iter().enumerate() {
            if in_str {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_str = false;
                }
                continue;
            }
            match b {
                b'"' => in_str = true,
                b'[' | b'{' => depth += 1,
                b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end_idx = Some(idx + 1);
                        break;
                    }
                    if depth < 0 {
                        return Err("invalid data".into());
                    }
                }
                _ => {}
            }
        }
        let end = end_idx.ok_or("missing data end")?;
        &after_data[..end]
    };
    let (_, args_raw) = s.rsplit_once("}}(").ok_or("missing bindings")?;
    let args_inner = args_raw.strip_suffix("));").ok_or("missing bindings")?;
    let names: Vec<&str> = fn_caps[1].split(',').collect();
    let arg_tokens: Vec<&str> = TOKEN_RE.find_iter(args_inner).map(|m| m.as_str()).collect();
    let mut env: IndexMap<String, Value> = IndexMap::new();
    let mut vals = Vec::new();
    for (idx, &tok) in arg_tokens.iter().enumerate() {
        if idx % 2 == 1 {
            if tok != "," {
                return Err("bad bindings".into());
            }
        } else {
            vals.push(tok);
        }
    }
    if vals.len() != names.len() {
        return Err("bad bindings".into());
    }
    let empty_env = IndexMap::new();
    for (n, v) in names.into_iter().zip(vals.into_iter()) {
        env.insert(n.to_string(), decode_atom(v, &empty_env)?);
    }

    let tokens: Vec<&str> = TOKEN_RE.find_iter(payload).map(|m| m.as_str()).collect();
    let mut pos = 0usize;

    fn decode_rec(tokens: &[&str], pos: &mut usize, env: &IndexMap<String, Value>, depth: usize) -> Result<Value, String> {
        if depth > 70 {
            return Err("literal too deep".into());
        }
        let tok = *tokens.get(*pos).ok_or("unexpected EOF")?;
        *pos += 1;
        if tok == "{}" {
            return Ok(Value::Object(serde_json::Map::new()));
        }
        if tok != "{" && tok != "[" {
            return decode_atom(tok, env);
        }
        let close = if tok == "{" { "}" } else { "]" };
        if tok == "{" {
            let mut obj = serde_json::Map::new();
            loop {
                let cur = *tokens.get(*pos).ok_or("unexpected EOF")?;
                *pos += 1;
                if cur == close {
                    break;
                }
                let key = if cur.starts_with('"') {
                    serde_json::from_str::<String>(cur).map_err(|e| e.to_string())?
                } else {
                    cur.to_string()
                };
                let colon = *tokens.get(*pos).ok_or("expected colon")?;
                *pos += 1;
                if colon != ":" {
                    return Err("expected colon".into());
                }
                let val = decode_rec(tokens, pos, env, depth + 1)?;
                obj.insert(key, val);
                let next = *tokens.get(*pos).ok_or("unexpected EOF")?;
                *pos += 1;
                if next == close {
                    break;
                }
                if next != "," {
                    return Err("expected comma".into());
                }
            }
            Ok(Value::Object(obj))
        } else {
            let mut arr = Vec::new();
            loop {
                let cur = *tokens.get(*pos).ok_or("unexpected EOF")?;
                if cur == close {
                    *pos += 1;
                    break;
                }
                let val = decode_rec(tokens, pos, env, depth + 1)?;
                arr.push(val);
                let next = *tokens.get(*pos).ok_or("unexpected EOF")?;
                *pos += 1;
                if next == close {
                    break;
                }
                if next != "," {
                    return Err("expected comma".into());
                }
            }
            Ok(Value::Array(arr))
        }
    }

    let result = decode_rec(&tokens, &mut pos, &env, 0)?;
    if pos != tokens.len() {
        return Err("invalid data".into());
    }
    let first = result
        .as_array()
        .and_then(|a| a.first())
        .filter(|v| v.is_object())
        .cloned()
        .ok_or("invalid data")?;
    Ok(first)
}

pub fn parse_exchange(body: &str, expected: (&str, &str), observed: &str) -> Result<(Vec<Listing>, usize), String> {
    let payload = decode_nuxt(body)?;
    let p = payload.get("itemSearchParams").and_then(|v| v.as_object()).ok_or("invalid result schema")?;
    let source = payload.get("items").and_then(|v| v.as_array()).ok_or("invalid result schema")?;
    if !payload.get("total").is_some_and(|v| v.is_i64() || v.is_u64()) {
        return Err("invalid result schema".into());
    }
    let s_actual = match p.get("d2REXLadderType").and_then(|v| v.as_str()) {
        Some("LADDER") => "ladder",
        Some("NON_LADDER") => "nonladder",
        _ => "",
    };
    let m_actual = match p.get("d2REXGameModeType").and_then(|v| v.as_str()) {
        Some("SOFTCORE") => "sc",
        Some("HARDCORE") => "hc",
        _ => "",
    };
    if (s_actual, m_actual) != expected
        || p.get("onSalesBasicStatus").and_then(|v| v.as_str()) != Some("IN_PROGRESS_SALE")
    {
        return Err("public preset changed".into());
    }
    let mut rows = Vec::new();
    for x in source {
        let obj = x.as_object().ok_or("invalid listing ID")?;
        let ident = match obj.get("id") {
            Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.clone(),
            Some(Value::Number(n)) if n.is_u64() || n.is_i64() => n.to_string(),
            _ => return Err("invalid listing ID".into()),
        };
        if obj.get("onSalesBasicStatus").and_then(|v| v.as_str()) != Some("IN_PROGRESS_SALE")
            || obj.get("exchangeType").and_then(|v| v.as_str()) != Some("normal")
            || obj.get("isSale").and_then(|v| v.as_str()) != Some("trade")
            || obj.get("soldout").and_then(|v| v.as_bool()) == Some(true)
        {
            continue;
        }
        let md = obj.get("mode").and_then(|v| v.as_object());
        let s = obj.get("sellInfo").and_then(|v| v.as_object());
        let price = s
            .and_then(|so| so.get("amount"))
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(number_str)))
            .filter(|&n| n.is_finite() && n > 0.0);
        let mut names = Vec::new();
        for k in ["name", "preset"] {
            if let Some(st) = obj.get(k).and_then(|v| v.as_str()) {
                names.push(st.to_string());
            }
        }
        if let Some(tags) = obj.get("tags").and_then(|v| v.as_array()) {
            for t in tags {
                if let Some(st) = t.as_str() {
                    names.push(st.to_string());
                }
            }
        }
        let mut opts: IndexMap<String, Value> = IndexMap::new();
        for attr in ["baseInfo", "magicInfo", "runeInfo", "etcInfo"] {
            if let Some(arr) = obj.get(attr).and_then(|v| v.as_array()) {
                for opt in arr {
                    let Some(oo) = opt.as_object() else { continue };
                    let lbl = HTML_TAG_RE.replace_all(oo.get("label").and_then(|v| v.as_str()).unwrap_or(""), "");
                    let key = option_key(&lbl);
                    if !key.is_empty() {
                        if let Some(v) = oo.get("value").and_then(|v| v.as_f64()).filter(|n| n.is_finite()) {
                            opts.insert(key, serde_json::json!(v));
                        }
                    }
                }
            }
        }
        if let Some(sock) = obj.get("socket").and_then(|v| v.as_i64()) {
            opts.insert("sockets".into(), Value::from(sock));
        }
        if let Some(eth) = obj.get("ethereal").and_then(|v| v.as_bool()) {
            opts.insert("ethereal".into(), Value::from(i64::from(eth)));
        }
        if obj.get("qualityType").and_then(|v| v.as_str()) == Some("superior") {
            opts.insert("superior".into(), Value::from(1));
        }
        let mut kind = match obj.get("rarity").and_then(|v| v.as_str()) {
            Some("unique") => "unique",
            Some("set") => "set",
            Some("runeword") => "runeword",
            Some("rune") => "rune",
            _ => "",
        }
        .to_string();
        if kind.is_empty()
            && matches!(
                obj.get("name").and_then(|v| v.as_str()),
                Some("작은 부적" | "큰 부적" | "거대 부적")
            )
        {
            kind = "charm".to_string();
        }
        let season = match md.and_then(|m| m.get("gameType")).and_then(|v| v.as_str()) {
            Some("LADDER") => "ladder",
            Some("NON_LADDER") => "nonladder",
            _ => "unknown",
        };
        let mode = match md.and_then(|m| m.get("mode")).and_then(|v| v.as_str()) {
            Some("SOFTCORE") => "sc",
            Some("HARDCORE") => "hc",
            _ => "unknown",
        };
        let platform = match md.and_then(|m| m.get("platform")).and_then(|v| v.as_str()) {
            Some("PC") => "pc",
            Some("PLAYSTATION") => "ps",
            Some("XBOX") => "xbox",
            Some("SWITCH") => "switch",
            _ => "unknown",
        };
        let title = obj
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| obj.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()))
            .unwrap_or("(제목 없음)")
            .to_string();
        let price_raw = if price.is_some() {
            s.and_then(|so| so.get("amount"))
                .map(|v| match v {
                    Value::String(st) => st.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        rows.push(Listing {
            id: ident.clone(),
            title,
            url: format!("{CC}/exchange/detail/{ident}"),
            site: "chaoscube".into(),
            side: "sell".into(),
            season: season.into(),
            mode: mode.into(),
            platform: platform.into(),
            price_raw,
            currency: if price.is_some() { "CP".into() } else { "unknown".into() },
            price,
            posted: s.and_then(|so| so.get("regDate")).and_then(|v| v.as_str()).unwrap_or("").into(),
            observed: observed.into(),
            completed: false,
            names,
            options: opts,
            kind,
            season_src: if season != "unknown" { "field".into() } else { String::new() },
            mode_src: if mode != "unknown" { "field".into() } else { String::new() },
            edition: md.and_then(|m| m.get("game")).and_then(|v| v.as_str()).unwrap_or("").into(),
            quantity: obj.get("quantity").and_then(|v| v.as_i64()).map(|n| n as i32),
            ..Listing::default()
        });
    }
    Ok((rows, source.len()))
}

pub fn parse_board(body: &str, term: &str, observed: &str) -> Result<(Vec<Listing>, usize), String> {
    let data = decode_nuxt(body)?;
    let entered = data.get("enteredSearchText").and_then(|v| v.as_str()).unwrap_or("");
    let items = data.get("items").and_then(|v| v.as_array()).ok_or("public keyword state did not match")?;
    if normalized(entered) != normalized(term) || !data.get("total").is_some_and(|v| v.is_i64() || v.is_u64()) {
        return Err("public keyword state did not match".into());
    }
    let mut rows = Vec::new();
    for x in items {
        let Some(obj) = x.as_object() else { continue };
        let board = obj
            .get("board")
            .and_then(|b| b.get("code"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let Some(route) = BOARD_RE.captures(board) else {
            continue;
        };
        let ident = match obj.get("id") {
            Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.clone(),
            Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.to_string(),
            _ => continue,
        };
        if obj.get("status").and_then(|v| v.as_str()) != Some("UNDELETED") {
            continue;
        }
        let title = obj.get("title").and_then(|v| v.as_str()).unwrap_or("");
        if DONE_TITLE_RE.is_match(title) {
            continue;
        }
        let label = obj.get("label").and_then(|v| v.as_str()).unwrap_or("");
        let buy = BUY_RE.is_match(title) || label == "구매";
        let sell = SELL_RE.is_match(title).unwrap_or(false) || label == "판매";
        if buy == sell {
            continue;
        }
        let is_cp_board = route[4].eq_ignore_ascii_case("cp");
        let cp_hits: Vec<String> = if is_cp_board {
            CP_RE
                .captures_iter(title)
                .filter_map(|c| c.ok())
                .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
                .collect()
        } else {
            Vec::new()
        };
        let price = if cp_hits.len() == 1 && !MULTI_PRICE_RE.is_match(title) {
            number_str(&cp_hits[0].replace(',', "")).filter(|&p| p > 0.0)
        } else {
            None
        };
        rows.push(Listing {
            id: format!("post-{ident}"),
            title: title.to_string(),
            url: format!("{CC}/board/{board}/{ident}"),
            site: "chaoscube".into(),
            side: if buy { "buy" } else { "sell" }.into(),
            season: if route[1].eq_ignore_ascii_case("ladd") { "ladder" } else { "nonladder" }.into(),
            mode: route[3].to_lowercase(),
            platform: "unknown".into(),
            price_raw: if price.is_some() { cp_hits[0].clone() } else { String::new() },
            currency: if price.is_some() { "CP".into() } else { "unknown".into() },
            price,
            posted: obj.get("createDate").and_then(|v| v.as_str()).unwrap_or("").into(),
            observed: observed.into(),
            season_src: "board".into(),
            mode_src: "board".into(),
            edition: if route.get(2).is_some() { "DLC (게시판 코드)".into() } else { String::new() },
            ..Listing::default()
        });
    }
    Ok((rows, items.len()))
}

// ── ChaosCube API category resolution & item parser ─────────────────────────

pub fn item_category_hints(item: &Item, game: &GameData) -> (String, Vec<&'static str>, Vec<&'static str>) {
    let base_ko = item.base.split('/').next().unwrap_or("").trim();
    let mut parts = vec![item.ko.as_str(), item.en.as_str(), item.base.as_str(), item.raw.as_str()];
    for [lbl, _, _] in &item.options {
        parts.push(lbl.as_str());
    }
    let c_blob = compact(&parts.join(" "));

    let bcode = if !base_ko.is_empty() {
        game.base_code(base_ko, false)
    } else if !item.ko.is_empty() {
        game.base_code(&item.ko, false)
    } else {
        None
    };
    let tags: BTreeSet<&str> = bcode
        .as_deref()
        .and_then(|bc| game.all_bases.get(bc))
        .map(|b| b.5.iter().map(|s| s.as_str()).collect())
        .unwrap_or_default();

    let cat = if tags.contains("circ")
        || ["써클릿", "코로니트", "티아라", "다이어뎀", "circlet", "coronet", "tiara", "diadem"]
            .iter()
            .any(|w| c_blob.contains(w))
    {
        "써클릿"
    } else if tags.contains("amul") || c_blob.contains("목걸이") || c_blob.contains("amulet") {
        "목걸이"
    } else if tags.contains("ring") || c_blob.contains("반지") || c_blob.contains("ring") {
        "반지"
    } else if tags.contains("scha") || c_blob.contains("작은부적") {
        "작은 부적"
    } else if tags.contains("mcha") || c_blob.contains("큰부적") {
        "큰 부적"
    } else if tags.contains("lcha") || c_blob.contains("거대부적") {
        "거대 부적"
    } else if item.kind == "jewel" || c_blob.contains("주얼") || c_blob.contains("jewel") {
        "주얼"
    } else if tags.contains("glov")
        || ["글러브", "장갑", "건틀릿", "미트"].iter().any(|w| c_blob.contains(w))
    {
        "글러브"
    } else if tags.contains("boot") || ["부츠", "그리브"].iter().any(|w| c_blob.contains(w)) {
        "부츠"
    } else if tags.contains("belt")
        || ["벨트", "허리띠", "새시", "코일"].iter().any(|w| c_blob.contains(w))
    {
        "벨트"
    } else if tags.contains("phlm") {
        "바바리안 투구"
    } else if tags.contains("pelt") {
        "드루이드 펠트"
    } else if tags.contains("h2h") {
        "어쌔신 카타르"
    } else if tags.contains("shie") || tags.contains("shld") {
        "방패"
    } else if tags.contains("tors") {
        "갑옷"
    } else if tags.contains("helm") {
        "투구"
    } else if tags.contains("jave") {
        "재벌린"
    } else if tags.contains("bow") {
        "보우"
    } else {
        ""
    }
    .to_string();

    let class_rules: &[(&[&str], &[&str])] = &[
        (&["악마술사", "기괴기술", "혼돈기술", "악마기술", "warlock", "eldritch"], &["악마술사", "워록"]),
        (&["원소술사", "소서리스", "번개기술", "화염기술", "냉기기술", "sorceress"], &["소서리스", "원소술사"]),
        (&["성기사", "팔라딘", "공격오라", "방어오라", "paladin"], &["팔라딘", "성기사"]),
        (&["강령술사", "네크로맨서", "독과뼈", "저주", "necromancer"], &["네크로맨서", "강령술사"]),
        (&["드루이드", "변신기술", "회오리바람", "druid"], &["드루이드"]),
        (&["야만용사", "바바리안", "함성", "전투숙련", "barbarian"], &["바바리안", "야만용사"]),
        (&["암살자", "어쌔신", "덫기술", "무술", "그림자단련", "assassin"], &["어쌔신", "암살자"]),
        (&["아마존", "창과투창", "활과쇠뇌", "지속효과", "amazon"], &["아마존"]),
    ];
    let mut cls_tokens = Vec::new();
    for &(needles, targets) in class_rules {
        if needles.iter().any(|n| c_blob.contains(n)) {
            cls_tokens.extend_from_slice(targets);
        }
    }

    let opt_keys: BTreeSet<String> = item.options.iter().map(|[l, _, _]| option_key(l)).collect();
    let mut stat_hints = Vec::new();
    if opt_keys.contains("fcr") || c_blob.contains("시전속도") { stat_hints.push("패캐"); }
    if opt_keys.contains("frw") || c_blob.contains("달리기") { stat_hints.push("달려"); }
    if opt_keys.contains("@res") || c_blob.contains("모든저항") { stat_hints.push("모든 저항"); }
    if opt_keys.contains("ias") || c_blob.contains("공격속도") { stat_hints.push("공속"); }
    if opt_keys.contains("mf") { stat_hints.push("매찬"); }
    if opt_keys.contains("gf") { stat_hints.push("삥"); }
    if opt_keys.contains("ed") { stat_hints.push("증뎀"); }
    if c_blob.contains("생명력흡수") { stat_hints.push("라흡"); }
    if c_blob.contains("마나흡수") { stat_hints.push("마흡"); }
    if stat_hints.contains(&"라흡") && stat_hints.contains(&"마흡") { stat_hints.push("듀얼"); }
    if item.sockets >= 3 { stat_hints.push("3솟"); } else if item.sockets == 2 { stat_hints.push("2솟"); }
    if item.ethereal { stat_hints.push("에테"); }
    if c_blob.contains("기괴기술") { stat_hints.push("기괴"); }
    if c_blob.contains("혼돈기술") { stat_hints.push("혼돈"); }
    if c_blob.contains("악마기술") { stat_hints.push("악마"); }

    (cat, cls_tokens, stat_hints)
}

pub fn resolve_cube_fil_entry(catalog: &[CatalogEntry], item: &Item, game: &GameData) -> (Option<i64>, String) {
    if catalog.is_empty() || (item.ko.is_empty() && item.en.is_empty() && item.base.is_empty()) {
        return (None, String::new());
    }
    let want_ko = compact(&item.ko);
    let want_en = compact(&item.en);
    let want_kind = item.kind.as_str();
    let mut exact_kind = Vec::new();
    let mut exact_any = Vec::new();
    let mut alias_hits = Vec::new();

    for entry in catalog {
        let eko = compact(&entry.ko);
        let een = compact(&entry.en);
        let rarity = cc_rarity(&entry.rarity.to_uppercase());
        let aliases: BTreeSet<String> = entry
            .aliases
            .iter()
            .map(|a| compact(a))
            .filter(|a| !a.is_empty())
            .collect();
        let label = if !entry.ko.is_empty() { entry.ko.clone() } else { entry.en.clone() };
        let matched_exact = (!want_ko.is_empty() && eko == want_ko) || (!want_en.is_empty() && een == want_en);
        if matched_exact {
            if rarity == want_kind
                || (matches!(want_kind, "charm" | "jewel") && matches!(rarity, "base" | "unique" | ""))
            {
                exact_kind.push((entry.id, label));
            } else {
                exact_any.push((entry.id, label));
            }
        } else if (!want_ko.is_empty() && aliases.contains(&want_ko))
            || (!want_en.is_empty() && aliases.contains(&want_en))
        {
            if want_kind.is_empty() || want_kind == "other" || rarity == want_kind {
                alias_hits.push((entry.id, label));
            }
        }
    }

    if !matches!(want_kind, "rare" | "magic" | "charm" | "jewel") {
        for bucket in [&exact_kind, &exact_any, &alias_hits] {
            if let Some((id, lbl)) = bucket.first() {
                return (Some(*id), lbl.clone());
            }
        }
        if matches!(want_kind, "unique" | "set" | "runeword" | "rune") {
            return (None, String::new());
        }
    }

    let (cat, cls_tokens, stat_hints) = item_category_hints(item, game);
    if !cat.is_empty() {
        let want_rarities: &[&str] = match want_kind {
            "rare" => &["RARE"],
            "magic" | "charm" => &["MAGIC"],
            "jewel" => {
                if item.options.len() >= 4 {
                    &["RARE", "MAGIC"]
                } else {
                    &["MAGIC", "RARE"]
                }
            }
            "other" => &["CRAFTED", "RARE"],
            "base" => &["NORMAL"],
            _ => &["RARE", "MAGIC", "NORMAL"],
        };
        let mut cat_keys = vec![compact(&cat)];
        if cat == "반지" {
            cat_keys.push("링".to_string());
        }
        let mut best: Option<(i32, i64, String)> = None;
        for entry in catalog {
            let r_raw = entry.rarity.to_uppercase();
            let Some(r_idx) = want_rarities.iter().position(|&r| r == r_raw) else {
                continue;
            };
            let ck = compact(&entry.ko);
            if !cat_keys.iter().any(|k| ck.contains(k.as_str())) {
                continue;
            }
            if matches!(cat.as_str(), "작은 부적" | "큰 부적" | "거대 부적") && !ck.contains(&compact(&cat)) {
                continue;
            }
            let mut score = 10 - (r_idx as i32) * 3;
            let alias_blob = compact(&entry.aliases.join(" "));
            let full_blob = format!("{ck}{alias_blob}");
            if !cls_tokens.is_empty() {
                if cls_tokens.iter().any(|t| ck.contains(&compact(t))) {
                    score += 30;
                } else if cls_tokens.iter().any(|t| alias_blob.contains(&compact(t))) {
                    score += 20;
                } else if entry.ko.contains("스킬") {
                    score -= 25;
                }
            } else if entry.ko.contains("스킬") {
                score -= 10;
            }
            for sh in &stat_hints {
                let csh = compact(sh);
                if ck.contains(&csh) {
                    score += 6;
                } else if full_blob.contains(&csh) {
                    score += 2;
                }
            }
            if entry.ko.contains("기타") || entry.ko.contains("일반") {
                score -= 1;
            }
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, entry.id, entry.ko.clone()));
            }
        }
        if let Some((sc, id, lbl)) = best {
            if sc > 0 {
                return (Some(id), lbl);
            }
        }
    }

    for bucket in [&exact_kind, &exact_any, &alias_hits] {
        if let Some((id, lbl)) = bucket.first() {
            return (Some(*id), lbl.clone());
        }
    }
    (None, String::new())
}

fn format_local_stamp(iso_text: &str) -> (String, String) {
    let raw = iso_text.trim();
    if raw.is_empty() {
        return (String::new(), String::new());
    }
    let norm = if let Some(strip) = raw.strip_suffix('Z') {
        format!("{strip}+00:00")
    } else {
        raw.to_string()
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(&norm) {
        let local = dt.with_timezone(&Local);
        return (
            local.format("%Y-%m-%d %H:%M").to_string(),
            local.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        );
    }
    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S") {
        return (
            ndt.format("%Y-%m-%d %H:%M").to_string(),
            ndt.format("%Y-%m-%dT%H:%M:%S").to_string(),
        );
    }
    let prefix: String = raw.chars().take(16).collect();
    (prefix.replace('T', " "), String::new())
}

fn format_thousands_int(v: f64) -> String {
    let n = v.round() as i64;
    let neg = n < 0;
    let s = n.abs().to_string();
    let bytes = s.as_bytes();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

pub fn parse_cube_api_items(payload: &Value, observed: &str, completed: bool) -> Result<(Vec<Listing>, usize), String> {
    let rval = payload.get("rval").and_then(|v| v.as_object()).ok_or("invalid chaoscube api schema")?;
    if rval.get("data").is_none_or(|v| v.is_null())
        && rval.get("totalCount").and_then(|v| v.as_i64()).unwrap_or(0) == 0
    {
        return Ok((Vec::new(), 0));
    }
    let source = rval.get("data").and_then(|v| v.as_array()).ok_or("invalid chaoscube api schema")?;
    let mut rows = Vec::new();
    for x in source {
        let Some(obj) = x.as_object() else { continue };
        let ident = match obj.get("id") {
            Some(Value::String(s)) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => s.clone(),
            Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.to_string(),
            _ => continue,
        };
        let status = obj.get("onSalesBasicStatus").and_then(|v| v.as_str()).unwrap_or("");
        if completed {
            if status != "TRADE_COMPLETED" {
                continue;
            }
        } else if status != "IN_PROGRESS_SALE" {
            continue;
        }
        if let Some(mt) = obj.get("onSaleMarketType").and_then(|v| v.as_str()) {
            if mt != "SELLOFF" && mt != "NORMAL" {
                continue;
            }
        }
        let price = obj
            .get("amount")
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(number_str)))
            .filter(|&n| n.is_finite() && n > 0.0);

        let str_field = |k: &str| obj.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let name_ko = str_field("onSalesItemBasicNameKo");
        let name_en = str_field("onSalesItemBasicNameEn");
        let base_ko = str_field("onSalesItemBasicNameBaseKo");
        let base_en = str_field("onSalesItemBasicNameBaseEn");
        let fil_ko = str_field("fastItemListNameKo");
        let mut names: Vec<String> = [&name_ko, &name_en, &base_ko, &base_en, &fil_ko]
            .into_iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect();
        for a in str_field("itemAliasKo").split(',') {
            let t = a.trim();
            if !t.is_empty() {
                names.push(t.to_string());
            }
        }

        let opt_list: Vec<Value> = match obj.get("onSalesItemOptions") {
            Some(Value::String(s)) if s.starts_with('[') => serde_json::from_str(s).unwrap_or_default(),
            Some(Value::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut opts: IndexMap<String, Value> = IndexMap::new();
        let mut highlights: Vec<String> = Vec::new();
        for o in &opt_list {
            let Some(oo) = o.as_object() else { continue };
            let Some(vals) = oo.get("on_sales_item_option_values").and_then(|v| v.as_array()) else {
                continue;
            };
            let num_vals: Vec<&serde_json::Map<String, Value>> = vals
                .iter()
                .filter_map(|v| v.as_object())
                .filter(|v| v.get("item_option_value_number_value").is_some_and(|n| !n.is_null()))
                .collect();
            if num_vals.len() != 1 {
                continue;
            }
            let Some(val) = num_vals[0]
                .get("item_option_value_number_value")
                .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(number_str)))
                .filter(|n| n.is_finite())
            else {
                continue;
            };
            let fko = oo.get("on_sales_item_option_filter_name_ko").and_then(|v| v.as_str()).unwrap_or("");
            let mko = oo.get("on_sales_item_option_modifier_name_ko").and_then(|v| v.as_str()).unwrap_or("");
            let rtxt_raw = num_vals[0].get("item_option_value_range_value").and_then(|v| v.as_str()).unwrap_or("");
            let rtxt = HTML_TAG_RE.replace_all(rtxt_raw, "").trim().to_string();

            let key: String = if fko.contains("적의 독 저항") || mko.contains("적의 독 저항") {
                "passive_pois_pierce".into()
            } else if fko.contains("적의 번개 저항") || mko.contains("적의 번개 저항") {
                "passive_ltng_pierce".into()
            } else if fko.contains("적의 냉기 저항") || mko.contains("적의 냉기 저항") {
                "passive_cold_pierce".into()
            } else if fko.contains("적의 화염 저항") || mko.contains("적의 화염 저항") {
                "passive_fire_pierce".into()
            } else if fko.contains("적 마법 저항") || mko.contains("적 마법 저항") {
                "passive_mag_pierce".into()
            } else if fko.contains("적 물리 피해 저항") || mko.contains("적 물리 피해 저항") {
                "passive_dmg_pierce".into()
            } else if fko.contains("마법 기술 피해") || mko.contains("마법 기술 피해") {
                "passive_mag_mastery".into()
            } else if fko.contains("모든 능력치") || mko.contains("모든 능력치") {
                "all_stats".into()
            } else if fko.contains("독 기술 피해") || mko.contains("독 기술 피해") {
                "passive_pois_mastery".into()
            } else if fko.contains("번개 기술 피해") || mko.contains("번개 기술 피해") {
                "passive_ltng_mastery".into()
            } else if fko.contains("냉기 기술 피해") || mko.contains("냉기 기술 피해") {
                "passive_cold_mastery".into()
            } else if fko.contains("화염 기술 피해") || mko.contains("화염 기술 피해") {
                "passive_fire_mastery".into()
            } else if fko.trim() == "피해 +" || mko.trim() == "피해 +$0" {
                "dmg".into()
            } else if fko.contains("최대 피해") || mko.contains("최대 피해") {
                "max_dmg".into()
            } else if fko.contains("최소 피해") || mko.contains("최소 피해") {
                "min_dmg".into()
            } else if fko.contains("전투 지시") || mko.contains("전투 지시") || rtxt.contains("전투 지시") {
                "oskill:Battle Orders".into()
            } else if fko.contains("강타") || mko.contains("강타") {
                "cb".into()
            } else if mko.trim() == "방어력 +$0" {
                "bonus_def".into()
            } else if mko.trim() == "방어력 +$0% 증가" || fko.contains("방어력 증가") {
                "edef".into()
            } else if mko.trim() == "피해 +$0% 증가" || fko.contains("피해 증가") {
                "ed".into()
            } else if fko.contains("적 처치 시 생명력") || mko.contains("적 처치 시 생명력") {
                "heal_kill".into()
            } else if fko.contains("적 처치 시 마나") || mko.contains("적 처치 시 마나") {
                "mana_kill".into()
            } else if fko.contains("경험치 획득량") || mko.contains("경험치 획득량") {
                "item_addexperience".into()
            } else if fko.contains("상점 물품 가격") || mko.contains("상점 물품 가격") {
                "item_reducedprices".into()
            } else if (mko.contains("기술") || fko.contains("기술") || mko.contains("전용") || rtxt.contains("전용"))
                && !mko.contains("모든 기술")
                && !fko.contains("모든 기술")
                && !mko.contains("피해")
            {
                let src = if !rtxt.is_empty() { rtxt.as_str() } else if !mko.is_empty() { mko } else { fko };
                class_skill_key(src, &fil_ko)
            } else if mko.contains("생명력 흡수") || fko.contains("생명력 흡수") {
                "lifedrainmindam".into()
            } else if mko.contains("마나 흡수") || fko.contains("마나 흡수") {
                "manadrainmindam".into()
            } else {
                let src = if !rtxt.is_empty() { rtxt.as_str() } else if !mko.is_empty() { mko } else { fko };
                option_key(src)
            };

            if !key.is_empty() {
                if key.starts_with("class_skills") || key.starts_with("skill_") {
                    let prev = opts.get(&key).and_then(|v| v.as_f64()).unwrap_or(0.0);
                    opts.insert(key, serde_json::json!(prev.max(val)));
                } else {
                    opts.insert(key, serde_json::json!(val));
                }
            }

            let is_var = match oo.get("on_sales_item_option_is_fixed_value") {
                Some(Value::Bool(b)) => !b,
                Some(Value::String(s)) => s.eq_ignore_ascii_case("false"),
                _ => false,
            };
            if is_var && !rtxt.is_empty() && highlights.len() < 4 {
                let cleaned = RANGE_PAREN_RE.replace_all(&rtxt, "");
                let clean_h = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
                if !clean_h.is_empty() && !highlights.contains(&clean_h) {
                    highlights.push(clean_h);
                }
            }
        }

        if let Some(sock) = obj.get("onSalesItemBasicSocketCount").and_then(|v| v.as_i64()) {
            if sock > 0 {
                opts.insert("sockets".into(), Value::from(sock));
            }
        }
        if let Some(eth) = obj.get("onSalesItemBasicIsEthereal").and_then(|v| v.as_bool()) {
            opts.insert("ethereal".into(), Value::from(i64::from(eth)));
        }
        if str_field("onSalesItemBasicItemQualityType").eq_ignore_ascii_case("SUPERIOR") {
            opts.insert("superior".into(), Value::from(1));
        }

        let rarity_raw = str_field("onSalesItemBasicItemRarityType").to_uppercase();
        let mut kind = cc_rarity(&rarity_raw).to_string();
        if matches!(kind.as_str(), "base" | "magic")
            && (matches!(name_ko.as_str(), "작은 부적" | "큰 부적" | "거대 부적")
                || matches!(base_ko.as_str(), "작은 부적" | "큰 부적" | "거대 부적"))
        {
            kind = "charm".into();
        }
        if matches!(kind.as_str(), "base" | "magic" | "rare") && (name_ko == "주얼" || base_ko == "주얼") {
            kind = "jewel".into();
        }
        let season = match obj.get("d2REXLadderType").and_then(|v| v.as_str()) {
            Some("LADDER") => "ladder",
            Some("NON_LADDER") => "nonladder",
            _ => "unknown",
        };
        let mode = match obj.get("d2REXGameModeType").and_then(|v| v.as_str()) {
            Some("SOFTCORE") => "sc",
            Some("HARDCORE") => "hc",
            _ => "unknown",
        };
        let platform = match obj.get("d2REXPlatformType").and_then(|v| v.as_str()) {
            Some("PC") => "pc",
            Some("PLAYSTATION") => "ps",
            Some("XBOX") => "xbox",
            Some("SWITCH") => "switch",
            _ => "unknown",
        };
        let rar_prefix = match rarity_raw.as_str() {
            "RARE" => "레어",
            "MAGIC" => "매직",
            "CRAFTED" => "크래프트",
            _ => "",
        };
        let mut head = if !name_ko.is_empty() || !name_en.is_empty() {
            let h = if !name_ko.is_empty() { name_ko.clone() } else { name_en.clone() };
            if !base_ko.is_empty() && compact(&base_ko) != compact(&h) {
                format!("{h} ({base_ko})")
            } else {
                h
            }
        } else if !base_ko.is_empty() || !base_en.is_empty() {
            let bname = if !base_ko.is_empty() { base_ko.as_str() } else { base_en.as_str() };
            if !rar_prefix.is_empty() {
                format!("{rar_prefix} {bname}")
            } else {
                bname.to_string()
            }
        } else if !fil_ko.is_empty() {
            fil_ko.clone()
        } else {
            "(제목 없음)".to_string()
        };
        if opts.get("ethereal").and_then(|v| v.as_i64()) == Some(1) {
            head = format!("[무형] {head}");
        }
        let mut title_parts = vec![head];
        if !highlights.is_empty() {
            title_parts.push(highlights.join(" · "));
        }
        let (created, row_observed) = if completed {
            let end_raw = str_field("endDate");
            if !end_raw.is_empty() {
                format_local_stamp(&end_raw)
            } else {
                let fb = str_field("lastModifiedDate");
                let fb = if !fb.is_empty() { fb } else { str_field("createDate") };
                let (c, _) = format_local_stamp(&fb);
                (c, String::new())
            }
        } else {
            let cr = str_field("createDate");
            let cr = if !cr.is_empty() { cr } else { str_field("startDate") };
            let (c, _) = format_local_stamp(&cr);
            (c, observed.to_string())
        };
        let upd_raw = str_field("lastModifiedDate");
        let upd_raw = if !upd_raw.is_empty() { upd_raw } else { str_field("forceUpdateDate") };
        let (updated, _) = format_local_stamp(&upd_raw);

        rows.push(Listing {
            id: ident.clone(),
            title: title_parts.join(" · "),
            url: format!("{CC}/exchange/detail/{ident}"),
            site: "chaoscube".into(),
            side: "sell".into(),
            season: season.into(),
            mode: mode.into(),
            platform: platform.into(),
            price_raw: price.map(format_thousands_int).unwrap_or_default(),
            currency: if price.is_some() { "CP".into() } else { "unknown".into() },
            price,
            posted: created,
            updated,
            observed: row_observed,
            completed,
            names,
            options: opts,
            kind,
            base: if !base_ko.is_empty() { base_ko } else { base_en },
            season_src: if season != "unknown" { "field".into() } else { String::new() },
            mode_src: if mode != "unknown" { "field".into() } else { String::new() },
            edition: str_field("d2REXGameType"),
            quantity: obj.get("quantity").and_then(|v| v.as_i64()).map(|n| n as i32),
            ..Listing::default()
        });
    }
    Ok((rows, source.len()))
}

// ── Live HTTP helpers (Windows WinHTTP TLS 1.3, zero C compiler, no redirects) ─

pub fn get_public(url: &str) -> (String, Option<u16>, String, String) {
    get_public_with_cancel(url, None)
}

pub fn get_public_with_cancel(
    url: &str,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> (String, Option<u16>, String, String) {
    let headers = [
        ("User-Agent", "D2RTradeScan/1.0 (local personal use)"),
        ("Accept", "text/html"),
    ];
    let resp = match crate::http_win::request_with_cancel("GET", url, &headers, None, 5_000_000, false, 9000, cancel) {
        Ok(r) => r,
        Err(e) if e == "cancelled" => return ("cancelled".into(), None, "검색이 중지되었습니다.".into(), String::new()),
        Err(_) => return ("error".into(), None, "인터넷 연결을 확인해 주세요.".into(), String::new()),
    };
    let status = resp.status;
    if matches!(status, 401 | 403 | 429) || (300..400).contains(&status) {
        let msg = if status == 429 {
            "요청을 제한했습니다. 설정의 조회 간격을 늘린 뒤 다시 시도해 주세요.".to_string()
        } else {
            format!("접근 제한 또는 리디렉션 (HTTP {status}).")
        };
        return ("blocked".into(), Some(status), msg, String::new());
    }
    if status != 200 {
        return ("error".into(), Some(status), format!("공개 목록 HTTP {status}."), String::new());
    }
    if resp.exceeded_limit || resp.body.len() > 5_000_000 {
        return ("error".into(), Some(status), "공개 응답 크기 한도를 넘었습니다.".into(), String::new());
    }
    let html = String::from_utf8_lossy(&resp.body).into_owned();
    if resp.cf_mitigated || CHALLENGE_HTML_RE.is_match(&html) {
        return (
            "blocked".into(),
            Some(status),
            "인증·챌린지가 감지되어 자동 조회를 중단했습니다.".into(),
            String::new(),
        );
    }
    ("ok".into(), Some(status), String::new(), html)
}

pub fn cube_api_json(path: &str, payload: Option<&Value>) -> (String, Option<u16>, String, Option<Value>) {
    cube_api_json_with_cancel(path, payload, None)
}

pub fn cube_api_json_with_cancel(
    path: &str,
    payload: Option<&Value>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> (String, Option<u16>, String, Option<Value>) {
    let url = format!("{CC_API}{path}");
    let body_bytes = payload.and_then(|v| serde_json::to_vec(v).ok());
    let (method, headers): (&str, Vec<(&str, &str)>) = if body_bytes.is_some() {
        (
            "POST",
            vec![
                ("User-Agent", "D2RTradeScan/1.0 (local personal use)"),
                ("Accept", "application/json"),
                ("Content-Type", "application/json"),
            ],
        )
    } else {
        (
            "GET",
            vec![
                ("User-Agent", "D2RTradeScan/1.0 (local personal use)"),
                ("Accept", "application/json"),
            ],
        )
    };
    let resp = match crate::http_win::request_with_cancel(
        method,
        &url,
        &headers,
        body_bytes.as_deref(),
        5_000_000,
        false,
        9000,
        cancel,
    ) {
        Ok(r) => r,
        Err(e) if e == "cancelled" => return ("cancelled".into(), None, "검색이 중지되었습니다.".into(), None),
        Err(_) => return ("error".into(), None, "인터넷 연결을 확인해 주세요.".into(), None),
    };
    let status = resp.status;
    if matches!(status, 401 | 403 | 429) || (300..400).contains(&status) {
        let msg = if status == 429 {
            "요청을 제한했습니다. 설정의 조회 간격을 늘린 뒤 다시 시도해 주세요.".to_string()
        } else {
            format!("접근 제한 또는 리디렉션 (HTTP {status}).")
        };
        return ("blocked".into(), Some(status), msg, None);
    }
    if status != 200 {
        return ("error".into(), Some(status), format!("공개 API HTTP {status}."), None);
    }
    if resp.cf_mitigated {
        return ("blocked".into(), Some(status), "인증·챌린지가 감지되어 자동 조회를 중단했습니다.".into(), None);
    }
    if resp.exceeded_limit || resp.body.len() > 5_000_000 {
        return ("error".into(), Some(status), "공개 응답 크기 한도를 넘었습니다.".into(), None);
    }
    match serde_json::from_slice::<Value>(&resp.body) {
        Ok(v) => ("ok".into(), Some(status), String::new(), Some(v)),
        Err(_) => ("error".into(), Some(status), "카오스큐브 JSON 응답을 읽지 못했습니다.".into(), None),
    }
}
