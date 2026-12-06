//! D2R spatial row grouping, multi-variant voting, fullscreen Auto-ROI, and recognition pipeline
//! (ports `ocr_rows.py` and `paddle_pipeline.py`).

use crate::ppocr::{OcrError, OcrLine, PaddleOcrV5};
use crate::preprocess::{
    autocontrast_luma, box_blur_luma, crop_rgb, expand_border_luma, invert_luma, luma_to_rgb,
    max_rgb_channel, ocr_variants, resize_luma, sample_region_tone, suppress_dark_tooltip_bg,
    threshold_luma,
};
use d2r_core::game_data::{GameData, Identity};
use d2r_core::model::{Dictionary, Item, header_candidates, parse_option, title_body};
use d2r_core::text::{
    OPTIONS, compact, difflib_ratio, has_hangul, is_range_annotation, normalize_d2r_stat,
    option_key, strip_title_badges,
};
use fancy_regex::Regex as FancyRegex;
use image::RgbImage;
use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

static TOOLTIP_MARKER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)방어력|방력|내구도|레벨|피해|저항|홈\s*있음|소지품|삽입|생명력|마나|명중|공격\s*속도|시전\s*속도|타격\s*회복|달리기|Defense|Durability|Required|Damage|Resist|Socketed").unwrap()
});
static ITEM_SIGNAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"요구\s*레벨|내구도|방어력\s*:|피해\s*:|홈\s*있음|모든\s*기술|기술\s*레벨|한손\s*피해|양손\s*피해").unwrap()
});
static CHAR_SHEET_NOISE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:체력|마나|힘|민첩|활력|마력|스태미나|경험치|다음\s*레벨)\s*\d").unwrap()
});
static TWO_HANGUL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[가-힣].*[가-힣]").unwrap());
static CLEAN_HDR_ORNAMENT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"ÿc.|^[\s*★☆◆◇▶▷●◀•]+|[\s*★☆◆◇▶▷●◀•]+$").unwrap()
});
static CLEAN_HDR_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*\[\s*\d{2,}(?:\b|\D)|\s+\[(?:tc|qlvl|ilvl)\b").unwrap()
});
static RUNE_WORD_BOUNDARY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b룬\b").unwrap());
static STAT_SKIP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"클릭|삽입 가능|비교|판매 가격|캐릭터.{0,4}레벨|전용\W*$").unwrap()
});
static STAT_PCT_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<=\d)\s*0\s*/\s*0(?=\s*(?:$|증가|감소))").unwrap());
static STAT_STRAIGHT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[^\d+/:%-]*?[:.·]?\s*[+−-]?\s*\d+(?:[.,]\d+)?\s*%?\s*(?:증가|감소)?[\s.]*$").unwrap()
});
static STAT_SOCK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:홈\s*(?:있음)?|소켓)\s*[:\[(]?\s*[1-6]\s*[\])]?$").unwrap()
});
static STAT_STRIP_NUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\d,.:%+−-]+").unwrap());
static QUOTE_LEAD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*['‘’`"]"#).unwrap());
static FILTER_RUNE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\W*(?:(\d{1,2})[)\].\s]+)?\s*([가-힣]{1,3})\s*[룬른]\s*(?:\W*(\d{1,2})\W*|\[.*\]|\W*)$").unwrap()
});
static RUNE_CTX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"삽입\s*가능|아이템에\s*삽입").unwrap());
static ROTW_PIERCE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^적\s*의?\s*(화염|냉기|번개|독|마법|물리\s*피해)\s*저항\s*[-−]\s*(\d{1,2})\s*%$").unwrap()
});
static ROTW_MASTERY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(화염|냉기|번개|독|마법)\s*기술\s*피해\s*\+\s*(\d{1,2})\s*%$").unwrap()
});
static ROTW_ALL_STATS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^모든\s*능력치\s*\+\s*(\d{1,2})$").unwrap());
static ROTW_EXP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^경험치\s*획득량\s*\+\s*(\d{1,2})\s*%$").unwrap());

const PERCENT_KEYS: &[&str] = &[
    "ed", "edef", "ias", "fcr", "mf", "gf", "fhr", "frw", "cold_res", "fire_res", "light_res",
    "poison_res", "mana_regen", "lifedrainmindam", "manadrainmindam", "dr",
];
const FLAT_KEYS: &[&str] = &[
    "def", "level", "durability", "sockets", "life", "mana", "dex", "str", "vit", "energy",
    "skills", "@res", "ar", "flat_dr", "magic_damage_reduction", "hpregen",
];
const RUNE_ORDER: &[&str] = &[
    "엘", "엘드", "티르", "네프", "에드", "아이드", "탈", "랄", "오르트", "주울", "앰",
    "솔", "샤엘", "돌", "헬", "이오", "룸", "코", "팔", "렘", "풀", "우움",
    "말", "이스트", "굴", "벡스", "오움", "로", "수르", "베르", "자", "참", "조드",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub text: String,
    pub box_xy: (i32, i32, i32, i32),
    pub variant: usize,
    pub tone: String,
}

impl Reading {
    pub fn center(&self) -> f64 {
        (self.box_xy.1 as f64 + self.box_xy.3 as f64) / 2.0
    }
}

fn median_f64(mut vals: Vec<f64>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(f64::total_cmp);
    let n = vals.len();
    if n % 2 == 1 {
        vals[n / 2]
    } else {
        (vals[n / 2 - 1] + vals[n / 2]) / 2.0
    }
}

pub fn group_rows(readings: Vec<Reading>) -> Vec<Vec<Reading>> {
    let mut sorted = readings;
    sorted.sort_by(|a, b| a.center().total_cmp(&b.center()));
    let mut groups: Vec<Vec<Reading>> = Vec::new();
    for r in sorted {
        if r.text.trim().is_empty() {
            continue;
        }
        let (y0, y1) = (r.box_xy.1 as f64, r.box_xy.3 as f64);
        let mut best: Option<(f64, usize)> = None;
        for (gi, g) in groups.iter().enumerate() {
            let a = median_f64(g.iter().map(|x| x.box_xy.1 as f64).collect());
            let b = median_f64(g.iter().map(|x| x.box_xy.3 as f64).collect());
            let dist = (r.center() - (a + b) / 2.0).abs();
            if dist <= 0.55 * 1.0f64.max((y1 - y0).min(b - a)) {
                if best.is_none_or(|(bd, _)| dist < bd) {
                    best = Some((dist, gi));
                }
            }
        }
        if let Some((_, gi)) = best {
            groups[gi].push(r);
        } else {
            groups.push(vec![r]);
        }
    }
    groups
}

pub fn bands(image: &RgbImage, height: f64) -> Vec<(i32, i32)> {
    let (w, h) = (image.width(), image.height());
    let bright_full = max_rgb_channel(image);
    let x0 = ((w as f64 * 0.06).round_ties_even() as u32).min(w.saturating_sub(1));
    let x1 = ((w as f64 * 0.94).round_ties_even() as u32).clamp(x0 + 1, w);
    let cw = x1 - x0;
    let mut bright_raw = Vec::with_capacity((cw * h) as usize);
    let full_raw = bright_full.as_raw();
    for y in 0..h as usize {
        let s = y * w as usize + x0 as usize;
        bright_raw.extend_from_slice(&full_raw[s..s + cw as usize]);
    }
    let bright = image::GrayImage::from_raw(cw, h, bright_raw).unwrap();
    let blur_r = ((height * 0.62).round_ties_even() as u32).max(2);
    let blurred = box_blur_luma(&bright, blur_r);
    let b_raw = bright.as_raw();
    let bl_raw = blurred.as_raw();

    let min_cnt = 3usize.max(cw as usize / 100);
    let max_gap = ((height * 0.28).round_ties_even() as i32).max(2);
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for y in 0..h as usize {
        let mut cnt = 0usize;
        for x in 0..cw as usize {
            let idx = y * cw as usize + x;
            let br = b_raw[idx];
            let ct = br.saturating_sub(bl_raw[idx]);
            if br >= 103 && ct >= 30 {
                cnt += 1;
            }
        }
        if cnt >= min_cnt {
            let yi = y as i32;
            if let Some(last) = runs.last_mut() {
                if yi - last.1 <= max_gap {
                    last.1 = yi;
                    continue;
                }
            }
            runs.push((yi, yi));
        }
    }
    runs.into_iter()
        .map(|(a, b)| (a, b + 1))
        .filter(|&(a, b)| {
            let len = (b - a) as f64;
            len >= 3.0f64.max(0.38 * height) && len <= 1.7 * height
        })
        .collect()
}

