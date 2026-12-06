//! Item, Listing, Dictionary (`find`, `parse`, `terms`), and option-line parsing (ports `model.py`).

use crate::game_data::{GameData, OptionCheck, is_named_kind};
use crate::text::{
    NUM_RE, compact, difflib_ratio, fmt_g, has_hangul, is_range_annotation, normalize_d2r_stat,
    normalized, option_display_label, option_key, strip_title_badges,
};
use d2r_data::DataBundle;
use fancy_regex::Regex as FancyRegex;
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

pub const KINDS: &[&str] = &[
    "unique", "set", "runeword", "rune", "base", "charm", "jewel", "rare", "magic", "other",
];

static CHARM_SUFFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(작은\s*부적|큰\s*부적|거대\s*부적)\W*$").unwrap());
static GEAR_HEADER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[\W\d]*(?:(?:[1-6]\s*(?:홈|소켓)|ethereal|superior|에테리얼|고급)\W+)+").unwrap());
static PREFIX_TAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*[\[(]\s*(고급|무형|에테리얼)\s*[\])]\s*").unwrap());
static FILTER_SUFFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\s*\d{2,}[^\]]*").unwrap());
static RUNE_END_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"룬\W*$").unwrap());
static RUNE_LEAD_NUM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*[\[(]?\s*\d{1,2}\s*[\])]?[\s.:\-]*").unwrap());
static TITLE_BODY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"삽입\s*가능|홈이\s*있는\s*아이템|소지품에\s*보관|보너스\s*획득|클릭|길게\s*눌러|\b(?:shift|ctrl|alt|insert into|keep in inventory)\b|(?:비교|판매|구매)\s*(?:가격|비용)|(?:계열|공격)\s*-?\s*(?:매우\s*)?(?:느린|빠른|보통)|수리\s*불가|(?:요구|필요)\s*(?:레벨|힘|민첩)|^(?:\W)*(?:방어력|내구도|양손 피해|한손 피해|막기 확률)(?:\W|$)|(?:전용|미확인)\W*$").unwrap()
});
static PARSE_OPT_SKIP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)홈이\s*있는\s*아이템|왼쪽\s*클릭|길게\s*눌러|^\s*\(?(?:고급|superior)\b").unwrap());
static PCT_FIX_1: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<=\d)[Øø](?=\s*0\s*/\s*0)").unwrap());
static PCT_FIX_2: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<=\d)\s*0\s*/\s*0(?=\s*(?:$|증가|감소))").unwrap());
static SOCK_BAD_OCR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"호\s*이음\s*\(").unwrap());
static SOCK_COUNT_RE: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?:홈\s*(?:있음)?|소켓|호\s*이음)\s*[:\[(]?\s*([1-6])\s*[\])]?(?!\d)").unwrap());
static HAS_LETTER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\W\d_]").unwrap());
static GEAR_STATS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:양손\s*피해|한손\s*피해|내구도|홈\s*있음)").unwrap());
static SUNDER_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"면역[이을]?\s*파").unwrap());
static RUNE_FORMULA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^['‘’"]?[가-힣]{4,14}['‘’"]?$"#).unwrap());
static SOCK3_LINE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)홈\s*있음\W*3\W*$").unwrap());
static OCULUS_SOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"원소술사.{0,5}레벨3").unwrap());
static RARE_HANGUL_NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[가-힣\s]{3,16}$").unwrap());
static RUNE_SPACE_END_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"룬\s*$").unwrap());
static INSERT_SOCKET_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"홈이\s*있는\s*아이템에\s*삽입").unwrap());
static TRAILING_NON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\W+$").unwrap());
static SUB_NON_BASE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)룬|Rune|고유|Unique").unwrap());
static ETHEREAL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bethereal\b|에테리얼|무[형명]\s*\(\s*수리").unwrap());
static SUPERIOR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bsuperior\b|(?:^|\n)[\W\d]*고급\W").unwrap());
static LOW_OCR_CONF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"AII Skills|Required LeveI|Magic ltems|\d0/0\s*(?:$|\n)").unwrap());
static KEY_SLUG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w]+").unwrap());

pub fn header_candidates(line: &str) -> Vec<String> {
    let badgeless = strip_title_badges(line);
    let nfkc: String = line.nfkc().collect();
    let translated: String = nfkc
        .chars()
        .map(|c| match c {
            '〔' | '【' => '[',
            '〕' | '】' => ']',
            '〈' => '(',
            '〉' => ')',
            _ => c,
        })
        .collect();
    let text = translated.trim();
    let text = PREFIX_TAG_RE.replace(text, "");
    let text = GEAR_HEADER_RE.replace(&text, "").into_owned();
    let mut out = Vec::new();
    if !badgeless.is_empty() {
        let bnfkc: String = badgeless.nfkc().collect();
        let bclean = PREFIX_TAG_RE.replace(bnfkc.trim(), "");
        let bclean = GEAR_HEADER_RE.replace(&bclean, "").trim().to_string();
        if !bclean.is_empty() {
            out.push(bclean);
        }
    }
    if !text.is_empty() && !out.contains(&text) {
        out.push(text.clone());
    }
    if let Some(m) = FILTER_SUFFIX_RE.find(&text) {
        let trimmed = text[..m.start()].trim().to_string();
        if !trimmed.is_empty() && !out.contains(&trimmed) {
            out.push(trimmed);
        }
    }
    if RUNE_END_RE.is_match(&text) {
        let stripped = RUNE_LEAD_NUM_RE.replace(&text, "").into_owned();
        if !stripped.is_empty() && !out.contains(&stripped) {
            out.push(stripped);
        }
    }
    if out.is_empty() {
        out.push(text);
    }
    out
}

/// A title line holding only the "Renewed"/"Latent" sunder prefix (the name wrapped to the next line).
fn is_wrapped_title_prefix(line: &str) -> bool {
    let c = compact(line).to_lowercase();
    matches!(c.as_str(), "새로워진" | "잠복하는" | "renewed" | "latent")
}

pub fn title_body(line: &str) -> bool {
    let text = normalized(line);
    TITLE_BODY_RE.is_match(&text)
}