fn line_views(
    image: &RgbImage,
    y0: u32,
    y1: u32,
    limit: u32,
    header: bool,
    x_span: (u32, u32),
) -> Vec<RgbImage> {
    let crop = crop_rgb(image, x_span.0, y0, x_span.1, y1);
    let bright = max_rgb_channel(&crop);
    let clean = suppress_dark_tooltip_bg(&bright);
    let gray = clean.unwrap_or_else(|| autocontrast_luma(&bright, 0.4));
    // Tighten horizontal bounds to non-empty bright text columns so short centered lines ("힘 +29")
    // aren't drowned by wide empty margins when sent straight to rec.onnx (`single = true`).
    let gray = {
        let (gw, gh) = (gray.width() as usize, gray.height() as usize);
        let raw = gray.as_raw();
        let mut x_lo = gw;
        let mut x_hi = 0usize;
        for x in 0..gw {
            let mut col_max = 0u8;
            for y in 0..gh {
                col_max = col_max.max(raw[y * gw + x]);
            }
            if col_max >= 55 {
                x_lo = x_lo.min(x);
                x_hi = x_hi.max(x);
            }
        }
        if x_lo < x_hi && (x_hi - x_lo + 1) >= 8 && (x_hi - x_lo + 1) < gw.saturating_sub(16) {
            let pad_c = (gh / 2).max(6);
            let cx0 = x_lo.saturating_sub(pad_c);
            let cx1 = (x_hi + 1 + pad_c).min(gw);
            let tw = cx1 - cx0;
            let mut trimmed = Vec::with_capacity(tw * gh);
            for y in 0..gh {
                let s = y * gw + cx0;
                trimmed.extend_from_slice(&raw[s..s + tw]);
            }
            image::GrayImage::from_raw(tw as u32, gh as u32, trimmed).unwrap_or(gray)
        } else {
            gray
        }
    };
    let (tw, th) = (gray.width() as f64, gray.height() as f64);
    let scale = 4.0f64
        .min(limit as f64 / (tw + 12.0).max(th + 12.0))
        .min(1.0f64.max(47.0 / (th - 5.0).max(1.0)));
    let nw = (tw * scale).round_ties_even().max(1.0) as u32;
    let nh = (th * scale).round_ties_even().max(1.0) as u32;
    let pad = ((4.0 * scale).round_ties_even() as u32).max(3);
    let mut imgs = vec![invert_luma(&gray)];
    if header {
        imgs.push(invert_luma(&threshold_luma(&gray, 110)));
    }
    imgs.into_iter()
        .map(|g| {
            let resized = resize_luma(&g, nw, nh, true);
            luma_to_rgb(&expand_border_luma(&resized, pad, 255))
        })
        .collect()
}

fn clean_header(line: &str) -> String {
    let badgeless = strip_title_badges(line);
    let src = if badgeless.is_empty() { line } else { badgeless.as_str() };
    let nfkc: String = src.nfkc().collect();
    let stripped = CLEAN_HDR_ORNAMENT_RE.replace_all(&nfkc, "");
    let first = header_candidates(&stripped)
        .into_iter()
        .next()
        .unwrap_or_default();
    let first = first.trim_matches(|c: char| matches!(c, ' ' | '*' | '-' | '•' | '|' | '"'));
    let cut = CLEAN_HDR_TAG_RE.splitn(first, 2).next().unwrap_or(first);
    cut.trim_matches(|c: char| matches!(c, ' ' | '*' | '-' | '•' | '|' | '"'))
        .to_string()
}

fn is_boundary(text: &str) -> bool {
    if is_range_annotation(text) {
        return false;
    }
    if title_body(text) {
        return true;
    }
    if let Some(row) = parse_option(text) {
        let k = option_key(&row[0]);
        if OPTIONS.iter().any(|(ok, _)| *ok == k) && !RUNE_WORD_BOUNDARY_RE.is_match(text) {
            return true;
        }
    }
    false
}

/// RotW jewel / sunder-charm lines that the legacy OPTIONS table has no key for. Recognizing
/// them here lets the multi-variant vote recover a digit one OCR pass dropped (`적의 번개 저항-%`).
fn rotw_stat_reading(t: &str) -> Option<(String, String, String)> {
    let t = t.trim_matches(|c: char| matches!(c, ' ' | '•' | '|' | '\'' | '’' | '‘' | '"' | '`' | '.'));
    if let Some(c) = ROTW_PIERCE_RE.captures(t) {
        return Some((format!("pierce:{}", compact(&c[1])), format!("-{}", &c[2]), "%".to_string()));
    }
    if let Some(c) = ROTW_MASTERY_RE.captures(t) {
        return Some((format!("mastery:{}", compact(&c[1])), c[2].to_string(), "%".to_string()));
    }
    if let Some(c) = ROTW_ALL_STATS_RE.captures(t) {
        return Some(("all_stats".to_string(), c[1].to_string(), String::new()));
    }
    if let Some(c) = ROTW_EXP_RE.captures(t) {
        return Some(("exp".to_string(), c[1].to_string(), "%".to_string()));
    }
    None
}

fn stat_reading(text: &str) -> Option<(String, String, String)> {
    let t: String = normalize_d2r_stat(text)
        .nfkc()
        .collect::<String>()
        .trim_matches(|c: char| matches!(c, ' ' | '•' | '|'))
        .to_string();
    if STAT_SKIP_RE.is_match(&t) {
        return None;
    }
    if let Some(r) = rotw_stat_reading(&t) {
        return Some(r);
    }
    let row = parse_option(&t)?;
    let key = option_key(&row[0]);
    let val = row[1].clone();
    let unit = row[2].clone();
    let is_pct = PERCENT_KEYS.contains(&key.as_str());
    let is_flat = FLAT_KEYS.contains(&key.as_str());
    if (!is_pct && !is_flat) || (is_pct && unit != "%") || (!is_pct && !unit.is_empty()) || key == "durability" {
        return None;
    }
    let clean = STAT_PCT_RE.replace_all(&t, "%").into_owned();
    if !STAT_STRAIGHT_RE.is_match(&clean) && (key != "sockets" || !STAT_SOCK_RE.is_match(&clean)) {
        return None;
    }
    let label = compact(&STAT_STRIP_NUM_RE.replace_all(&clean, ""));
    let mut allowed: BTreeSet<String> = OPTIONS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, aliases)| aliases.iter().map(|a| compact(a)).collect())
        .unwrap_or_default();
    let extras: &[&str] = match key.as_str() {
        "level" => &["착용가능한레벨", "구레벨", "요구레를", "레벨"],
        "mf" => &[
            "마법아이템발견확률증가", "매직아이템발견확률증가", "마법아템발견확률증가",
            "마법템발견확률증가", "마법아이템발견확를증가", "마법아템발견확를증가", "마법템발견확를증가",
            "법아이템발견확률증", "법아이템발견확률증가", "법아이템발견확를증", "법아이템발견확를증가",
        ],
        "@res" => &["고든저항"],
        "gf" => &["괴물에게서얻는금화증가"],
        "edef" => &["방어력증가", "방력증가", "방이력증가"],
        "ed" => &["피해증가"],
        "frw" => &["달리기걸기속도"],
        "ar" => &["명중", "명중를"],
        "sockets" => &["홈있음", "호이음"],
        "lifedrainmindam" => &["적중당생명력훔침", "적중당생명력"],
        "manadrainmindam" => &["적중당마나훔침", "적중당마나"],
        "dr" => &["피해감소", "받는물리피해감소"],
        "flat_dr" => &["피해감소", "물리피해감소"],
        "magic_damage_reduction" => &["마법피해감소"],
        _ => &[],
    };
    for e in extras {
        allowed.insert((*e).to_string());
    }
    if !allowed.contains(&label) {
        return None;
    }
    let fv: f64 = val.parse().ok()?;
    if (key == "level" && !(1.0..=99.0).contains(&fv))
        || (key == "sockets" && !(1.0..=6.0).contains(&fv))
    {
        return None;
    }
    Some((key, val, unit))
}