pub fn parse_option(text: &str) -> Option<[String; 3]> {
    if is_range_annotation(text) {
        return None;
    }
    let mut text: String = normalize_d2r_stat(text).nfkc().collect::<String>().replace('−', "-");
    if PARSE_OPT_SKIP_RE.is_match(&text) {
        return None;
    }
    let mut key = option_key(&text);
    if key != "durability" {
        text = PCT_FIX_1.replace_all(&text, "0").into_owned();
        text = PCT_FIX_2.replace_all(&text, "%").into_owned();
        key = option_key(&text);
    }
    if key == "sockets" || SOCK_BAD_OCR_RE.is_match(&text) {
        if let Ok(Some(caps)) = SOCK_COUNT_RE.captures(&text) {
            if let Some(m1) = caps.get(1) {
                return Some(["소켓".to_string(), m1.as_str().to_string(), String::new()]);
            }
        }
    }
    let matches: Vec<(String, String)> = NUM_RE
        .captures_iter(&text)
        .filter_map(|c| c.ok())
        .filter_map(|c| {
            let num = c.get(1)?.as_str().to_string();
            let pct = c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
            Some((num, pct))
        })
        .collect();
    let picked = matches
        .iter()
        .find(|(_, pct)| !pct.is_empty() && key != "def")
        .or_else(|| matches.first());
    let (raw_num, pct) = picked?;
    if !HAS_LETTER_RE.is_match(&text) {
        return None;
    }
    let clean_num: String = raw_num
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    let val: f64 = clean_num.parse().ok()?;
    let label = option_display_label(&key)
        .map(str::to_string)
        .unwrap_or_else(|| text.trim().to_string());
    Some([label, fmt_g(val), pct.clone()])
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub ko: String,
    #[serde(default)]
    pub en: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub sockets: i32,
    #[serde(default)]
    pub ethereal: bool,
    #[serde(default)]
    pub options: Vec<[String; 3]>,
    #[serde(default)]
    pub raw: String,
    #[serde(default = "default_conf")]
    pub confidence: String,
    #[serde(default)]
    pub tier: String,
    #[serde(default)]
    pub quantity: Option<i32>,
    #[serde(default)]
    pub superior: bool,
    #[serde(default)]
    pub level: Option<i32>,
    #[serde(default)]
    pub durability: String,
    #[serde(default)]
    pub option_checks: IndexMap<String, OptionCheck>,
    #[serde(default)]
    pub annotations: Vec<serde_json::Value>,
    #[serde(default)]
    pub roll_state: IndexMap<String, serde_json::Value>,
}

fn default_kind() -> String {
    "other".to_string()
}

fn default_conf() -> String {
    "미확인".to_string()
}

impl Default for Item {
    fn default() -> Self {
        Self {
            ko: String::new(),
            en: String::new(),
            kind: default_kind(),
            base: String::new(),
            sockets: 0,
            ethereal: false,
            options: Vec::new(),
            raw: String::new(),
            confidence: default_conf(),
            tier: String::new(),
            quantity: None,
            superior: false,
            level: None,
            durability: String::new(),
            option_checks: IndexMap::new(),
            annotations: Vec::new(),
            roll_state: IndexMap::new(),
        }
    }
}

impl Item {
    pub fn key(&self) -> String {
        let target = if !self.en.is_empty() { &self.en } else { &self.ko };
        let norm = normalized(target);
        let slug = KEY_SLUG_RE.replace_all(&norm, "_");
        format!("{}:{}", self.kind, slug.trim_matches('_'))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default = "default_site")]
    pub site: String,
    #[serde(default = "default_unknown")]
    pub side: String,
    #[serde(default = "default_unknown")]
    pub season: String,
    #[serde(default = "default_unknown")]
    pub mode: String,
    #[serde(default = "default_unknown")]
    pub platform: String,
    #[serde(default)]
    pub price_raw: String,
    #[serde(default = "default_unknown")]
    pub currency: String,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub posted: String,
    #[serde(default)]
    pub observed: String,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub options: IndexMap<String, serde_json::Value>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub season_src: String,
    #[serde(default)]
    pub mode_src: String,
    #[serde(default)]
    pub edition: String,
    #[serde(default)]
    pub quantity: Option<i32>,
    #[serde(default)]
    pub updated: String,
    #[serde(default)]
    pub base: String,
    #[serde(default)]
    pub rarity: String,
    #[serde(default)]
    pub match_note: String,
}

fn default_site() -> String {
    "chaoscube".to_string()
}

fn default_unknown() -> String {
    "unknown".to_string()
}