fn row_body(group: &[Reading], preferred: usize) -> Option<Reading> {
    let mut ordered: Vec<&Reading> = group.iter().collect();
    ordered.sort_by_key(|r| (r.variant != preferred, r.variant >= 5, r.variant));
    let old = ordered.iter().find(|r| r.variant == preferred).copied();
    let mut choices: IndexMap<(String, String, String), Vec<&Reading>> = IndexMap::new();
    for &r in &ordered {
        if let Some(sig) = stat_reading(&r.text) {
            choices.entry(sig).or_default().push(r);
        }
    }
    if choices.is_empty() {
        // Cross-variant fusion for short stats where one variant reads the label ("힘+2?")
        // and another variant reads the clean signed number ("+29") on the exact same row.
        let mut label_key: Option<(String, &Reading)> = None;
        let mut pure_num: Option<(String, String)> = None;
        for &r in &ordered {
            let t = normalize_d2r_stat(&r.text).nfkc().collect::<String>();
            let trimmed = t.trim();
            if pure_num.is_none()
                && trimmed.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '−' | '%' | ' '))
                && trimmed.chars().any(|c| c.is_ascii_digit())
            {
                let unit = if trimmed.ends_with('%') { "%".to_string() } else { String::new() };
                let num: String = trimmed.chars().filter(|c| c.is_ascii_digit() || matches!(c, '+' | '-')).collect();
                if !num.is_empty() {
                    pure_num = Some((num, unit));
                }
            } else if label_key.is_none() {
                let letters: String = trimmed
                    .chars()
                    .filter(|c| !c.is_ascii_digit() && !matches!(c, '+' | '-' | '−' | '?' | '%' | ':' | '.' | '\'' | '"'))
                    .collect();
                let k = option_key(letters.trim());
                if (FLAT_KEYS.contains(&k.as_str()) || PERCENT_KEYS.contains(&k.as_str()))
                    && k != "level"
                    && k != "durability"
                {
                    label_key = Some((k, r));
                }
            }
        }
        if let (Some((k, lr)), Some((num, unit))) = (label_key, pure_num) {
            let is_pct = PERCENT_KEYS.contains(&k.as_str());
            if (is_pct && unit == "%") || (!is_pct && unit.is_empty()) {
                if let Some(disp) = d2r_core::text::option_display_label(&k) {
                    let mut fused = lr.clone();
                    fused.text = format!("{disp} {num}{unit}");
                    return Some(fused);
                }
            }
        }
        return old.cloned();
    }
    let mut ranking: Vec<((String, String, String), usize)> = choices
        .iter()
        .map(|(k, v)| {
            let uniq: BTreeSet<usize> = v.iter().map(|r| r.variant).collect();
            (k.clone(), uniq.len())
        })
        .collect();
    ranking.sort_by(|a, b| b.1.cmp(&a.1));
    let (ref best, votes) = ranking[0];
    if ranking.len() > 1 && votes == ranking[1].1 {
        return old.cloned();
    }
    let current = old.and_then(|o| stat_reading(&o.text));
    if current.as_ref() == Some(best) {
        return old.cloned();
    }
    if let Some(ref cur) = current {
        if cur.0 != best.0 || votes < 3 || cur.1.starts_with('-') != best.1.starts_with('-') {
            return old.cloned();
        }
    }
    if old.is_none() && votes < 2 && choices[best].iter().all(|r| r.variant < 5) {
        return None;
    }
    if let Some(o) = old {
        if let Some(old_opt) = parse_option(&o.text) {
            let ok = option_key(&old_opt[0]);
            if OPTIONS.iter().any(|(k, _)| *k == ok) && ok != best.0 {
                if current.is_some() || old_opt[1] != best.1 || old_opt[2] != best.2 {
                    return Some(o.clone());
                }
            }
        }
    }
    Some(choices[best][0].clone())
}

fn rune_words_map(game: &GameData) -> IndexMap<String, IndexSet<Identity>> {
    let mut result: IndexMap<String, IndexSet<Identity>> = IndexMap::new();
    for (ident, versions) in &game.named {
        if ident.0 != "runeword" {
            continue;
        }
        for ld in versions.values() {
            if ld.runes.len() >= 2 {
                let mut seq = String::new();
                for code in &ld.runes {
                    if let Some(b) = game.all_bases.get(code) {
                        let c = compact(&b.1);
                        seq.push_str(c.strip_suffix("룬").unwrap_or(&c));
                    }
                }
                result.entry(seq).or_default().insert(ident.clone());
            }
        }
    }
    result
}

fn rune_sequence(text: &str, game: &GameData) -> Option<Identity> {
    if !QUOTE_LEAD_RE.is_match(text) || !has_hangul(text) {
        return None;
    }
    let key = compact(text);
    let rw = rune_words_map(game);
    if let Some(pool) = rw.get(&key) {
        if pool.len() == 1 {
            return pool.iter().next().cloned();
        }
    }
    let key_len = key.chars().count();
    if key_len >= 4 {
        let jk: String = key.nfd().collect();
        let mut scored: IndexMap<Identity, f64> = IndexMap::new();
        for (seq, ids) in &rw {
            if ids.len() != 1 || seq.chars().count().abs_diff(key_len) > 2 {
                continue;
            }
            let seq_nfd: String = seq.nfd().collect();
            let s = difflib_ratio(&jk, &seq_nfd);
            if s >= 0.86 {
                let ident = ids.iter().next().unwrap().clone();
                let e = scored.entry(ident).or_insert(0.0);
                if s > *e {
                    *e = s;
                }
            }
        }
        let mut ranked: Vec<(Identity, f64)> = scored.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
        if !ranked.is_empty() && (ranked.len() == 1 || ranked[0].1 - ranked[1].1 >= 0.08) {
            return Some(ranked[0].0.clone());
        }
    }
    None
}

fn filter_rune(text: &str, dictionary: &Dictionary) -> Option<String> {
    let caps = FILTER_RUNE_RE.captures(text)?;
    let name = caps.get(2)?.as_str();
    let (rows, _) = dictionary.find(&format!("{name} 룬"), false, Some("rune"), true);
    if rows.len() == 1 && rows[0].kind == "rune" {
        return Some(rows[0].ko.clone());
    }
    let idx_s = caps.get(1).or_else(|| caps.get(3))?.as_str();
    let idx: usize = idx_s.parse().ok()?;
    if (1..=RUNE_ORDER.len()).contains(&idx) {
        let expected = RUNE_ORDER[idx - 1];
        if expected.ends_with(name) && expected.chars().count().saturating_sub(name.chars().count()) == 1 {
            let (rows, _) = dictionary.find(&format!("{expected} 룬"), false, Some("rune"), true);
            if rows.len() == 1 && rows[0].kind == "rune" {
                return Some(rows[0].ko.clone());
            }
        }
    }
    None
}

fn palette_allows(tone: &str, kind: &str) -> Option<bool> {
    match tone {
        "blue" => Some(matches!(kind, "magic" | "charm" | "jewel")),
        "yellow" => Some(matches!(kind, "rare" | "jewel")),
        "set" => Some(kind == "set"),
        "unique" => Some(matches!(kind, "unique" | "runeword")),
        "orange" => Some(kind == "rune"),
        _ => None,
    }
}

struct HeaderCand {
    rank: f64,
    ident: (String, String),
    item: Item,
    chosen: String,
    subtitle: String,
    anchor_center: f64,
    is_recipe: bool,
    tones: IndexMap<String, String>,
}

fn header_result(variants: &[Vec<Reading>], dictionary: &Dictionary) -> Option<HeaderCand> {
    let mut candidates: Vec<HeaderCand> = Vec::new();
    let mut identities: BTreeMap<(String, String), usize> = BTreeMap::new();
    let game = &dictionary.game;

    for lines in variants {
        if lines.is_empty() {
            continue;
        }
        let title_n = lines
            .iter()
            .take(8)
            .position(|r| is_boundary(&r.text))
            .unwrap_or_else(|| lines.len().min(8));
        if title_n == 0 {
            continue;
        }
        let texts: Vec<String> = lines
            .iter()
            .enumerate()
            .map(|(i, x)| {
                if i < title_n {
                    clean_header(&x.text)
                } else {
                    x.text.trim().to_string()
                }
            })
            .collect();
        let mut tones: IndexMap<String, String> = IndexMap::new();
        for (i, r) in lines.iter().take(title_n).enumerate() {
            if !r.tone.is_empty() {
                tones.insert(texts[i].clone(), r.tone.clone());
            }
        }
        let base_codes: Vec<Option<String>> = (0..title_n)
            .map(|i| game.base_code(&texts[i], false))
            .collect();
        let rune_context = lines
            .get(1..5.min(lines.len()))
            .is_some_and(|sl| sl.iter().any(|r| RUNE_CTX_RE.is_match(&r.text)));

        for i in 0..title_n {
            let r = &lines[i];
            if is_range_annotation(&r.text) {
                continue;
            }
            let text = &texts[i];
            let key = compact(text);
            if key.is_empty() || !has_hangul(text) {
                continue;
            }
            let sub = (i + 1..title_n)
                .find(|&j| !is_range_annotation(&lines[j].text))
                .and_then(|j| base_codes.get(j).and_then(|o| o.as_ref()));
            let mut follow: Vec<String> = texts[i..].to_vec();
            let mut rank = 0.0f64;

            let rune = filter_rune(text, dictionary);
            if let Some(ref rk) = rune {
                if r.tone == "orange" || rune_context {
                    follow = std::iter::once(rk.clone())
                        .chain(texts[i + 1..].iter().cloned())
                        .collect();
                    rank = 32.0;
                }
            } else if r.tone == "orange" && !rune_context {
                continue;
            }

            let mut seq = rune_sequence(&r.text, game);
            let mut recipe_base = String::new();
            let valid_seq_pos = matches!(i, 1 | 2 | 3)
                && ((0..i).any(|j| base_codes[j].is_some())
                    || lines[..i].iter().any(|x| x.tone == "unique"));
            if !valid_seq_pos {
                seq = None;
            }
            if let Some(ref s) = seq {
                let name = s.1.clone();
                let base_i = (0..i).rev().find(|&j| base_codes[j].is_some());
                if let Some(bi) = base_i {
                    recipe_base = texts[bi].clone();
                }
                let mut f = vec![name];
                if !recipe_base.is_empty() {
                    f.push(recipe_base.clone());
                }
                f.extend(texts[i..].iter().cloned());
                follow = f;
                rank = 36.0;
            }

            let take_n = 8.max(title_n.saturating_sub(i) + 6).min(follow.len());
            let mut test = dictionary.parse(
                &follow[..take_n].join("\n"),
                Some(&tones),
                Some(2.min(title_n - i)),
            );
            if test.ko.is_empty() || title_body(&test.ko) {
                continue;
            }
            if rank == 0.0
                && !matches!(test.kind.as_str(), "base" | "other" | "rune")
                && matches!(test.confidence.as_str(), "높음" | "보통")
            {
                rank = if test.confidence == "높음" { 26.0 } else { 20.0 };
                if compact(&test.ko) == key {
                    rank += 4.0;
                }
                if sub.is_some() {
                    rank += 2.0;
                }
            }
            if rank == 0.0 {
                if let Some(ref bc) = base_codes[i] {
                    if let Some(b) = game.all_bases.get(bc) {
                        if b.0 == "base" && (i == 0 || palette_allows(&r.tone, "").is_none()) {
                            follow = std::iter::once(b.1.clone())
                                .chain(texts[i + 1..].iter().cloned())
                                .collect();
                            test = dictionary.parse(
                                &follow[..4.min(follow.len())].join("\n"),
                                Some(&tones),
                                Some(1),
                            );
                            if test.kind == "base" {
                                rank = 18.0;
                            }
                        }
                    }
                }
            }
            if rank == 0.0
                && test.kind == "rune"
                && (rune_context || r.tone == "orange")
                && (rune.is_some() || key.ends_with("룬"))
            {
                rank = 25.0;
            }
            if rank == 0.0 && matches!(test.kind.as_str(), "rare" | "jewel" | "charm" | "magic") {
                rank = if test.kind == "magic" && matches!(test.confidence.as_str(), "높음" | "보통") {
                    22.0
                } else if test.kind == "rare" {
                    20.0
                } else {
                    13.0
                };
            }
            if rank == 0.0 {
                continue;
            }
            if let Some(ok) = palette_allows(&r.tone, &test.kind) {
                rank += if ok { 3.0 } else { -7.0 };
            }
            if test.kind == "base"
                && i > 0
                && lines[..i].iter().any(|x| palette_allows(&x.tone, "").is_some())
            {
                rank -= 8.0;
            }
            rank -= (i * 2) as f64;
            let ident = (test.kind.clone(), compact(&test.ko));
            *identities.entry(ident.clone()).or_insert(0) += 1;

            let chosen = if let Some(ref s) = seq {
                s.1.clone()
            } else {
                follow[0].clone()
            };
            let subtitle = if seq.is_some() {
                recipe_base
            } else if follow.len() > 1 && !is_boundary(&follow[1]) && (sub.is_some() || !test.base.is_empty()) {
                follow[1].clone()
            } else {
                String::new()
            };
            let anchor_center = if seq.is_some() {
                lines[0].center()
            } else {
                lines[i].center()
            };
            candidates.push(HeaderCand {
                rank,
                ident,
                item: test,
                chosen,
                subtitle,
                anchor_center,
                is_recipe: seq.is_some(),
                tones: tones.clone(),
            });
        }
    }

    candidates.into_iter().max_by(|a, b| {
        let sa = a.rank + (identities.get(&a.ident).copied().unwrap_or(1).saturating_sub(1).min(4) as f64) * 1.8;
        let sb = b.rank + (identities.get(&b.ident).copied().unwrap_or(1).saturating_sub(1).min(4) as f64) * 1.8;
        sa.total_cmp(&sb)
    })
}

pub fn detect_fullscreen_tooltip_box(
    original: &RgbImage,
    lines: &[OcrLine],
    image_size: (u32, u32),
) -> Option<(u32, u32, u32, u32)> {
    if original.width() < 1200 || original.height() < 680 || lines.len() < 3 {
        return None;
    }
    let sx = original.width() as f64 / image_size.0.max(1) as f64;
    let sy = original.height() as f64 / image_size.1.max(1) as f64;
    let mut items: Vec<(f64, f64, f64, f64, &str)> = Vec::new();
    for line in lines {
        let txt = line.text.trim();
        if txt.is_empty() {
            continue;
        }
        let b = line.box_rect;
        let x0 = b.x * sx;
        let y0 = b.y * sy;
        let x1 = (b.x + b.width) * sx;
        let y1 = (b.y + b.height) * sy;
        if x1 > x0 && y1 > y0 {
            items.push((x0, y0, x1, y1, txt));
        }
    }
    if items.len() < 3 {
        return None;
    }
    items.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut hs: Vec<f64> = items.iter().map(|r| r.3 - r.1).collect();
    hs.sort_by(f64::total_cmp);
    let med_h = 8.0f64.max(hs[hs.len() / 2]);

    let mut stacks: Vec<Vec<(f64, f64, f64, f64, &str)>> = Vec::new();
    for item in items {
        let (x0, y0, x1, _y1, _) = item;
        let cx = (x0 + x1) / 2.0;
        let mut best_idx: Option<usize> = None;
        let mut best_gap = f64::INFINITY;
        for (si, st) in stacks.iter().enumerate() {
            let sx0 = st.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
            let sx1 = st.iter().map(|r| r.2).fold(f64::NEG_INFINITY, f64::max);
            let sy1 = st.iter().map(|r| r.3).fold(f64::NEG_INFINITY, f64::max);
            let scx = (sx0 + sx1) / 2.0;
            let gap = y0 - sy1;
            let overlap_x = x1.min(sx1) - x0.max(sx0);
            let min_w = 1.0f64.max((x1 - x0).min(sx1 - sx0));
            if gap >= -med_h
                && gap <= 3.2 * med_h
                && (overlap_x >= 0.2 * min_w || (cx - scx).abs() <= 60.0f64.max(4.0 * med_h))
                && gap.abs() < best_gap
            {
                best_gap = gap.abs();
                best_idx = Some(si);
            }
        }
        if let Some(si) = best_idx {
            stacks[si].push(item);
        } else {
            stacks.push(vec![item]);
        }
    }

    let mut best_score = (0usize, 0usize);
    let mut best_box: Option<(u32, u32, u32, u32)> = None;
    let full_area = (original.width() as u64) * (original.height() as u64);

    for st in stacks {
        if st.len() < 3 {
            continue;
        }
        let markers = st.iter().filter(|r| TOOLTIP_MARKER_RE.is_match(r.4)).count();
        if markers < 1 {
            continue;
        }
        let bx0 = st.iter().map(|r| r.0).fold(f64::INFINITY, f64::min);
        let by0 = st.iter().map(|r| r.1).fold(f64::INFINITY, f64::min);
        let bx1 = st.iter().map(|r| r.2).fold(f64::NEG_INFINITY, f64::max);
        let by1 = st.iter().map(|r| r.3).fold(f64::NEG_INFINITY, f64::max);
        if (bx1 - bx0) > original.width() as f64 * 0.65 || (by1 - by0) > original.height() as f64 * 0.92 {
            continue;
        }
        let pad_x = 24.0f64.max(1.8 * med_h);
        let pad_y = 20.0f64.max(1.8 * med_h);
        let cx0 = (bx0 - pad_x).max(0.0) as u32;
        let cy0 = (by0 - pad_y).max(0.0) as u32;
        let cx1 = ((bx1 + pad_x) as u32).min(original.width());
        let cy1 = ((by1 + pad_y) as u32).min(original.height());
        let crop_area = (cx1.saturating_sub(cx0) as u64) * (cy1.saturating_sub(cy0) as u64);
        if (crop_area as f64) >= (full_area as f64) * 0.45 {
            continue;
        }
        let item_signals = st.iter().filter(|r| ITEM_SIGNAL_RE.is_match(r.4)).count();
        let char_noise = st
            .iter()
            .filter(|r| CHAR_SHEET_NOISE_RE.is_match(r.4.trim()))
            .count();
        if char_noise >= 3 && item_signals == 0 {
            continue;
        }
        let score = (item_signals * 2 + markers, st.len());
        if score > best_score {
            best_score = score;
            best_box = Some((cx0, cy0, cx1, cy1));
        }
    }
    best_box
}