impl Default for Listing {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            url: String::new(),
            site: default_site(),
            side: default_unknown(),
            season: default_unknown(),
            mode: default_unknown(),
            platform: default_unknown(),
            price_raw: String::new(),
            currency: default_unknown(),
            price: None,
            posted: String::new(),
            observed: String::new(),
            completed: false,
            names: Vec::new(),
            options: IndexMap::new(),
            kind: String::new(),
            season_src: String::new(),
            mode_src: String::new(),
            edition: String::new(),
            quantity: None,
            updated: String::new(),
            base: String::new(),
            rarity: String::new(),
            match_note: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictEntry {
    pub kind: String,
    pub ko: String,
    pub en: String,
    pub aliases: Vec<String>,
    pub tier: String,
}

#[derive(Debug, Clone)]
pub struct Dictionary {
    pub game: GameData,
    pub entries: Vec<DictEntry>,
    pub index: IndexMap<String, Vec<DictEntry>>,
    pub fuzzy_index: IndexMap<String, Vec<DictEntry>>,
    pub game_exact: IndexMap<String, Vec<DictEntry>>,
}

impl Dictionary {
    pub fn from_bundle(bundle: &DataBundle) -> Self {
        let game = GameData::from_file(bundle.game_dictionary.clone());
        let mut entries: Vec<DictEntry> = Vec::new();
        for r in &bundle.items_csv {
            if KINDS.contains(&r.kind.as_str()) && !r.ko.is_empty() && !r.en.is_empty() {
                let aliases: Vec<String> = r.aliases.split('|').map(str::to_string).collect();
                entries.push(DictEntry {
                    kind: r.kind.clone(),
                    ko: r.ko.clone(),
                    en: r.en.clone(),
                    aliases,
                    tier: r.tier.clone(),
                });
            }
        }
        for (e, k) in crate::market::RUNE_NAMES {
            entries.push(DictEntry {
                kind: "rune".to_string(),
                ko: format!("{k} 룬"),
                en: format!("{e} Rune"),
                aliases: vec![k.to_string(), e.to_string(), format!("{k}룬")],
                tier: String::new(),
            });
        }

        let mut index: IndexMap<String, Vec<DictEntry>> = IndexMap::new();
        for row in &entries {
            let mut names = vec![row.ko.as_str(), row.en.as_str()];
            for a in &row.aliases {
                names.push(a.as_str());
            }
            for name in names {
                let c = compact(name);
                if !c.is_empty() {
                    let list = index.entry(c).or_default();
                    if !list.contains(row) {
                        list.push(row.clone());
                    }
                }
            }
        }

        let mut fuzzy_index: IndexMap<String, Vec<DictEntry>> = IndexMap::new();
        for (k, v) in &index {
            if v.len() == 1 && (k == &compact(&v[0].ko) || k == &compact(&v[0].en)) {
                fuzzy_index.insert(k.clone(), v.clone());
            }
        }

        let mut existing: IndexMap<(String, String), DictEntry> = IndexMap::new();
        for r in &entries {
            existing.insert((r.kind.clone(), compact(&r.en)), r.clone());
        }

        let mut game_exact: IndexMap<String, Vec<DictEntry>> = IndexMap::new();
        for (kind, ko, en) in game.named.keys() {
            let row = existing
                .get(&(kind.clone(), compact(en)))
                .cloned()
                .unwrap_or_else(|| DictEntry {
                    kind: kind.clone(),
                    ko: ko.clone(),
                    en: en.clone(),
                    aliases: Vec::new(),
                    tier: String::new(),
                });
            for txt in [ko.as_str(), en.as_str()] {
                let list = game_exact.entry(compact(txt)).or_default();
                if !list.contains(&row) {
                    list.push(row.clone());
                }
            }
        }
        for b in game.all_bases.values() {
            let row = existing
                .get(&(b.0.clone(), compact(&b.2)))
                .cloned()
                .unwrap_or_else(|| DictEntry {
                    kind: b.0.clone(),
                    ko: b.1.clone(),
                    en: b.2.clone(),
                    aliases: b.3.clone(),
                    tier: b.4.clone(),
                });
            let mut txts = vec![b.1.as_str(), b.2.as_str()];
            for a in &b.3 {
                txts.push(a.as_str());
            }
            for txt in txts {
                let list = game_exact.entry(compact(txt)).or_default();
                if !list.contains(&row) {
                    list.push(row.clone());
                }
            }
        }

        Self {
            game,
            entries,
            index,
            fuzzy_index,
            game_exact,
        }
    }

    pub fn find(
        &self,
        text: &str,
        fuzzy: bool,
        kind: Option<&str>,
        expanded: bool,
    ) -> (Vec<DictEntry>, &'static str) {
        let key = compact(text);
        let mut rows = self.index.get(&key).cloned().unwrap_or_default();
        if expanded && (rows.is_empty() || kind.is_some_and(|k| rows.iter().all(|r| r.kind != k))) {
            if let Some(ge) = self.game_exact.get(&key) {
                rows = ge.clone();
            }
        }
        if let Some(k) = kind {
            let filtered: Vec<DictEntry> = rows.iter().filter(|r| r.kind == k).cloned().collect();
            if !filtered.is_empty() {
                rows = filtered;
            }
        }
        if !rows.is_empty() {
            let quality = if rows.len() == 1 { "높음" } else { "낮음" };
            return (rows, quality);
        }
        let key_len = key.chars().count();
        if fuzzy && key_len >= 4 {
            let val: String = key.nfd().collect();
            let mut scored: IndexMap<(String, String, String), f64> = IndexMap::new();
            for (fkey, frows) in &self.fuzzy_index {
                let row = &frows[0];
                let fk_len = fkey.chars().count();
                if kind.is_some_and(|k| row.kind != k)
                    || fk_len.abs_diff(key_len) > 1.max(key_len / 5)
                {
                    continue;
                }
                let fk_nfd: String = fkey.nfd().collect();
                let sc = difflib_ratio(&key, fkey).max(difflib_ratio(&val, &fk_nfd));
                if sc >= 0.83 {
                    let ident = (row.kind.clone(), row.ko.clone(), row.en.clone());
                    let e = scored.entry(ident).or_insert(0.0);
                    if sc > *e {
                        *e = sc;
                    }
                }
            }
            let mut ranked: Vec<(f64, (String, String, String))> =
                scored.into_iter().map(|(id, sc)| (sc, id)).collect();
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            if let Some(last) = ranked.last() {
                let ok = ranked.len() == 1 || (last.0 - ranked[ranked.len() - 2].0 >= 0.055);
                if ok {
                    let ident = &last.1;
                    if let Some(found) = self
                        .entries
                        .iter()
                        .find(|r| r.kind == ident.0 && r.ko == ident.1 && r.en == ident.2)
                    {
                        return (vec![found.clone()], "보통");
                    }
                }
            }
        }
        (Vec::new(), "낮음")
    }

    pub fn parse(
        &self,
        raw: &str,
        title_tones: Option<&IndexMap<String, String>>,
        title_limit: Option<usize>,
    ) -> Item {
        let mut lines: Vec<String> = raw
            .lines()
            .map(|s| s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '"' | '\r')).to_string())
            .filter(|s| !s.is_empty())
            .collect();
        // A wrapped title such as "새로워진" / "추위의 파열" must not resolve to the plain name on the
        // second line: glue a bare RotW sunder prefix to the following line.
        let merged_tones: IndexMap<String, String>;
        let mut title_tones = title_tones;
        let mut title_limit = title_limit;
        if let Some(i) = (0..lines.len().min(3)).find(|&i| i + 1 < lines.len() && is_wrapped_title_prefix(&lines[i])) {
            let (first, second) = (lines[i].clone(), lines.remove(i + 1));
            lines[i] = format!("{first} {second}");
            if let Some(tones) = title_tones {
                let mut m = tones.clone();
                if let Some(tone) = tones.get(&second).or_else(|| tones.get(&first)) {
                    m.insert(lines[i].clone(), tone.clone());
                }
                merged_tones = m;
                title_tones = Some(&merged_tones);
            }
            title_limit = title_limit.map(|l| if i + 1 < l { l - 1 } else { l });
        }
        let mut result = Item {
            raw: raw.to_string(),
            ..Item::default()
        };
        if lines.is_empty() {
            return result;
        }
        let headers: &[String] = match title_limit {
            None => &lines,
            Some(lim) => &lines[..lim.min(lines.len())],
        };
        let lookup = |line: &str, fuzzy: bool, kind: Option<&str>| -> (Vec<DictEntry>, &'static str) {
            for cand in header_candidates(line) {
                let (rows, quality) = self.find(&cand, fuzzy, kind, false);
                if !rows.is_empty() && kind.is_none_or(|k| rows[0].kind == k) {
                    return (rows, quality);
                }
            }
            (Vec::new(), "낮음")
        };