fn evaluate_lines(
    lines: &[OcrLine],
    original: &RgbImage,
    img_size: (u32, u32),
    dictionary: &Dictionary,
) -> (f64, Item) {
    let raw = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut tones: IndexMap<String, String> = IndexMap::new();
    for line in lines.iter().take(4) {
        let b = line.box_rect;
        let tone = sample_region_tone(original, &[(b.x, b.y, b.width, b.height)], img_size);
        tones.insert(line.text.trim().to_string(), tone);
    }
    let parsed = dictionary.parse(&raw, Some(&tones), None);
    let known_cnt = parsed
        .options
        .iter()
        .map(|o| option_key(&o[0]))
        .filter(|k| OPTIONS.iter().any(|(ok, _)| *ok == k.as_str()))
        .collect::<BTreeSet<_>>()
        .len();
    let conf_pts = match parsed.confidence.as_str() {
        "높음" => 36.0,
        "보통" => 29.0,
        "낮음" => 3.0,
        _ => 0.0,
    };
    let mut rank = conf_pts + (known_cnt.min(16) as f64) * 2.0;
    rank += (parsed.options.len().min(20) as f64) * 0.25;
    if matches!(parsed.kind.as_str(), "rare" | "jewel" | "charm" | "magic") {
        rank += 8.0;
    }
    let valid_checks = parsed
        .option_checks
        .values()
        .filter(|s| matches!(s.status.as_str(), "fixed" | "variable"))
        .count()
        .min(5);
    rank += (valid_checks as f64) * 0.6;
    if parsed.sockets > 0 {
        rank += 3.0;
    }
    if parsed.ethereal {
        rank += 2.0;
    }
    if parsed.superior {
        rank += 2.0;
    }
    if parsed.base.contains(" / ") {
        rank += 3.0;
    }
    (rank, parsed)
}

fn to_readings(
    lines: &[OcrLine],
    original: &RgbImage,
    img_size: (u32, u32),
    variant: usize,
    with_tones: bool,
) -> Vec<Reading> {
    let sx = original.width() as f64 / img_size.0.max(1) as f64;
    let sy = original.height() as f64 / img_size.1.max(1) as f64;
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let b = line.box_rect;
        let bx = (
            (b.x * sx).round_ties_even() as i32,
            (b.y * sy).round_ties_even() as i32,
            ((b.x + b.width) * sx).round_ties_even() as i32,
            ((b.y + b.height) * sy).round_ties_even() as i32,
        );
        let tone = if with_tones && i < 6 {
            sample_region_tone(original, &[(b.x, b.y, b.width, b.height)], img_size)
        } else {
            String::new()
        };
        out.push(Reading {
            text: line.text.trim().to_string(),
            box_xy: bx,
            variant,
            tone,
        });
    }
    out
}