        let gear_stats = GEAR_STATS_RE.is_match(raw);
        let mut hits: Vec<(usize, Vec<DictEntry>, &'static str)> = Vec::new();
        for (i, line) in headers.iter().take(10).enumerate() {
            if is_range_annotation(line) {
                continue;
            }
            let (rows, quality) = lookup(line, false, None);
            if rows.is_empty() {
                continue;
            }
            let clen = compact(line).chars().count();
            if rows[0].kind == "rune" && (gear_stats || i > 2 || (clen <= 3 && i > 0)) {
                continue;
            }
            if i > 0
                && clen <= 3
                && rows.len() == 1
                && compact(line) != compact(&rows[0].ko)
                && compact(line) != compact(&rows[0].en)
            {
                continue;
            }
            hits.push((i, rows, quality));
        }

        let mut hit = hits.first().cloned();
        if let Some(ref h) = hit {
            if h.1.len() > 1 || h.1[0].kind == "base" {
                if let Some(better) = hits.iter().find(|p| {
                    p.0 > h.0
                        && p.0 <= h.0 + 2
                        && p.1.len() == 1
                        && is_named_kind(&p.1[0].kind)
                }) {
                    hit = Some(better.clone());
                }
            }
        }
        if let Some(h) = hit.clone() {
            if h.1.len() == 1 && matches!(h.1[0].kind.as_str(), "base" | "charm") && h.0 > 0 && h.0 <= 2 {
                let previous = &lines[h.0 - 1];
                let mut cur = h;
                if SUNDER_RE.is_match(raw) && cur.1[0].kind == "charm" {
                    let (rows, conf) = lookup(previous, true, Some("unique"));
                    if !rows.is_empty() {
                        cur = (cur.0 - 1, rows, conf);
                    }
                } else if cur.1[0].kind == "base"
                    && cur.0 + 1 < lines.len()
                    && RUNE_FORMULA_RE.is_match(&lines[cur.0 + 1])
                {
                    let (mut rows, mut conf) = lookup(previous, true, Some("runeword"));
                    if rows.is_empty()
                        && compact(&lines[cur.0 + 1]) == "자아이드베르"
                        && raw.contains("순간이동")
                        && SOCK3_LINE_RE.is_match(raw)
                    {
                        let (er, _) = self.find("Enigma", false, Some("runeword"), true);
                        rows = er;
                        conf = "보통";
                    }
                    if !rows.is_empty() {
                        cur = (cur.0 - 1, rows, conf);
                    }
                }
                if cur.1[0].kind == "base" && cur.0 == 1 {
                    let (rows, conf) = lookup(previous, true, Some("set"));
                    if !rows.is_empty() {
                        cur = (0, rows, conf);
                    }
                }
                hit = Some(cur);
            }
        }
        if hit.is_none() {
            let mut non_annot = 0usize;
            for (i, line) in headers.iter().take(8).enumerate() {
                if is_range_annotation(line) {
                    continue;
                }
                if non_annot >= 4 {
                    break;
                }
                non_annot += 1;
                let (rows, conf) = lookup(line, true, None);
                let clen = compact(line).chars().count();
                if !rows.is_empty()
                    && !(gear_stats && rows[0].kind == "rune")
                    && !(i > 0
                        && clen <= 3
                        && rows.len() == 1
                        && compact(line) != compact(&rows[0].ko)
                        && compact(line) != compact(&rows[0].en))
                    && header_candidates(line).iter().any(|c| parse_option(c).is_none())
                {
                    hit = Some((i, rows, conf));
                    break;
                }
            }
        }
        if (hit.is_none() || hit.as_ref().is_some_and(|h| h.1[0].kind == "base"))
            && lines.iter().take(3).any(|l| compact(l) == "스월링크리스탈")
        {
            let body = compact(raw);
            if OCULUS_SOR_RE.is_match(&body)
                && body.contains("모든저항20")
                && body.contains("마법아이템발견확률50")
            {
                let (rows, _) = self.find("The Oculus", false, None, true);
                if !rows.is_empty() {
                    hit = Some((0, rows, "보통"));
                }
            }
        }

        let mut game_title = self.game.title(&lines, title_tones, title_limit);
        if title_limit.is_some() && game_title.is_none() && hit.is_none() && !title_body(&lines[0]) {
            for txt in header_candidates(&lines[0]) {
                let (rows, quality) = self.find(&txt, false, Some("base"), true);
                if rows.len() == 1 && rows[0].kind == "base" {
                    hit = Some((0, rows, quality));
                    break;
                }
            }
        }
        if game_title.is_none()
            && lines.len() >= 2
            && (hit.is_none()
                || hit
                    .as_ref()
                    .is_some_and(|h| h.1.len() == 1 && h.1[0].kind == "base" && h.0 == 1))
        {
            if let Some(bcode) = self.game.base_code(&lines[1], false) {
                let prev = lines[0].trim();
                let is_base_kind = self
                    .game
                    .all_bases
                    .get(&bcode)
                    .is_some_and(|b| b.0 == "base");
                if is_base_kind
                    && RARE_HANGUL_NAME_RE.is_match(prev)
                    && !title_body(prev)
                    && parse_option(prev).is_none()
                    && !RUNE_SPACE_END_RE.is_match(prev)
                    && self.find(prev, false, None, true).0.is_empty()
                {
                    let stat_lines = lines[2..]
                        .iter()
                        .filter(|ln| {
                            parse_option(ln).is_some_and(|po| {
                                !matches!(
                                    option_key(&po[0]).as_str(),
                                    "def" | "durability" | "level" | "sockets" | "qty"
                                )
                            })
                        })
                        .count();
                    if stat_lines >= 2 {
                        game_title = Some((
                            0,
                            "rare".to_string(),
                            prev.to_string(),
                            String::new(),
                            Some(bcode),
                            "보통".to_string(),
                        ));
                    }
                }
            }
        }

        let idx: isize;
        let mut base_code: Option<String> = None;
        if let Some((gi, kind, ko, en, gb, conf)) = game_title {
            idx = gi as isize;
            result.ko = ko;
            result.en = en;
            result.kind = kind.clone();
            result.confidence = conf;
            base_code = gb;
            if kind == "runeword" && gi + 1 < lines.len() {
                base_code = lines[gi + 1..]
                    .iter()
                    .take(4)
                    .find(|l| !is_range_annotation(l))
                    .and_then(|l| self.game.base_code(l, false));
            }
        } else if let Some((hi, rows, conf)) = hit {
            idx = hi as isize;
            result.confidence = conf.to_string();
            let first = &rows[0];
            result.tier = first.tier.clone();
            if rows.len() > 1 {
                if has_hangul(&lines[hi]) {
                    result.ko = lines[hi].clone();
                } else {
                    result.en = lines[hi].clone();
                }
            } else {
                result.ko = first.ko.clone();
                result.en = first.en.clone();
                result.kind = first.kind.clone();
            }
        } else {
            let found_idx = headers
                .iter()
                .enumerate()
                .find(|(_, s)| {
                    if is_range_annotation(s) || title_body(s) {
                        return false;
                    }
                    let clean = strip_title_badges(s);
                    let probe = if clean.is_empty() { s.as_str() } else { clean.as_str() };
                    parse_option(probe).is_none() && probe.chars().count() > 1
                })
                .map(|(i, _)| i as isize)
                .unwrap_or(if title_limit.is_some() { -1 } else { 0 });
            idx = found_idx;
            let name = if idx >= 0 && !title_body(&lines[idx as usize]) {
                let raw_name = &lines[idx as usize];
                let clean = strip_title_badges(raw_name);
                if clean.is_empty() { raw_name.clone() } else { clean }
            } else {
                String::new()
            };
            if has_hangul(&name) {
                result.ko = name.clone();
                let ui = idx as usize;
                if idx <= 1
                    && lines
                        .get(ui + 1..(ui + 3).min(lines.len()))
                        .is_some_and(|sl| sl.iter().any(|l| INSERT_SOCKET_RE.is_match(l)))
                {
                    result.kind = "jewel".to_string();
                } else if let Some(caps) = CHARM_SUFFIX_RE.captures(&name) {
                    if let Some(m1) = caps.get(1) {
                        let (rows, _) = lookup(m1.as_str(), false, Some("charm"));
                        if !rows.is_empty() {
                            result.kind = rows[0].kind.clone();
                            result.en = rows[0].en.clone();
                            result.ko = TRAILING_NON_WORD_RE.replace(&name, "").into_owned();
                        }
                    }
                } else if ui + 1 < lines.len()
                    && matches!(compact(&lines[ui + 1]).as_str(), "주얼" | "쥬얼" | "jewel")
                {
                    result.kind = "jewel".to_string();
                } else if title_tones
                    .and_then(|t| t.get(&name))
                    .is_some_and(|v| v == "yellow")
                    && idx <= 1
                    && ui + 1 < lines.len()
                    && parse_option(&lines[ui + 1]).is_none()
                {
                    result.kind = "rare".to_string();
                    if lines[ui + 1..].iter().any(|l| l.contains("홈이 있는 아이템에 삽입"))
                        && lines[ui + 1..]
                            .iter()
                            .filter_map(|l| parse_option(l))
                            .any(|r| option_key(&r[0]) == "ed")
                    {
                        result.kind = "jewel".to_string();
                    }
                }
            } else {
                result.en = name;
            }
            result.confidence = "낮음".to_string();
        }

        if let Some(ref bc) = base_code {
            if let Some(b) = self.game.all_bases.get(bc) {
                result.tier = b.4.clone();
                if is_named_kind(&result.kind) || matches!(result.kind.as_str(), "rare" | "magic") {
                    result.base = format!("{} / {}", b.1, b.2);
                }
            }
        }
        for (hi, rows, _) in &hits {
            if !result.base.is_empty() {
                break;
            }
            if *hi as isize != idx && rows[0].kind == "base" {
                result.base = format!("{} / {}", rows[0].ko, rows[0].en);
                result.tier = rows[0].tier.clone();
                break;
            }
        }
        if result.base.is_empty()
            && is_named_kind(&result.kind)
            && idx >= 0
            && (idx as usize) + 1 < lines.len()
        {
            if let Some(sub) = lines[(idx as usize) + 1..]
                .iter()
                .take(4)
                .find(|l| !is_range_annotation(l))
            {
                if parse_option(sub).is_none() && !SUB_NON_BASE_RE.is_match(sub) {
                    result.base = sub.clone();
                }
            }
        }
        result.ethereal = ETHEREAL_RE.is_match(raw);
        result.superior = SUPERIOR_RE.is_match(raw);

        let mut parsed: IndexMap<usize, [String; 3]> = IndexMap::new();
        for (i, s) in lines.iter().enumerate() {
            if i as isize == idx {
                continue;
            }
            if let Some(ref bc) = base_code {
                if idx >= 0
                    && i > idx as usize
                    && i <= (idx as usize) + 4
                    && self.game.base_code(s, false).as_deref() == Some(bc.as_str())
                {
                    continue;
                }
            }
            if let Some(row) = parse_option(s) {
                parsed.insert(i, row);
            }
        }

        let sockets = parsed
            .values()
            .filter(|r| option_key(&r[0]) == "sockets")
            .filter_map(|r| r[1].parse::<f64>().ok().map(|v| v as i32))
            .max()
            .unwrap_or(0);

        if let Some(identity) = self.game.identity_for(&result.kind, &result.ko, &result.en) {
            let resolved_bc = base_code.clone().or_else(|| {
                let first_part = result.base.split('/').next().unwrap_or("").trim();
                self.game.base_code(first_part, false)
            });
            let (corrected, checks) = self.game.options(
                &lines,
                &identity,
                resolved_bc.as_deref().unwrap_or(""),
                sockets,
            );
            result.option_checks = checks;
            for (i, val_opt) in corrected {
                if i as isize == idx {
                    continue;
                }
                match val_opt {
                    None => {
                        parsed.shift_remove(&i);
                    }
                    Some((key, n, unit)) => {
                        let label = option_display_label(&key)
                            .map(str::to_string)
                            .or_else(|| result.option_checks.get(&key).map(|c| c.label.clone()))
                            .unwrap_or(key);
                        parsed.insert(i, [label, n.to_string(), unit]);
                    }
                }
            }
        } else if matches!(result.kind.as_str(), "magic" | "base" | "rare") {
            // Not a named item: grade its lines against the roll table (magic affixes, automods,
            // staff mods). Only the checks are kept; the parsed rows stay as read.
            let code = base_code
                .clone()
                .or_else(|| self.game.base_code(result.base.split('/').next().unwrap_or("").trim(), false))
                .or_else(|| if result.kind == "base" { self.game.base_code(&result.ko, false) } else { None });
            if let Some(code) = code {
                let spec = self.game.loose_specs(&result.kind, &result.ko, &code);
                let (_, checks) = self.game.options_with(&lines, &spec);
                result.option_checks = checks;
            }
        }

        for (i, line) in lines.iter().enumerate() {
            if i as isize == idx {
                continue;
            }
            if let Some(row) = parsed.get(&i) {
                let key = option_key(&row[0]);
                let value = row[1].parse::<f64>().unwrap_or(0.0) as i32;
                result.options.push(row.clone());
                if key == "sockets" && (0..=6).contains(&value) {
                    result.sockets = value;
                }
                if key == "qty" && value > 0 {
                    result.quantity = Some(value);
                }
                if key == "level" {
                    result.level = Some(value);
                }
                if key == "durability" {
                    result.durability = line.clone();
                }
            }
        }

        if result.confidence == "높음" && LOW_OCR_CONF_RE.is_match(raw) {
            result.confidence = "보통".to_string();
        }
        if result.kind == "rune" && result.quantity.is_none() {
            result.quantity = Some(1);
        }
        result
    }

    pub fn terms(&self, item: &Item) -> Vec<String> {
        let mut set: BTreeSet<String> = BTreeSet::new();
        if !item.ko.is_empty() {
            set.insert(item.ko.clone());
        }
        if !item.en.is_empty() {
            set.insert(item.en.clone());
        }
        let initial: Vec<String> = set.iter().cloned().collect();
        for name in initial {
            let (cands, _) = self.find(&name, false, Some(&item.kind), true);
            if cands.len() == 1 && cands[0].kind == item.kind {
                let c = &cands[0];
                for s in [&c.ko, &c.en]
                    .into_iter()
                    .chain(c.aliases.iter())
                {
                    if compact(s).chars().count() >= 2 {
                        set.insert(s.clone());
                    }
                }
            }
        }
        if matches!(item.kind.as_str(), "rare" | "magic" | "jewel" | "charm" | "other")
            && !item.base.is_empty()
        {
            let parts: Vec<&str> = item
                .base
                .split('/')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            for p in &parts {
                set.insert((*p).to_string());
            }
            let circlet_family = [
                "써클릿", "코로니트", "티아라", "다이어뎀", "Circlet", "Coronet", "Tiara", "Diadem",
            ];
            let cf_comp: BTreeSet<String> = circlet_family.iter().map(|c| compact(c)).collect();
            if parts.iter().any(|p| cf_comp.contains(&compact(p))) {
                for c in circlet_family {
                    set.insert(c.to_string());
                }
            }
        }
        let mut out: Vec<String> = set.into_iter().collect();
        out.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then_with(|| a.cmp(b)));
        out
    }
}

pub const SITES: &[&str] = &["traderie", "chaoscube", "inven"];

pub fn label_of(code: &str) -> &'static str {
    match code {
        "traderie" => "트레더리",
        "chaoscube" => "카오스큐브",
        "inven" => "인벤",
        "all" => "전체",
        "both" => "둘 다",
        "buy" => "구매",
        "sell" => "판매",
        "ladder" => "래더",
        "nonladder" => "비래더",
        "sc" => "소프트코어",
        "hc" => "하드코어",
        "pc" => "PC",
        "ps" => "PlayStation",
        "xbox" => "Xbox",
        "switch" => "Switch",
        "multi" => "복수 기기",
        "unknown" => "미표기",
        "unique" => "유니크",
        "set" => "세트",
        "runeword" => "룬워드",
        "rune" => "룬",
        "base" => "재료",
        "charm" => "부적",
        "jewel" => "주얼",
        "rare" => "레어",
        "magic" => "매직",
        "other" => "기타",
        _ => "",
    }
}

pub fn trait_label(key: &str) -> &'static str {
    match key {
        "sockets" => "홈",
        "ethereal" => "무형",
        "superior" => "고급",
        _ => "",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Query {
    pub item: Item,
    #[serde(default = "default_sites")]
    pub sites: Vec<String>,
    #[serde(default = "default_both")]
    pub side: String,
    #[serde(default = "default_all")]
    pub season: String,
    #[serde(default = "default_all")]
    pub mode: String,
    #[serde(default = "default_all")]
    pub platform: String,
    #[serde(default = "default_true")]
    pub unknown_season: bool,
    #[serde(default = "default_true")]
    pub unknown_mode: bool,
    #[serde(default = "default_latest")]
    pub sort: String,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default = "default_true")]
    pub dedup: bool,
    #[serde(default)]
    pub filters: Vec<(String, Option<f64>, Option<f64>)>,
    #[serde(default)]
    pub ignore_options: bool,
    #[serde(default)]
    pub completed: bool,
    #[serde(default = "default_true")]
    pub keyword_options: bool,
    #[serde(default)]
    pub strict_runeword_base: bool,
    #[serde(default)]
    pub strict_ocr_traits: bool,
}