fn fuse(
    original: &RgbImage,
    passes: &[Vec<Reading>],
    variant_splits: &[Option<(RgbImage, Vec<(f64, f64, f64, f64)>)>],
    baseline: &Item,
    preferred: usize,
    dictionary: &Dictionary,
    backend: &PaddleOcrV5,
    limit: u32,
) -> Result<Item, OcrError> {
    let all_r: Vec<Reading> = passes.iter().flat_map(|ls| ls.iter().cloned()).collect();
    let mut groups = group_rows(all_r);
    if groups.is_empty() || original.height() > 2400 || original.width() > 2400 {
        return Ok(baseline.clone());
    }
    let fh = median_f64(
        groups
            .iter()
            .flat_map(|g| g.iter())
            .map(|r| ((r.box_xy.3 - r.box_xy.1) as f64).clamp(4.0, 35.0))
            .collect(),
    );
    let min_x0 = groups
        .iter()
        .flat_map(|g| g.iter())
        .map(|r| r.box_xy.0)
        .min()
        .unwrap_or(0) as f64;
    let max_x1 = groups
        .iter()
        .flat_map(|g| g.iter())
        .map(|r| r.box_xy.2)
        .max()
        .unwrap_or(original.width() as i32) as f64;
    let tx0 = (min_x0 - fh * 1.5).round_ties_even().max(0.0) as u32;
    let tx1 = (max_x1 + fh * 1.5)
        .round_ties_even()
        .min(original.width() as f64) as u32;
    let x_span = if tx1.saturating_sub(tx0) >= 32u32.max((original.width() as f64 * 0.25).round_ties_even() as u32) {
        (tx0, tx1)
    } else {
        (0, original.width())
    };
    let guesses = bands(original, fh);
    let first_y = median_f64(groups[0].iter().map(|r| r.center()).collect());
    let top_limit = first_y + 11.0f64.max(2.8 * fh);

    let mut retries: Vec<(i32, i32, bool)> = Vec::new();
    for (a, b) in guesses {
        let center = (a as f64 + b as f64) / 2.0;
        let close = groups.iter().find(|g| {
            let gc = median_f64(g.iter().map(|x| x.center()).collect());
            (gc - center).abs() <= 0.75 * fh
        });
        let head = center <= top_limit
            && !close.is_some_and(|g| g.iter().filter(|r| is_boundary(&r.text)).count() > g.len() / 2);
        if !head && retries.len() >= 13 {
            continue;
        }
        if let Some(g) = close {
            if !head {
                let mut counts: BTreeMap<(String, String, String), usize> = BTreeMap::new();
                for r in g {
                    if let Some(sr) = stat_reading(&r.text) {
                        *counts.entry(sr).or_insert(0) += 1;
                    }
                }
                if counts.values().any(|&n| n >= 2) {
                    continue;
                }
            }
            if head {
                let good_vars: BTreeSet<usize> = g
                    .iter()
                    .filter(|r| {
                        !compact(&r.text).is_empty()
                            && !dictionary.find(&clean_header(&r.text), false, None, true).0.is_empty()
                    })
                    .map(|r| r.variant)
                    .collect();
                if good_vars.len() >= 3 {
                    continue;
                }
            }
        }
        retries.push((a, b, head));
    }

    let mut retry_reads: Vec<Reading> = Vec::new();
    for &(a, b, head) in retries.iter().take(16) {
        let center = (a as f64 + b as f64) / 2.0;
        let pad = ((fh * 0.25).round_ties_even() as i32).max(2);
        let y0 = (a - pad).max(0) as u32;
        let y1 = (b + pad).min(original.height() as i32).max((y0 + 1) as i32) as u32;
        let mut tone = String::new();
        if let Some(aligned) = groups.iter().min_by(|g1, g2| {
            let d1 = (median_f64(g1.iter().map(|r| r.center()).collect()) - center).abs();
            let d2 = (median_f64(g2.iter().map(|r| r.center()).collect()) - center).abs();
            d1.total_cmp(&d2)
        }) {
            let dist = (median_f64(aligned.iter().map(|r| r.center()).collect()) - center).abs();
            if dist <= 0.77 * fh {
                let mut votes: BTreeMap<&str, usize> = BTreeMap::new();
                for r in aligned {
                    if !r.tone.is_empty() {
                        *votes.entry(r.tone.as_str()).or_insert(0) += 1;
                    }
                }
                if let Some((t, _)) = votes.into_iter().max_by_key(|(_, c)| *c) {
                    tone = t.to_string();
                }
            }
        }
        for (vi, view) in line_views(original, y0, y1, limit, head, x_span).into_iter().enumerate() {
            let scanned = backend.scan(&view, true)?;
            let texts: Vec<String> = scanned
                .into_iter()
                .map(|r| r.text.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            if texts.is_empty() || texts.len() > 2 {
                continue;
            }
            retry_reads.push(Reading {
                text: texts.join(" "),
                box_xy: (x_span.0 as i32, a, x_span.1 as i32, b),
                variant: 5 + vi,
                tone: tone.clone(),
            });
        }
    }

    let mut combined: Vec<Reading> = groups.into_iter().flatten().collect();
    combined.extend(retry_reads);
    groups = group_rows(combined);

    let upper_len = groups
        .iter()
        .filter(|g| median_f64(g.iter().map(|r| r.center()).collect()) <= top_limit)
        .count();
    let shortlist_len = upper_len.min(5);
    let mut variants: Vec<Vec<Reading>> = passes.to_vec();
    for mode in 0..=1usize {
        let mut context: Vec<Reading> = Vec::new();
        for g in &groups[..shortlist_len] {
            if let Some(best) = g.iter().max_by_key(|r| {
                (
                    if mode == 1 { r.variant >= 5 } else { r.variant == preferred },
                    compact(&r.text).chars().count(),
                )
            }) {
                context.push(best.clone());
            }
        }
        let bottom: Vec<Reading> = groups[shortlist_len..(shortlist_len + 3).min(groups.len())]
            .iter()
            .filter_map(|g| row_body(g, preferred))
            .collect();
        let mut v_base = context.clone();
        v_base.extend(bottom.iter().cloned());
        variants.push(v_base);

        for j in 0..shortlist_len.min(4) {
            let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
            for r in &groups[j] {
                let k = (compact(&r.text), r.tone.clone());
                if seen.contains(&k) || Some(r) == context.get(j) {
                    continue;
                }
                seen.insert(k);
                let mut v = Vec::with_capacity(context.len() + bottom.len());
                v.extend(context[..j].iter().cloned());
                v.push(r.clone());
                if j + 1 < context.len() {
                    v.extend(context[j + 1..].iter().cloned());
                }
                v.extend(bottom.iter().cloned());
                variants.push(v);
            }
        }
    }

    let mut title = header_result(&variants, dictionary);
    let uncertain_title = title.as_ref().is_none_or(|t| {
        t.rank < 21.0
            || t.item.kind == "other"
            || (t.item.kind == "rare" && t.item.confidence != "높음")
    });
    if uncertain_title && shortlist_len > 0 && variant_splits.iter().any(|o| o.is_some()) {
        let mut base_context: Vec<Reading> = Vec::new();
        for g in &groups[..shortlist_len] {
            if let Some(best) = g.iter().max_by_key(|r| {
                (r.variant == preferred, compact(&r.text).chars().count())
            }) {
                base_context.push(best.clone());
            }
        }
        let base_bottom: Vec<Reading> = groups[shortlist_len..(shortlist_len + 3).min(groups.len())]
            .iter()
            .filter_map(|g| row_body(g, preferred))
            .collect();
        let row_centers: Vec<f64> = groups[..shortlist_len]
            .iter()
            .map(|g| median_f64(g.iter().map(|r| r.center()).collect()))
            .collect();

        let mut split_variants: Vec<Vec<Reading>> = Vec::new();
        let mut seen_splits: BTreeSet<(usize, String)> = BTreeSet::new();
        for (vi, entry) in variant_splits.iter().enumerate() {
            let Some((v_img, boxes)) = entry else {
                continue;
            };
            let ocr_lines = backend.scan_boxes(v_img, boxes.clone())?;
            let img_size = (v_img.width(), v_img.height());
            let readings = to_readings(&ocr_lines, original, img_size, 100 + vi, true);
            for r in readings {
                let key = compact(&r.text);
                if key.is_empty() || !has_hangul(&r.text) || is_range_annotation(&r.text) {
                    continue;
                }
                let cy = r.center();
                let Some((j, &rc)) = row_centers
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| ((*a - cy).abs()).total_cmp(&((*b - cy).abs())))
                else {
                    continue;
                };
                if (rc - cy).abs() > 0.85 * fh || j >= base_context.len() {
                    continue;
                }
                if !seen_splits.insert((j, key)) {
                    continue;
                }
                let mut v = Vec::with_capacity(base_context.len() + base_bottom.len());
                v.extend(base_context[..j].iter().cloned());
                v.push(r);
                if j + 1 < base_context.len() {
                    v.extend(base_context[j + 1..].iter().cloned());
                }
                v.extend(base_bottom.iter().cloned());
                split_variants.push(v);
            }
        }
        if !split_variants.is_empty() {
            if let Some(st) = header_result(&split_variants, dictionary) {
                if st.rank >= 18.0
                    && st.item.kind != "other"
                    && title
                        .as_ref()
                        .is_none_or(|t| st.rank > t.rank || t.item.kind == "other")
                {
                    title = Some(st);
                }
            }
        }
    }
    let primary = &passes[preferred];
    let first_boundary = primary
        .iter()
        .find(|r| is_boundary(&r.text))
        .map(|r| r.center())
        .unwrap_or(f64::INFINITY);

    let mut chosen: Vec<Reading> = Vec::new();
    for g in &groups {
        let cy = median_f64(g.iter().map(|r| r.center()).collect());
        let elected = if cy < first_boundary {
            g.iter().find(|r| r.variant == preferred).cloned()
        } else {
            row_body(g, preferred)
        };
        if let Some(e) = elected {
            chosen.push(e);
        }
    }

    let tail: Vec<Reading> = chosen.iter().filter(|r| r.center() >= first_boundary).cloned().collect();
    let mut prefix: Vec<Reading> = chosen.iter().filter(|r| r.center() < first_boundary).cloned().collect();
    let mut raw_title: Vec<String> = Vec::new();
    let mut tones: IndexMap<String, String> = IndexMap::new();
    let mut recipe_used = false;
    let old_known = baseline.kind != "other" && baseline.confidence == "높음";

    if let Some(t) = title {
        let same = (baseline.kind.clone(), compact(&baseline.ko)) == t.ident;
        let demote_rare = matches!(baseline.kind.as_str(), "rare" | "magic") && t.item.kind == "base";
        let supported = t.rank >= 12.0
            && !demote_rare
            && (!old_known
                || same
                || t.rank >= 32.0
                || (baseline.kind == "base"
                    && matches!(t.item.kind.as_str(), "runeword" | "unique" | "set" | "rare" | "magic")
                    && t.rank >= 21.0));
        if supported {
            recipe_used = t.is_recipe && !same;
            raw_title.push(t.chosen.clone());
            if !t.subtitle.is_empty() && compact(&t.subtitle) != compact(&t.chosen) {
                raw_title.push(t.subtitle.clone());
            }
            let rt_set: BTreeSet<String> = raw_title.iter().map(|x| compact(x)).collect();
            let gap = fh * if !t.subtitle.is_empty() { 1.15 } else { 0.55 };
            prefix.retain(|r| r.center() > t.anchor_center + gap && !rt_set.contains(&compact(&r.text)));
            tones = t.tones;
        }
    }
    if raw_title.is_empty() {
        raw_title = prefix
            .iter()
            .filter(|r| !title_body(&r.text) && !is_range_annotation(&r.text))
            .take(3)
            .map(|r| r.text.clone())
            .collect();
        let rt_set: BTreeSet<&str> = raw_title.iter().map(String::as_str).collect();
        prefix.retain(|r| !rt_set.contains(r.text.as_str()) && !title_body(&r.text) && !is_range_annotation(&r.text));
        tones = chosen
            .iter()
            .filter(|r| !is_range_annotation(&r.text))
            .take(4)
            .map(|r| (r.text.clone(), r.tone.clone()))
            .collect();
    }

    let mut lines: Vec<String> = raw_title.clone();
    let mut line_reads: Vec<Option<Reading>> = vec![None; raw_title.len()];
    for r in prefix.into_iter().chain(tail) {
        lines.push(r.text.clone());
        line_reads.push(Some(r));
    }
    let mut result = dictionary.parse(&lines.join("\n"), Some(&tones), Some(raw_title.len()));
    rescue_stat_rows(
        &mut result,
        &mut lines,
        &line_reads,
        &tones,
        raw_title.len(),
        original,
        x_span,
        fh,
        dictionary,
        backend,
    )?;
    if recipe_used && result.kind == "runeword" && result.confidence == "높음" {
        result.confidence = "보통".to_string();
    }
    result.superior |= baseline.superior;
    result.ethereal |= baseline.ethereal;
    if old_known
        && result.confidence != "높음"
        && (baseline.kind.as_str(), compact(&baseline.ko)) != (result.kind.as_str(), compact(&result.ko))
        && raw_title.is_empty()
    {
        result = baseline.clone();
    }
    Ok(result)
}

static RESCUE_STAT_HINT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"감소|증가|%|[+−-]").unwrap());
const RESCUE_MAX_ROWS: usize = 6;

/// Item-option checks that matched a roll spec and landed inside its range.
fn in_range_checks(item: &Item) -> usize {
    item.option_checks
        .values()
        .filter(|c| matches!(c.status.as_str(), "variable" | "fixed"))
        .count()
}