fn default_sites() -> Vec<String> {
    SITES.iter().map(|s| (*s).to_string()).collect()
}
fn default_both() -> String {
    "both".to_string()
}
fn default_all() -> String {
    "all".to_string()
}
fn default_latest() -> String {
    "latest".to_string()
}
fn default_limit() -> usize {
    30
}
fn default_true() -> bool {
    true
}

impl Query {
    pub fn new(item: Item) -> Self {
        Self {
            item,
            sites: default_sites(),
            side: default_both(),
            season: default_all(),
            mode: default_all(),
            platform: default_all(),
            unknown_season: true,
            unknown_mode: true,
            sort: default_latest(),
            limit: default_limit(),
            dedup: true,
            filters: Vec::new(),
            ignore_options: false,
            completed: false,
            keyword_options: true,
            strict_runeword_base: false,
            strict_ocr_traits: false,
        }
    }
}

pub fn item_rolls(item: &Item, game: &GameData) -> Option<IndexMap<String, crate::game_data::Spec>> {
    if !is_named_kind(&item.kind) {
        return None;
    }
    let ident = game.identity_for(&item.kind, &item.ko, &item.en)?;
    let base_first = item.base.split('/').next().unwrap_or("").trim();
    let base = game.base_code(base_first, false);
    let mut out = IndexMap::new();
    for s in game.specs(&ident, base.as_deref().unwrap_or(""), item.sockets) {
        if !s.fixed() {
            out.insert(s.key.clone(), s);
        }
    }
    Some(out)
}

pub fn data_warnings(item: &Item) -> Vec<String> {
    let mut rows = Vec::new();
    for r in item.option_checks.values() {
        if matches!(r.status.as_str(), "out_of_range" | "unreadable" | "ambiguous") {
            let unit = &r.unit;
            if r.status == "ambiguous" {
                rows.push(format!("{}: OCR 후보 충돌 · 수치 확인 필요", r.label));
            } else {
                let observed = r
                    .observed
                    .map(|v| format!("{v}{unit}"))
                    .unwrap_or_else(|| "읽기 불확실".to_string());
                let cand_part = if r.candidates.is_empty() {
                    String::new()
                } else {
                    let cs: Vec<String> = r.candidates.iter().map(|n| format!("{n}{unit}")).collect();
                    format!(" · 후보 {}", cs.join(", "))
                };
                rows.push(format!(
                    "{}: {} (허용 {}~{}{unit}){} · 원문: {}",
                    r.label, observed, r.min, r.max, cand_part, r.raw
                ));
            }
        }
    }
    rows
}

pub fn ocr_traits(item: &Item) -> IndexMap<&'static str, i64> {
    let mut m = IndexMap::new();
    if item.sockets > 0 {
        m.insert("sockets", item.sockets as i64);
    }
    if item.ethereal {
        m.insert("ethereal", 1);
    }
    if item.superior {
        m.insert("superior", 1);
    }
    m
}

fn opt_as_i64(v: &serde_json::Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        Some(i)
    } else if let Some(b) = v.as_bool() {
        Some(i64::from(b))
    } else if let Some(f) = v.as_f64() {
        if f.is_finite() && f.fract() == 0.0 {
            Some(f as i64)
        } else {
            None
        }
    } else {
        None
    }
}

pub fn match_traits(row: &Listing, wanted: &IndexMap<&'static str, i64>) -> IndexMap<&'static str, &'static str> {
    let mut out = IndexMap::new();
    for (&key, &val) in wanted {
        let state = match row.options.get(key).and_then(opt_as_i64) {
            None => "미표기",
            Some(v) if v == val => "일치",
            Some(_) => "다름",
        };
        out.insert(key, state);
    }
    out
}

pub fn sort_rows(rows: &mut [Listing], q: &Query) {
    if q.sort == "latest" {
        let wanted = if matches!(q.item.kind.as_str(), "base" | "runeword") {
            ocr_traits(&q.item)
        } else {
            IndexMap::new()
        };
        let bases: BTreeSet<String> = if q.item.kind == "runeword" {
            q.item
                .base
                .split('/')
                .map(compact)
                .filter(|s| !s.is_empty())
                .collect()
        } else {
            BTreeSet::new()
        };
        rows.sort_by(|a, b| {
            let key_fn = |r: &Listing| {
                let base_hit = if !bases.is_empty()
                    && (bases.contains(&compact(&r.base))
                        || r.names.iter().any(|n| bases.contains(&compact(n))))
                {
                    1i32
                } else {
                    0i32
                };
                let states = if wanted.is_empty() {
                    IndexMap::new()
                } else {
                    match_traits(r, &wanted)
                };
                let eq_cnt = states.values().filter(|&&v| v == "일치").count() as i32;
                let ne_cnt = states.values().filter(|&&v| v == "다름").count() as i32;
                let stamp = if !r.updated.is_empty() {
                    &r.updated
                } else {
                    &r.posted
                };
                (base_hit, eq_cnt, -ne_cnt, !stamp.is_empty(), stamp.replace('.', "-"))
            };
            key_fn(b).cmp(&key_fn(a))
        });
    } else {
        let dir = if q.sort == "high" { -1.0 } else { 1.0 };
        rows.sort_by(|a, b| {
            let ka = (a.price.is_none(), &a.currency);
            let kb = (b.price.is_none(), &b.currency);
            ka.cmp(&kb).then_with(|| {
                let pa = dir * a.price.unwrap_or(0.0);
                let pb = dir * b.price.unwrap_or(0.0);
                pa.total_cmp(&pb)
            })
        });
    }
}