/// True when `good` differs from `bad` by exactly one inserted, deleted or substituted digit
/// (signs ignored): `2` → `20`, `4` → `84`, `27` → `21`.
fn one_digit_edit(bad: i32, good: i32) -> bool {
    let a: Vec<char> = bad.unsigned_abs().to_string().chars().collect();
    let b: Vec<char> = good.unsigned_abs().to_string().chars().collect();
    if a == b {
        return false;
    }
    match a.len() as isize - b.len() as isize {
        0 => a.iter().zip(&b).filter(|(x, y)| x != y).count() == 1,
        1 | -1 => {
            let (long, short) = if a.len() > b.len() { (&a, &b) } else { (&b, &a) };
            (0..long.len()).any(|skip| {
                long.iter().enumerate().filter(|(i, _)| *i != skip).map(|(_, c)| c).eq(short.iter())
            })
        }
        _ => false,
    }
}

fn ambiguous_checks(item: &Item) -> usize {
    item.option_checks.values().filter(|c| c.status == "ambiguous").count()
}

fn same_line(a: &str, b: &str) -> bool {
    compact(&normalize_d2r_stat(a)) == compact(&normalize_d2r_stat(b))
}

/// Why a row is worth re-reading.
#[derive(Debug, Clone, PartialEq)]
enum Reread {
    /// Matched a roll spec but its number fell outside the range: a wrong digit.
    OutOfRange(String),
    /// Matched a roll spec but no number could be read.
    Unreadable(String),
    /// No number at all on a stat-looking row while the item still lacks a numeric spec.
    NoDigit,
}

/// A stat row worth re-reading: its number fell outside the identified item's roll range, or the
/// OCR dropped the number entirely (`피해 감소`, `적의 번개 저항-%`). Number-free rows are only
/// considered while some roll spec of the item is still unmatched, so a genuine wordy option such
/// as `빙결 지속시간 절반으로 감소` on a fully read item costs nothing.
fn needs_reread(line: &str, item: &Item, spec_missing: bool) -> Option<Reread> {
    for (key, c) in &item.option_checks {
        if c.raw == line || same_line(&c.raw, line) {
            match c.status.as_str() {
                "out_of_range" => return Some(Reread::OutOfRange(key.clone())),
                "unreadable" => return Some(Reread::Unreadable(key.clone())),
                _ => {}
            }
        }
    }
    let wordy = has_hangul(line)
        && !normalize_d2r_stat(line).chars().any(|c| c.is_ascii_digit())
        && RESCUE_STAT_HINT_RE.is_match(line)
        && !STAT_SKIP_RE.is_match(line)
        && !is_range_annotation(line);
    (spec_missing && wordy).then_some(Reread::NoDigit)
}

/// True when the identified item has a roll spec that no tooltip row matched yet.
fn has_unmatched_spec(item: &Item, dictionary: &Dictionary) -> bool {
    let Some(identity) = dictionary.game.identity_for(&item.kind, &item.ko, &item.en) else {
        return false;
    };
    dictionary
        .game
        .specs(&identity, "", item.sockets)
        .iter()
        .any(|s| !item.option_checks.contains_key(&s.key))
}

/// Single-line views of one row at several resample levels. PP-OCRv5 drops or keeps a D2R-font
/// digit ("+20%" → "+2%", "피해 9 감소" → "피해 감소") depending on scale, so a few blur levels give
/// the range check below something correct to pick from.
fn reread_views(image: &RgbImage, y0: u32, y1: u32, x_span: (u32, u32)) -> Vec<RgbImage> {
    let crop = crop_rgb(image, x_span.0, y0, x_span.1, y1);
    let bright = max_rgb_channel(&crop);
    let clean = suppress_dark_tooltip_bg(&bright).unwrap_or_else(|| autocontrast_luma(&bright, 0.4));
    let inv = invert_luma(&clean);
    let mut out = Vec::new();
    for (g, fill) in [(&inv, 255u8), (&clean, 0u8)] {
        // Absolute scales plus scales relative to a ~48 px rec line: neither set alone recovers
        // every dropped digit across small and 4K captures.
        let base = 48.0 / (g.height() as f64).max(1.0);
        let mut sizes: Vec<(u32, u32)> = Vec::new();
        let scales = [0.35f64, 0.5, 0.65, 0.8, 1.0]
            .into_iter()
            .chain([0.4f64, 0.5, 0.6, 0.7, 0.85, 1.0, 1.3].into_iter().map(|s| (base * s).min(4.0)));
        for k in scales {
            let nw = ((g.width() as f64) * k).round_ties_even().max(8.0) as u32;
            let nh = ((g.height() as f64) * k).round_ties_even().max(8.0) as u32;
            if sizes.contains(&(nw, nh)) {
                continue;
            }
            sizes.push((nw, nh));
            let resized = resize_luma(g, nw, nh, true);
            out.push(luma_to_rgb(&expand_border_luma(&resized, 6, fill)));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn rescue_stat_rows(
    result: &mut Item,
    lines: &mut [String],
    line_reads: &[Option<Reading>],
    tones: &IndexMap<String, String>,
    title_len: usize,
    original: &RgbImage,
    x_span: (u32, u32),
    fh: f64,
    dictionary: &Dictionary,
    backend: &PaddleOcrV5,
) -> Result<(), OcrError> {
    if result.option_checks.is_empty() || !matches!(result.confidence.as_str(), "높음" | "보통") {
        return Ok(());
    }
    let mut base_score = in_range_checks(result);
    let mut tried = 0usize;
    for idx in 0..lines.len() {
        let Some(read) = line_reads.get(idx).and_then(|r| r.as_ref()) else {
            continue;
        };
        if tried >= RESCUE_MAX_ROWS {
            break;
        }
        let spec_missing = has_unmatched_spec(result, dictionary);
        let Some(reason) = needs_reread(&lines[idx], result, spec_missing) else {
            continue;
        };
        tried += 1;
        // Tight crop around the row's own box: a taller band pulls in strokes of the
        // neighbouring rows, which is exactly what makes the recognizer skip the digit.
        let pad = ((fh * 0.12).round_ties_even() as i32).max(2);
        let y0 = (read.box_xy.1 - pad).max(0) as u32;
        let y1 = (read.box_xy.3 + pad).min(original.height() as i32).max(y0 as i32 + 1) as u32;
        let margin = fh.round_ties_even() as i32;
        let (bx0, bx1) = (read.box_xy.0, read.box_xy.2);
        let row_span = if bx1 - bx0 >= 8 {
            (
                (bx0 - margin).max(x_span.0 as i32) as u32,
                (bx1 + margin).min(x_span.1 as i32).max(bx0 + 1) as u32,
            )
        } else {
            x_span
        };
        let mut texts: Vec<String> = Vec::new();
        for view in reread_views(original, y0, y1, row_span) {
            for l in backend.scan(&view, true)? {
                let t = l.text.trim().to_string();
                if t.chars().any(|c| c.is_ascii_digit()) {
                    texts.push(t);
                }
            }
        }
        let expected_key = match &reason {
            Reread::OutOfRange(k) | Reread::Unreadable(k) => Some(k.as_str()),
            Reread::NoDigit => None,
        };
        // The wrong value the first pass read, if any: a replacement must be explainable as one
        // dropped, added or changed digit of it (the way PP-OCRv5 actually misreads this font).
        let misread = match &reason {
            Reread::OutOfRange(k) => result.option_checks.get(k).and_then(|c| c.observed),
            _ => None,
        };
        let digit_free = !normalize_d2r_stat(&lines[idx]).chars().any(|c| c.is_ascii_digit());
        let base_ambiguous = ambiguous_checks(result);
        // Tally re-readings by the in-range value they give this very row.
        let mut tally: IndexMap<String, (usize, String, Item)> = IndexMap::new();
        for t in &texts {
            let mut trial = lines.to_vec();
            trial[idx] = t.clone();
            let item = dictionary.parse(&trial.join("\n"), Some(tones), Some(title_len));
            if (item.kind.as_str(), compact(&item.ko)) != (result.kind.as_str(), compact(&result.ko)) {
                continue;
            }
            if in_range_checks(&item) <= base_score || ambiguous_checks(&item) > base_ambiguous {
                continue;
            }
            // The re-read row itself must now be a valid, in-range reading of the expected stat;
            // a gain elsewhere (e.g. a duplicate row losing its label) does not count.
            let Some((key, check)) = item.option_checks.iter().find(|(_, c)| {
                matches!(c.status.as_str(), "variable" | "fixed") && (c.raw == *t || same_line(&c.raw, t))
            }) else {
                continue;
            };
            if expected_key.is_some_and(|k| k != key) {
                continue;
            }
            if let (Some(bad), Some(good)) = (misread, check.value) {
                if !one_digit_edit(bad, good) {
                    continue;
                }
            }
            let sig = format!("{key}|{:?}", check.value);
            let e = tally.entry(sig).or_insert_with(|| (0, t.clone(), item.clone()));
            e.0 += 1;
        }
        let mut ranked: Vec<(usize, String, Item)> = tally.into_values().collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0));
        let Some((votes, text, item)) = ranked.first().cloned() else {
            continue;
        };
        // No tie between two in-range values. A single agreeing read is enough only when the first
        // pass saw no digit at all; a row that had a number needs a second agreeing re-read.
        let runner_up = ranked.get(1).map(|r| r.0).unwrap_or(0);
        let min_votes = if digit_free { 1 } else { 2 };
        // ...and carry at least 1/8 of all digit re-reads. PP-OCRv5 keeps repeating its misread on
        // this font (a real "+20%" came back as "+2%" 20 times and "+20%" 4 times of 24), so the
        // repeats are not evidence; a lone pair among 24 reads (8%) is too thin to trust.
        if votes <= runner_up || votes < min_votes || votes * 8 < texts.len() {
            continue;
        }
        lines[idx] = text;
        base_score = in_range_checks(&item);
        *result = item;
    }
    Ok(())
}

pub fn recognize_image(
    original: &RgbImage,
    langs: &[&str],
    dictionary: &Dictionary,
    backend: &PaddleOcrV5,
) -> Result<(Item, String), OcrError> {
    recognize_inner(original, langs, dictionary, backend, true)
}

fn recognize_inner(
    original: &RgbImage,
    langs: &[&str],
    dictionary: &Dictionary,
    backend: &PaddleOcrV5,
    allow_auto_roi: bool,
) -> Result<(Item, String), OcrError> {
    if langs.is_empty() {
        return Ok((
            dictionary.parse("", None, None),
            "OCR 언어를 선택하거나 직접 입력해 주세요.".to_string(),
        ));
    }
    let limit = 10000u32;
    let use_rows = langs.contains(&"ko");
    let has_en = langs.contains(&"en");

    let mut best: (f64, Item, usize) = (-1.0, dictionary.parse("", None, None), 0);
    let mut best_ko: (f64, Item, usize) = (-1.0, dictionary.parse("", None, None), 0);
    let mut passes: Vec<Vec<Reading>> = Vec::new();
    let mut variant_splits: Vec<Option<(RgbImage, Vec<(f64, f64, f64, f64)>)>> = Vec::new();

    for (index, variant_img) in ocr_variants(original, limit).into_iter().enumerate() {
        let (lines, top_splits) = backend.scan_with_top_splits(&variant_img)?;
        let img_size = (variant_img.width(), variant_img.height());
        if index == 0 && allow_auto_roi {
            if let Some((x0, y0, x1, y1)) = detect_fullscreen_tooltip_box(original, &lines, img_size) {
                let cropped = crop_rgb(original, x0, y0, x1, y1);
                let (c_item, c_info) = recognize_inner(&cropped, langs, dictionary, backend, false)?;
                if matches!(c_item.confidence.as_str(), "높음" | "보통") || c_item.options.len() >= 2 {
                    return Ok((c_item, c_info));
                }
            }
        }
        let ko_lines: Vec<OcrLine> = lines
            .iter()
            .filter(|l| has_hangul(&l.text) || parse_option(&l.text).is_some())
            .cloned()
            .collect();
        let active_lines = if use_rows && !has_en { &ko_lines } else { &lines };
        let (rank, parsed) = evaluate_lines(active_lines, original, img_size, dictionary);
        if use_rows {
            passes.push(to_readings(&ko_lines, original, img_size, index, true));
            if top_splits.is_empty() {
                variant_splits.push(None);
            } else {
                variant_splits.push(Some((variant_img, top_splits)));
            }
            let (kr, kp) = if !has_en {
                (rank, parsed.clone())
            } else {
                evaluate_lines(&ko_lines, original, img_size, dictionary)
            };
            if kr > best_ko.0 {
                best_ko = (kr, kp, index);
            }
        }
        if rank > best.0 {
            best = (rank, parsed, index);
        }
    }

    let mut last = best.1;
    let korean_evidence = passes
        .iter()
        .map(|ls| ls.iter().filter(|r| TWO_HANGUL_RE.is_match(&r.text)).count())
        .max()
        .unwrap_or(0);
    if !passes.is_empty() && (!has_en || korean_evidence >= 3) {
        last = fuse(
            original,
            &passes,
            &variant_splits,
            &best_ko.1,
            best_ko.2,
            dictionary,
            backend,
            limit,
        )?;
    }

    let info = if last.raw.trim().is_empty() {
        format!(
            "글자를 읽지 못했습니다. 이미지를 더 크게 캡처하거나 ‘상세 수정’에서 직접 입력해 주세요. {}",
            backend.label
        )
    } else {
        backend.label.to_string()
    };
    Ok((last, info))
}

#[cfg(test)]
mod rotw_tests {
    use super::*;

    #[test]
    fn rotw_stat_lines_vote_like_legacy_stats() {
        let sig = |t: &str| stat_reading(t).map(|(k, v, u)| format!("{k}|{v}|{u}"));
        assert_eq!(sig("'적의 번개 저항-9%").as_deref(), Some("pierce:번개|-9|%"));
        assert_eq!(sig("적 마법 저항 -6%").as_deref(), Some("pierce:마법|-6|%"));
        assert_eq!(sig("적 물리 피해 저항-5%").as_deref(), Some("pierce:물리피해|-5|%"));
        assert_eq!(sig("냉기 기술 피해 +5%").as_deref(), Some("mastery:냉기|5|%"));
        assert_eq!(sig("모든 능력치 +B").as_deref(), Some("all_stats|8|"));
        assert_eq!(sig("경험치획득량+3%").as_deref(), Some("exp|3|%"));
        // A dropped digit is not a reading.
        assert_eq!(sig("적의 번개 저항-%"), None);
    }

    fn dict() -> Dictionary {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let bundle = d2r_data::DataBundle::load_from_dir(root.join("data")).expect("load data");
        Dictionary::from_bundle(&bundle)
    }

    #[test]
    fn reread_targets_only_broken_stat_rows() {
        let d = dict();
        // Fully read uber jewel: a wordy number-free row must not trigger OCR re-reads.
        let jewel = "보호자의 서리\n주얼\n홈이 있는 아이템에 삽입 가능\n요구 레벨: 75\n\
            피격 시 1% 확률로 25 레벨 얼어붙은 갑옷 시전\n냉기 피해 10-30 추가\n적의 냉기 저항 -7%\n\
            냉기 기술 피해 +5%\n경험치 획득량 +3%\n괴물에게서 얻는 금화 30% 증가\n마법 아이템 발견 확률 31% 증가";
        let it = d.parse(jewel, None, None);
        assert_eq!(it.en, "Protector's Frost");
        assert!(!has_unmatched_spec(&it, &d), "checks: {:?}", it.option_checks.keys());
        assert_eq!(needs_reread("빙결 지속시간 절반으로 감소", &it, has_unmatched_spec(&it, &d)), None);

        // Renewed sunder with a dropped digit and a wrong digit.
        let sunder = "새로워진 추위의 파열\n거대 부적\n소지품에 보관 시 보너스 획득\n요구 레벨: 75\n\
            괴물의 냉기 면역이 파괴됨\n타격 회복 속도 +2%\n적의 냉기 저항 -6%\n마나 +74\n냉기 저항 -70%\n\
            피해 감소\n마법 아이템 발견 확률 19% 증가";
        let it = d.parse(sunder, None, None);
        assert_eq!(it.en, "Renewed Cold Rupture");
        let missing = has_unmatched_spec(&it, &d);
        assert!(missing);
        assert_eq!(needs_reread("피해 감소", &it, missing), Some(Reread::Unreadable("flat_dr".to_string())));
        assert_eq!(needs_reread("적의 냉기 저항-%", &it, missing), Some(Reread::NoDigit));
        assert_eq!(
            needs_reread("타격 회복 속도 +2%", &it, missing),
            Some(Reread::OutOfRange("fhr".to_string()))
        );
        assert_eq!(needs_reread("마나 +74", &it, missing), None);
    }

    #[test]
    fn rescue_value_must_be_one_digit_from_misread() {
        assert!(one_digit_edit(2, 20)); // dropped trailing 0
        assert!(one_digit_edit(-4, -84)); // dropped leading 8
        assert!(one_digit_edit(27, 21)); // one changed digit
        assert!(one_digit_edit(120, 12));
        assert!(!one_digit_edit(2, 17)); // unrelated in-range misread
        assert!(!one_digit_edit(2, 2));
        assert!(!one_digit_edit(5, 150));
    }
}