pub fn filter_rows(
    rows: &[Listing],
    q: &Query,
    terms: &[String],
    mut excluded: Option<&mut IndexMap<String, usize>>,
    base_names: &[String],
) -> Vec<Listing> {
    let mut results: Vec<Listing> = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let bases: BTreeSet<String> = q
        .item
        .base
        .split('/')
        .chain(base_names.iter().map(|s| s.as_str()))
        .map(compact)
        .filter(|s| !s.is_empty())
        .collect();
    let compiled_terms: Vec<(String, Option<FancyRegex>)> = terms
        .iter()
        .map(|t| {
            let ct = compact(t);
            let nt = normalized(t);
            let re = if ct.chars().count() >= 2 {
                FancyRegex::new(&format!(r"(?<!\w){}(?!\w)", regex::escape(&nt))).ok()
            } else {
                None
            };
            (ct, re)
        })
        .collect();
    let wanted = ocr_traits(&q.item);
    let mut drop_stage = |stage: &str| {
        if let Some(ex) = excluded.as_deref_mut() {
            *ex.entry(stage.to_string()).or_insert(0) += 1;
        }
    };

    for row in rows {
        let mut r = row.clone();
        if (r.completed && !q.completed) || (q.side != "both" && r.side != q.side) {
            drop_stage("state_or_side");
            continue;
        }
        if (r.season == "unknown" && !q.unknown_season) || (r.mode == "unknown" && !q.unknown_mode) {
            drop_stage("unmarked_market");
            continue;
        }
        if (q.season != "all" && r.season != "unknown" && r.season != q.season)
            || (q.mode != "all" && r.mode != "unknown" && r.mode != q.mode)
            || (q.platform != "all" && r.platform != q.platform)
        {
            drop_stage("market");
            continue;
        }
        if matches!(
            q.item.kind.as_str(),
            "base" | "unique" | "set" | "runeword" | "rune" | "charm" | "rare" | "jewel" | "magic"
        ) && !r.kind.is_empty()
            && r.kind != q.item.kind
        {
            drop_stage("kind");
            continue;
        }
        let is_tr = r.site == "traderie";
        if is_tr
            && q.item.kind == "base"
            && matches!(
                r.rarity.as_str(),
                "magic" | "rare" | "set" | "unique" | "crafted" | "runeword"
            )
        {
            drop_stage("kind");
            continue;
        }
        if is_tr
            && matches!(q.item.kind.as_str(), "rare" | "magic")
            && !r.rarity.is_empty()
            && r.rarity != q.item.kind
        {
            drop_stage("kind");
            continue;
        }
        let exact: BTreeSet<String> = r
            .names
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| compact(s))
            .collect();
        let title_norm = normalized(&r.title);
        let name_ok = compiled_terms.iter().any(|(ct, re)| {
            exact.contains(ct)
                || re
                    .as_ref()
                    .and_then(|rx| rx.is_match(&title_norm).ok())
                    .unwrap_or(false)
        });
        if !name_ok {
            drop_stage("name");
            continue;
        }
        if !r.kind.is_empty()
            && q.item.kind == "runeword"
            && !bases.is_empty()
            && q.strict_runeword_base
        {
            if is_tr && !bases.contains(&compact(&r.base)) {
                drop_stage("runeword_base");
                continue;
            }
            if !is_tr
                && !bases.contains(&compact(&r.base))
                && !bases
                    .iter()
                    .any(|x| exact.contains(x) || compact(&title_norm).contains(x))
            {
                drop_stage("runeword_base");
                continue;
            }
        }
        if !r.kind.is_empty() && matches!(q.item.kind.as_str(), "base" | "runeword") {
            let states = match_traits(&r, &wanted);
            let failed = states.iter().find(|(_, v)| **v != "일치").map(|(k, _)| *k);
            if q.strict_ocr_traits {
                if let Some(f) = failed {
                    drop_stage(f);
                    continue;
                }
            }
            if is_tr && !states.is_empty() {
                let parts: Vec<String> = states
                    .iter()
                    .map(|(&k, &st)| {
                        let lbl = if k == "sockets" {
                            format!("{}홈", wanted["sockets"])
                        } else {
                            trait_label(k).to_string()
                        };
                        format!("{lbl} {st}")
                    })
                    .collect();
                r.match_note = parts.join(" · ");
            }
        }
        if !q.ignore_options {
            let range_fail = q.filters.iter().any(|(key, lo, hi)| {
                let v = r
                    .options
                    .get(key)
                    .and_then(crate::pricing::json_val_as_f64);
                match v {
                    None => true,
                    Some(val) => {
                        lo.is_some_and(|l| val < l) || hi.is_some_and(|h| val > h)
                    }
                }
            });
            if range_fail {
                drop_stage("ranges");
                continue;
            }
        }
        let dedup_key = (r.site.clone(), r.id.clone());
        if q.dedup && seen.contains(&dedup_key) {
            drop_stage("duplicate");
            continue;
        }
        seen.insert(dedup_key);
        results.push(r);
    }

    sort_rows(&mut results, q);

    // Preserve balanced Traderie buckets (sell / buy / completed) within q.limit.
    let mut b_sell = Vec::new();
    let mut b_buy = Vec::new();
    let mut b_comp = Vec::new();
    for (idx, r) in results.iter().enumerate() {
        if r.site == "traderie" {
            if r.completed {
                b_comp.push(idx);
            } else if r.side == "sell" {
                b_sell.push(idx);
            } else if r.side == "buy" {
                b_buy.push(idx);
            }
        }
    }
    let max_len = b_sell.len().max(b_buy.len()).max(b_comp.len());
    let mut traderie_selected: BTreeSet<usize> = BTreeSet::new();
    for i in 0..max_len {
        for group in [&b_sell, &b_buy, &b_comp] {
            if i < group.len() && traderie_selected.len() < q.limit {
                traderie_selected.insert(group[i]);
            }
        }
    }

    let mut counts: IndexMap<String, usize> = IndexMap::new();
    let mut kept = Vec::new();
    for (idx, r) in results.into_iter().enumerate() {
        if r.site == "traderie" {
            if traderie_selected.contains(&idx) {
                kept.push(r);
            } else {
                drop_stage("limit");
            }
            continue;
        }
        let c = counts.entry(r.site.clone()).or_insert(0);
        *c += 1;
        if *c <= q.limit {
            kept.push(r);
        } else {
            drop_stage("limit");
        }
    }
    kept
}
