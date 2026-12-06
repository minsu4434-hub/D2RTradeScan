//! Offline game-table lookup and roll spec resolution (ports `game_data.py`).

use crate::text::{
    closeness, difflib_ratio, has_hangul, is_range_annotation, jamo, normalize_d2r_stat,
    strip_title_badges, token,
};
use d2r_data::{GameBaseEntry, GameDictionaryFile, GameModSpec};
use fancy_regex::Regex as FancyRegex;
use indexmap::{IndexMap, IndexSet};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

pub const NAMED_KINDS: &[&str] = &["unique", "set", "runeword"];

pub fn is_named_kind(kind: &str) -> bool {
    NAMED_KINDS.contains(&kind)
}

static PRINTF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%(?:\+)?[di]").unwrap());
static OVERLAY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\s*\d{2,}[^\]]*").unwrap());
static DIGITS_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<!\d)[+−-]?\s*\d+(?!\d)").unwrap());
static PLAYER_LEVEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)캐릭터\W*레벨|based on character level").unwrap());
static LEADING_ZERO_HANGUL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0O]\s*[가-힣]").unwrap());
static TOTAL_DEF_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[\W]*방어력\s*[:.·•]?\s*\d|^defense\s*[:.·•]?\s*\d").unwrap());
static SKIP_REQ_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:shift|ctrl|alt|필\s*[ㅛ요]?\s*(?:힘|민첩)|착용\s*가능한\s*(?:힘|민첩))").unwrap());
static PCT_O_O_1: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=\d)[Øø](?=\s*0\s*/\s*0)").unwrap());
static PCT_O_O_2: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=[0-9Øø])\s*0\s*/\s*0(?=\D|$)").unwrap());
static PLUS_DIGIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\+\s*\d").unwrap());
static FCR_EXCL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"확률|순간이동|레벨").unwrap());
static ALPHA_HANGUL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[가-힣A-Za-z]").unwrap());
static DIGITS_ZERO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+|[Øø]").unwrap());
static ONLY_DIGITS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
/// Class restriction the game appends to skill-tree bonuses: "(강령술사 전용)", "(Necromancer Only)".
static CLASS_ONLY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*[(\[{]\s*[가-힣A-Za-z ]{1,16}?\s*(?:전용|only)\s*[)\]}]?\s*$").unwrap());

pub fn header_token(text: &str) -> String {
    let stripped = strip_title_badges(text);
    let src = if stripped.is_empty() { text } else { stripped.as_str() };
    let head = OVERLAY_RE.splitn(src, 2).next().unwrap_or(src).trim();
    token(head)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Spec {
    pub key: String,
    pub low: i32,
    pub high: i32,
    pub ko: String,
    pub en: String,
}

impl Spec {
    pub fn from_mod(m: &GameModSpec) -> Self {
        Self {
            key: m.0.clone(),
            low: m.1,
            high: m.2,
            ko: m.3.clone(),
            en: m.4.clone(),
        }
    }

    pub fn unit(&self) -> &'static str {
        if self.ko.contains("%%") { "%" } else { "" }
    }

    pub fn is_literal_minus(&self) -> bool {
        self.ko.contains("-%") || self.en.contains("-%")
    }

    pub fn label(&self) -> String {
        match self.key.as_str() {
            "bonus_def" => "추가 방어력".to_string(),
            "flat_dr" => "물리 피해 감소 (수치)".to_string(),
            "heal_kill" => "적 처치 시 생명력".to_string(),
            "mana_kill" => "적 처치 시 마나".to_string(),
            _ => {
                let no_pct = self.ko.replace("%%", "");
                let stripped = PRINTF_RE.replace_all(&no_pct, "");
                let trimmed = stripped.trim_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ':' | '(' | ')' | '-' | '+')
                });
                trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        }
    }

    pub fn fixed(&self) -> bool {
        self.low == self.high
    }
}

pub type Identity = (String, String, String); // (kind, ko, en)

#[derive(Debug, Clone)]
pub struct NamedLayerData {
    pub base_code: String,
    pub level: i32,
    pub runes: Vec<String>,
    pub mods: Vec<Spec>,
    pub conditional: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionCheck {
    pub status: String,
    pub label: String,
    pub min: i32,
    pub max: i32,
    pub unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<i32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub raw: String,
}

#[derive(Debug, Clone)]
pub struct GameData {
    pub raw: GameDictionaryFile,
    pub all_bases: IndexMap<String, GameBaseEntry>,
    pub base_index: IndexMap<String, BTreeSet<String>>,
    pub named: IndexMap<Identity, IndexMap<String, NamedLayerData>>,
    pub names: IndexMap<String, IndexSet<Identity>>,
    pub by_en: IndexMap<(String, String), Identity>,
    pub base_candidates: Vec<(String, String)>,
}

impl GameData {
    pub fn from_file(data: GameDictionaryFile) -> Self {
        let mut all_bases: IndexMap<String, GameBaseEntry> = IndexMap::new();
        for layer_name in ["base", "rotw"] {
            if let Some(layer) = data.layers.get(layer_name) {
                for (code, entry) in &layer.bases {
                    all_bases.insert(code.clone(), entry.clone());
                }
            }
        }
        let mut base_index: IndexMap<String, BTreeSet<String>> = IndexMap::new();
        let mut named: IndexMap<Identity, IndexMap<String, NamedLayerData>> = IndexMap::new();
        let mut names: IndexMap<String, IndexSet<Identity>> = IndexMap::new();

        for (layer_name, contents) in &data.layers {
            for (code, entry) in &contents.bases {
                base_index.entry(token(&entry.1)).or_default().insert(code.clone());
                base_index.entry(token(&entry.2)).or_default().insert(code.clone());
                for alt in &entry.3 {
                    base_index.entry(token(alt)).or_default().insert(code.clone());
                }
            }
            for n in &contents.named {
                let ident: Identity = (n.0.clone(), n.1.clone(), n.2.clone());
                let ld = NamedLayerData {
                    base_code: n.4.clone(),
                    level: n.5,
                    runes: n.6.clone(),
                    mods: n.7.iter().map(Spec::from_mod).collect(),
                    conditional: n.8.clone(),
                };
                named.entry(ident.clone()).or_default().insert(layer_name.clone(), ld);
                names.entry(token(&n.1)).or_default().insert(ident.clone());
                names.entry(token(&n.2)).or_default().insert(ident.clone());
                for alt in &n.3 {
                    names.entry(token(alt)).or_default().insert(ident.clone());
                }
            }
        }

        let mut by_en: IndexMap<(String, String), Identity> = IndexMap::new();
        for ident in named.keys() {
            by_en.insert((ident.0.clone(), token(&ident.2)), ident.clone());
        }

        let mut base_candidates = Vec::new();
        for (k, v) in &base_index {
            if v.len() == 1 {
                if let Some(code) = v.iter().next() {
                    base_candidates.push((k.clone(), code.clone()));
                }
            }
        }

        Self {
            raw: data,
            all_bases,
            base_index,
            named,
            names,
            by_en,
            base_candidates,
        }
    }

    pub fn base_code(&self, line: &str, fuzzy: bool) -> Option<String> {
        let key = header_token(line);
        if key == "목걸" {
            if let Some(codes) = self.base_index.get("목걸이") {
                if codes.len() == 1 {
                    return codes.iter().next().cloned();
                }
            }
        }
        if let Some(codes) = self.base_index.get(&key) {
            if codes.len() == 1 {
                return codes.iter().next().cloned();
            }
        }
        let key_chars: Vec<char> = key.chars().collect();
        if LEADING_ZERO_HANGUL_RE.is_match(line) && key_chars.len() > 4 {
            let tail: String = key_chars[1..].iter().collect();
            if let Some(codes) = self.base_index.get(&tail) {
                if codes.len() == 1 {
                    return codes.iter().next().cloned();
                }
            }
        }
        if fuzzy && key_chars.len() >= 4 {
            let choices: Vec<(&str, &str)> = self
                .base_candidates
                .iter()
                .map(|(k, c)| (k.as_str(), c.as_str()))
                .collect();
            if let (Some(hit), _) = ranked(&key, &choices, 0.88, 0.06) {
                return Some(hit.to_string());
            }
            if has_hangul(&key) && key_chars.len() >= 5 {
                let jk = jamo(&key);
                let jk_first = jk.chars().next();
                let mut scored: IndexMap<&str, f64> = IndexMap::new();
                for (cand, code) in &self.base_candidates {
                    let cand_chars: Vec<char> = cand.chars().collect();
                    if cand_chars.len() < key_chars.len()
                        || cand_chars.len() - key_chars.len() > 2
                        || !has_hangul(cand)
                    {
                        continue;
                    }
                    let c0_jamo = jamo(&cand_chars[0].to_string());
                    if cand_chars[0] != key_chars[0] && c0_jamo.chars().next() != jk_first {
                        continue;
                    }
                    let s = difflib_ratio(&jk, &jamo(cand));
                    if s >= 0.84 {
                        let e = scored.entry(code.as_str()).or_insert(0.0);
                        if s > *e {
                            *e = s;
                        }
                    }
                }
                let mut best: Vec<(&str, f64)> = scored.into_iter().collect();
                best.sort_by(|a, b| b.1.total_cmp(&a.1));
                if !best.is_empty() && (best.len() == 1 || best[0].1 - best[1].1 >= 0.06) {
                    return Some(best[0].0.to_string());
                }
            }
        }
        None
    }

    pub fn identity_for(&self, kind: &str, ko: &str, en: &str) -> Option<Identity> {
        if let Some(ident) = self.by_en.get(&(kind.to_string(), token(en))) {
            return Some(ident.clone());
        }
        if let Some(pool) = self.names.get(&token(ko)) {
            let matching: Vec<&Identity> = pool.iter().filter(|x| x.0 == kind).collect();
            if matching.len() == 1 {
                return Some(matching[0].clone());
            }
        }
        None
    }

    pub fn specs(&self, identity: &Identity, base: &str, sockets: i32) -> Vec<Spec> {
        let Some(versions) = self.named.get(identity) else {
            return Vec::new();
        };
        let mut layouts: Vec<BTreeSet<Spec>> = Vec::new();
        for (layer, ld) in versions {
            let mut active = ld.mods.clone();
            let mut lvl = ld.level;
            if !ld.base_code.is_empty() && sockets > 0 {
                active.retain(|s| s.key == "sockets");
                lvl = 0;
            }
            if identity.0 == "runeword" && !ld.runes.is_empty() {
                if !base.is_empty() {
                    let base_lvl = self
                        .raw
                        .layers
                        .get(layer)
                        .and_then(|l| l.bases.get(base))
                        .map(|b| b.6)
                        .unwrap_or(0);
                    lvl = lvl.max(base_lvl);
                } else {
                    lvl = 0;
                }
                if self.raw.sockets_template.len() >= 2 {
                    let rc = ld.runes.len() as i32;
                    active.push(Spec {
                        key: "sockets".to_string(),
                        low: rc,
                        high: rc,
                        ko: self.raw.sockets_template[0].clone(),
                        en: self.raw.sockets_template[1].clone(),
                    });
                }
            }
            if lvl > 0 && self.raw.level_template.len() >= 2 {
                active.push(Spec {
                    key: "level".to_string(),
                    low: lvl,
                    high: lvl,
                    ko: self.raw.level_template[0].clone(),
                    en: self.raw.level_template[1].clone(),
                });
            }
            let mut buckets: IndexMap<String, Vec<Spec>> = IndexMap::new();
            for spec in active {
                if !ld.conditional.contains(&spec.key) {
                    buckets.entry(spec.key.clone()).or_default().push(spec);
                }
            }
            let mut set = BTreeSet::new();
            for (_, v) in buckets {
                if v.len() == 1 {
                    set.insert(v.into_iter().next().unwrap());
                }
            }
            layouts.push(set);
        }
        if layouts.is_empty() {
            return Vec::new();
        }
        let mut inter = layouts[0].clone();
        for l in &layouts[1..] {
            inter = inter.intersection(l).cloned().collect();
        }
        let mut out: Vec<Spec> = inter.into_iter().collect();
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }

    pub fn options(
        &self,
        lines: &[String],
        identity: &Identity,
        base: &str,
        sockets: i32,
    ) -> (IndexMap<usize, Option<(String, i32, String)>>, IndexMap<String, OptionCheck>) {
        self.options_with(lines, &self.specs(identity, base, sockets))
    }

    /// Matches tooltip lines against `rule` (see `options`).
    pub fn options_with(
        &self,
        lines: &[String],
        rule: &[Spec],
    ) -> (IndexMap<usize, Option<(String, i32, String)>>, IndexMap<String, OptionCheck>) {
        let mut checked: IndexMap<String, OptionCheck> = IndexMap::new();
        let mut first_index: IndexMap<String, usize> = IndexMap::new();
        let mut corrections: IndexMap<usize, Option<(String, i32, String)>> = IndexMap::new();
        if rule.is_empty() {
            return (corrections, checked);
        }
        for (index, line) in lines.iter().enumerate() {
            if PLAYER_LEVEL_RE.is_match(line) || is_range_annotation(line) {
                continue;
            }
            let Some((spec, observed)) = match_stat(line, rule) else {
                continue;
            };
            let state = if spec.fixed() {
                "fixed"
            } else if let Some(obs) = observed {
                if spec.low <= obs && obs <= spec.high {
                    "variable"
                } else {
                    "out_of_range"
                }
            } else {
                "unreadable"
            };
            let candidates = if state == "out_of_range" {
                observed.map(|o| nearby(o, spec.low, spec.high)).unwrap_or_default()
            } else {
                Vec::new()
            };
            let val = if spec.fixed() { Some(spec.low) } else { observed };

            if checked.contains_key(&spec.key) {
                if let Some(first) = first_index.shift_remove(&spec.key) {
                    corrections.insert(first, None);
                }
                corrections.insert(index, None);
                checked.insert(
                    spec.key.clone(),
                    OptionCheck {
                        status: "ambiguous".to_string(),
                        label: spec.label(),
                        min: spec.low,
                        max: spec.high,
                        unit: spec.unit().to_string(),
                        observed: None,
                        value: None,
                        candidates: Vec::new(),
                        raw: String::new(),
                    },
                );
                continue;
            }
            first_index.insert(spec.key.clone(), index);
            let accepted_val = if matches!(state, "fixed" | "variable") { val } else { None };
            checked.insert(
                spec.key.clone(),
                OptionCheck {
                    status: state.to_string(),
                    label: spec.label(),
                    min: spec.low,
                    max: spec.high,
                    unit: spec.unit().to_string(),
                    observed,
                    value: accepted_val,
                    candidates,
                    raw: line.clone(),
                },
            );
            corrections.insert(
                index,
                accepted_val.map(|v| {
                    let display_v = if spec.is_literal_minus() && v > 0 { -v } else { v };
                    (spec.key.clone(), display_v, spec.unit().to_string())
                }),
            );
        }
        (corrections, checked)
    }

    /// English names of the magic affixes in a magic item's (corrected) Korean title, as
    /// `(role, en)`; empty unless the title splits into eligible affixes in exactly one way.
    pub fn magic_affix_names(&self, title: &str, code: &str) -> Vec<(&'static str, String)> {
        let Some(base_entry) = self.all_bases.get(code) else {
            return Vec::new();
        };
        let key = header_token(title);
        let Some(affix) = key.strip_suffix(token(&base_entry.1).as_str()) else {
            return Vec::new();
        };
        let prefixes = self.affixes(Some(code), "magic", "prefix");
        let suffixes = self.affixes(Some(code), "magic", "suffix");
        let mut found: BTreeSet<Vec<(&'static str, String)>> = BTreeSet::new();
        for (p, p_en) in &prefixes {
            if token(p) == affix {
                found.insert(vec![("prefix", p_en.clone())]);
            }
        }
        for (s, s_en) in &suffixes {
            let st = token(s);
            if st == affix {
                found.insert(vec![("suffix", s_en.clone())]);
            }
            // Korean magic names read "<suffix> <prefix> <base>".
            if let Some(rest) = affix.strip_prefix(st.as_str()) {
                for (p, p_en) in &prefixes {
                    if token(p) == rest {
                        found.insert(vec![("prefix", p_en.clone()), ("suffix", s_en.clone())]);
                    }
                }
            }
        }
        if found.len() == 1 { found.into_iter().next().unwrap_or_default() } else { Vec::new() }
    }

    /// Roll ranges for a non-named item from the bundled roll table: its magic affixes (magic
    /// items), its base's automods (paladin-shield resists, Amazon skill trees, ...) and the staff
    /// mods its class can roll (+1-3 to a single class skill). Ranges from different sources that
    /// land on the same stat add up, since the game shows them as one line.
    pub fn loose_specs(&self, kind: &str, title: &str, code: &str) -> Vec<Spec> {
        let rolls = &self.raw.rolls;
        let Some(base_entry) = self.all_bases.get(code) else {
            return Vec::new();
        };
        let types: BTreeSet<&str> = base_entry.5.iter().map(String::as_str).collect();
        let fits = |inc: &[String], exc: &[String]| {
            (inc.is_empty() || inc.iter().any(|t| types.contains(t.as_str()) || (t == "staff" && types.contains("staf"))))
                && !exc.iter().any(|t| types.contains(t.as_str()))
        };
        // One map per source; tiers within a source are alternatives (union of their ranges).
        let mut sources: Vec<BTreeMap<String, Spec>> = Vec::new();
        let add = |source: &mut BTreeMap<String, Spec>, m: &(String, i32, i32, String, String)| {
            source
                .entry(m.0.clone())
                .and_modify(|s| {
                    s.low = s.low.min(m.1);
                    s.high = s.high.max(m.2);
                })
                .or_insert_with(|| Spec { key: m.0.clone(), low: m.1, high: m.2, ko: m.3.clone(), en: m.4.clone() });
        };
        if kind == "magic" {
            for (role, en) in self.magic_affix_names(title, code) {
                let mut src = BTreeMap::new();
                for a in rolls.affixes.iter().filter(|a| a.0 == role && a.1 == en && fits(&a.3, &a.4)) {
                    for m in &a.5 {
                        add(&mut src, m);
                    }
                }
                sources.push(src);
            }
        }
        // Automods: one tier of the base's group (or none). A rare item's own affixes can add to
        // the same stats (resists on a paladin shield), so rares only get staff mods below.
        if let Some(group) = rolls.auto_groups.get(code).filter(|_| kind != "rare") {
            let tiers: Vec<_> = rolls.affixes.iter().filter(|a| a.0 == "auto" && a.2 == *group).collect();
            let mut src = BTreeMap::new();
            for a in &tiers {
                for m in &a.5 {
                    add(&mut src, m);
                }
            }
            // A tier without the stat (damage/AR instead of resists) contributes 0.
            for (k, s) in src.iter_mut() {
                if tiers.iter().any(|a| !a.5.iter().any(|m| &m.0 == k)) {
                    s.low = s.low.min(0);
                }
            }
            sources.push(src);
        }
        if let Some(class) = types.iter().find_map(|t| rolls.staffmods.get(*t)) {
            let mut src = BTreeMap::new();
            for (en, ko, _) in rolls.skills.iter().filter(|s| &s.2 == class) {
                let m = (format!("skill:{en}"), 1, 3, format!("%+d {ko}"), format!("%+d to {en}"));
                add(&mut src, &m);
            }
            sources.push(src);
        }
        let mut out: BTreeMap<String, Spec> = BTreeMap::new();
        for src in sources {
            for (k, s) in src {
                out.entry(k)
                    .and_modify(|o| {
                        o.low += s.low;
                        o.high += s.high;
                    })
                    .or_insert(s);
            }
        }
        out.into_values().collect()
    }

    pub fn affixes(&self, code: Option<&str>, kind: &str, role: &str) -> Vec<(String, String)> {
        let table = format!("{kind}{role}");
        let mut eligible: BTreeSet<(String, String)> = BTreeSet::new();
        for d in self.raw.layers.values() {
            let types: Option<BTreeSet<&str>> = if let Some(c) = code {
                let Some(base_entry) = d.bases.get(c) else {
                    continue;
                };
                Some(base_entry.5.iter().map(String::as_str).collect())
            } else {
                None
            };
            if let Some(entries) = d.affixes.get(&table) {
                for a in entries {
                    let ok = match &types {
                        None => true,
                        Some(ts) => {
                            let inc_ok = a.2.is_empty()
                                || a.2
                                    .iter()
                                    .any(|x| ts.contains(x.as_str()) || (x == "staff" && ts.contains("staf")));
                            let exc_ok = !a.3.iter().any(|x| ts.contains(x.as_str()));
                            inc_ok && exc_ok
                        }
                    };
                    if ok {
                        eligible.insert((a.0.clone(), a.1.clone()));
                    }
                }
            }
        }
        eligible.into_iter().collect()
    }

    pub fn rare_title(&self, text: &str, code: &str, fuzzy: bool) -> Option<String> {
        let key = header_token(text);
        let fmt = self.raw.formats.get("RareFormat")?;
        let (ko_fmt, en_fmt) = (&fmt[0], &fmt[1]);
        let prefixes = self.affixes(Some(code), "rare", "prefix");
        let suffixes = self.affixes(Some(code), "rare", "suffix");
        let mut rows: Vec<(String, String)> = Vec::new();
        for (p, p_en) in &prefixes {
            for (s, s_en) in &suffixes {
                let ko = ko_fmt.replace("%0", p).replace("%1", s);
                let en = en_fmt.replace("%0", p_en).replace("%1", s_en);
                rows.push((token(&ko), ko.clone()));
                rows.push((token(&en), ko));
            }
        }
        let exact: BTreeSet<&str> = rows
            .iter()
            .filter(|(c, _)| c == &key)
            .map(|(_, name)| name.as_str())
            .collect();
        if !exact.is_empty() {
            return if exact.len() == 1 {
                exact.into_iter().next().map(str::to_string)
            } else {
                None
            };
        }
        if !fuzzy || key.chars().count() < 4 {
            return None;
        }
        let anchors: Vec<String> = prefixes
            .iter()
            .map(|(ko, _)| token(ko))
            .filter(|t| key.starts_with(t.as_str()))
            .collect();
        let tails: Vec<String> = suffixes
            .iter()
            .map(|(ko, _)| token(ko))
            .filter(|t| key.ends_with(t.as_str()))
            .collect();
        let allowed: Vec<(&str, &str)> = rows
            .iter()
            .filter(|(c, _)| {
                anchors.iter().any(|a| c.starts_with(a.as_str()))
                    || tails.iter().any(|t| c.ends_with(t.as_str()))
            })
            .map(|(c, n)| (c.as_str(), n.as_str()))
            .collect();
        ranked(&key, &allowed, 0.87, 0.05).0.map(str::to_string)
    }

    pub fn magic_title(&self, text: &str, code: &str) -> Option<String> {
        let base_entry = self.all_bases.get(code)?;
        if !matches!(base_entry.0.as_str(), "base" | "charm" | "jewel") {
            return None;
        }
        let ko = &base_entry.1;
        let key = header_token(text);
        let mut bases: Vec<String> = Vec::new();
        bases.push(token(ko));
        for x in &base_entry.3 {
            if has_hangul(x) {
                let t = token(x);
                if !bases.contains(&t) {
                    bases.push(t);
                }
            }
        }
        bases.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));

        let p_only = &self.raw.formats.get("ItemNameMagicFormatPrefixOnly")?[0];
        let s_only = &self.raw.formats.get("ItemNameMagicFormatSuffixOnly")?[0];
        let both = &self.raw.formats.get("MagicFormat")?[0];

        for base in &bases {
            if !key.ends_with(base.as_str()) || key.len() == base.len() {
                continue;
            }
            let affix = &key[..key.len() - base.len()];
            let prefixes = self.affixes(Some(code), "magic", "prefix");
            let suffixes = self.affixes(Some(code), "magic", "suffix");
            let mut matches: BTreeSet<String> = BTreeSet::new();
            for (p, _) in &prefixes {
                if token(p) == affix {
                    matches.insert(p_only.replace("%0", p).replace("%1", ko));
                }
            }
            for (s, _) in &suffixes {
                if token(s) == affix {
                    matches.insert(s_only.replace("%1", s).replace("%0", ko));
                }
            }
            for (s, _) in &suffixes {
                let a = token(s);
                if let Some(rest) = affix.strip_prefix(a.as_str()) {
                    for (p, _) in &prefixes {
                        if token(p) == rest {
                            matches.insert(both.replace("%0", p).replace("%1", ko).replace("%2", s));
                        }
                    }
                }
            }
            if matches.len() == 1 {
                return matches.into_iter().next();
            }
            if matches.is_empty() {
                let mut choices_owned: Vec<(String, String)> = Vec::new();
                for (s, _) in &suffixes {
                    let a = token(s);
                    if let Some(rest) = affix.strip_prefix(a.as_str()) {
                        if rest.chars().count() >= 2 {
                            for (p, _) in &prefixes {
                                choices_owned.push((
                                    format!("{a}{}", token(p)),
                                    both.replace("%0", p).replace("%1", ko).replace("%2", s),
                                ));
                            }
                        }
                    }
                }
                for (p, _) in &prefixes {
                    let b = token(p);
                    if let Some(rest) = affix.strip_suffix(b.as_str()) {
                        if rest.chars().count() >= 2 {
                            for (s, _) in &suffixes {
                                choices_owned.push((
                                    format!("{}{b}", token(s)),
                                    both.replace("%0", p).replace("%1", ko).replace("%2", s),
                                ));
                            }
                        }
                    }
                }
                let choices: Vec<(&str, &str)> = choices_owned
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                if let (Some(picked), _) = ranked(affix, &choices, 0.90, 0.075) {
                    return Some(picked.to_string());
                }
            }
        }
        None
    }

    pub fn possible_magic_bases(&self, key: &str, allow_gear: bool) -> Vec<String> {
        let chars: Vec<(usize, char)> = key.char_indices().collect();
        let mut found = Vec::new();
        if chars.len() < 3 {
            return found;
        }
        for i in 1..(chars.len() - 1) {
            let suffix = &key[chars[i].0..];
            if let Some(codes) = self.base_index.get(suffix) {
                for code in codes {
                    if let Some(b) = self.all_bases.get(code) {
                        if matches!(b.0.as_str(), "charm" | "jewel") || (b.0 == "base" && allow_gear) {
                            found.push(code.clone());
                        }
                    }
                }
            }
        }
        found
    }

    /// Return `(line_idx, kind, ko, en, base_code, confidence)` or None.
    pub fn title(
        &self,
        lines: &[String],
        tones: Option<&IndexMap<String, String>>,
        title_limit: Option<usize>,
    ) -> Option<(usize, String, String, String, Option<String>, String)> {
        let max_i = match title_limit {
            None => 8.min(lines.len()),
            Some(lim) => lim.min(lines.len()),
        };
        let mut non_annot = 0usize;
        for i in 0..max_i {
            let line = &lines[i];
            if is_range_annotation(line) {
                continue;
            }
            if non_annot >= 3 {
                break;
            }
            let pos = non_annot;
            non_annot += 1;
            let cleaned_line = strip_title_badges(line);
            let title_text = if cleaned_line.is_empty() {
                line.as_str()
            } else {
                cleaned_line.as_str()
            };
            let tone = tones.and_then(|t| t.get(line)).map(String::as_str);
            let sub = lines[i + 1..]
                .iter()
                .take(4)
                .find(|l| !is_range_annotation(l))
                .and_then(|l| self.base_code(l, false));
            let key = header_token(line);
            if key.is_empty() {
                continue;
            }
            if let Some(exact) = self.names.get(&key) {
                let mut pool: Vec<&Identity> = if let Some(ref sc) = sub {
                    exact
                        .iter()
                        .filter(|x| {
                            self.named
                                .get(*x)
                                .is_some_and(|m| m.values().any(|d| d.base_code == *sc))
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                if let Some(t) = tone {
                    if is_named_kind(t) {
                        let base_pool: Vec<&Identity> = if pool.is_empty() {
                            exact.iter().collect()
                        } else {
                            pool
                        };
                        pool = base_pool.into_iter().filter(|x| x.0 == t).collect();
                    }
                }
                if pool.is_empty()
                    && exact.len() == 1
                    && pos <= 1
                    && !matches!(tone, Some("yellow" | "orange" | "blue"))
                {
                    pool = exact.iter().collect();
                }
                if pool.len() == 1 {
                    let ident = pool[0];
                    if pos > 0 && sub.is_none() && !tone.is_some_and(is_named_kind) {
                        continue;
                    }
                    return Some((
                        i,
                        ident.0.clone(),
                        ident.1.clone(),
                        ident.2.clone(),
                        sub,
                        "높음".to_string(),
                    ));
                }
            }
            if let Some(ref sc) = sub {
                if !matches!(tone, Some("yellow" | "orange" | "blue")) && key.chars().count() >= 3 {
                    let mut cands_owned: Vec<(String, &Identity)> = Vec::new();
                    for (ident, layers) in &self.named {
                        if ident.0 == "runeword" || layers.values().any(|r| r.base_code == *sc) {
                            cands_owned.push((token(&ident.1), ident));
                            cands_owned.push((token(&ident.2), ident));
                        }
                    }
                    let cands: Vec<(&str, &Identity)> =
                        cands_owned.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                    if let (Some(m), _) = ranked_generic(&key, &cands, 0.84, 0.065) {
                        return Some((
                            i,
                            m.0.clone(),
                            m.1.clone(),
                            m.2.clone(),
                            sub,
                            "보통".to_string(),
                        ));
                    }
                }
            }
            if matches!(tone, Some("set" | "unique"))
                && pos == 0
                && key.chars().count() >= 4
                && !self.names.contains_key(&key)
            {
                let t = tone.unwrap();
                let mut cands_owned: Vec<(String, &Identity)> = Vec::new();
                for ident in self.named.keys() {
                    if ident.0 == t {
                        cands_owned.push((token(&ident.1), ident));
                        cands_owned.push((token(&ident.2), ident));
                    }
                }
                let cands: Vec<(&str, &Identity)> =
                    cands_owned.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                if let (Some(m), _) = ranked_generic(&key, &cands, 0.90, 0.08) {
                    return Some((
                        i,
                        m.0.clone(),
                        m.1.clone(),
                        m.2.clone(),
                        sub,
                        "보통".to_string(),
                    ));
                }
            }
            let rare_base = sub.clone().or_else(|| {
                if tone == Some("yellow")
                    && lines
                        .get(i + 1..(i + 3).min(lines.len()))
                        .is_some_and(|sl| sl.iter().any(|x| x.contains("삽입")))
                {
                    self.base_code("주얼", false)
                } else {
                    None
                }
            });
            if let Some(ref rb) = rare_base {
                if !matches!(tone, Some("set" | "unique" | "runeword" | "blue"))
                    && (matches!(tone, Some("yellow" | "orange")) || pos == 0)
                {
                    if let Some(fixed) = self.rare_title(title_text, rb, true) {
                        let base_kind = self
                            .all_bases
                            .get(rb)
                            .map(|b| b.0.as_str())
                            .unwrap_or("base");
                        let kind = if base_kind == "jewel" {
                            "jewel"
                        } else if tone == Some("orange") {
                            "other"
                        } else {
                            "rare"
                        };
                        let conf = if key == token(&fixed) { "높음" } else { "보통" };
                        return Some((
                            i,
                            kind.to_string(),
                            fixed,
                            String::new(),
                            Some(rb.clone()),
                            conf.to_string(),
                        ));
                    }
                }
            }
            if has_hangul(title_text)
                && !matches!(tone, Some("yellow" | "orange" | "set" | "unique" | "runeword"))
            {
                let allow_gear = matches!(tone, None | Some("blue") | Some(""));
                for code in self.possible_magic_bases(&key, allow_gear) {
                    if let Some(fixed) = self.magic_title(title_text, &code) {
                        let b = &self.all_bases[&code];
                        let kind = if matches!(b.0.as_str(), "charm" | "jewel") {
                            b.0.as_str()
                        } else {
                            "magic"
                        };
                        let en = if matches!(kind, "charm" | "jewel") {
                            b.2.clone()
                        } else {
                            String::new()
                        };
                        let conf = if key == token(&fixed) { "높음" } else { "보통" };
                        return Some((
                            i,
                            kind.to_string(),
                            fixed,
                            en,
                            Some(code),
                            conf.to_string(),
                        ));
                    }
                }
            }
        }
        None
    }
}

pub fn ranked<'a>(needle: &str, choices: &[(&str, &'a str)], threshold: f64, lead: f64) -> (Option<&'a str>, f64) {
    ranked_generic(needle, choices, threshold, lead)
}

fn ranked_generic<T: Copy + Eq + std::hash::Hash>(
    needle: &str,
    choices: &[(&str, T)],
    threshold: f64,
    lead: f64,
) -> (Option<T>, f64) {
    let mut scores: IndexMap<T, f64> = IndexMap::new();
    let needle_first = needle.chars().next();
    let needle_jamo_first = needle_first.and_then(|c| jamo(&c.to_string()).chars().next());
    for &(key, value) in choices {
        let key_len = key.chars().count();
        let key_first = key.chars().next();
        if key != needle && key_first != needle_first && key_len < 5 {
            let kf_jamo = key_first.and_then(|c| jamo(&c.to_string()).chars().next());
            if key_first.is_none() || needle_first.is_none() || kf_jamo != needle_jamo_first {
                continue;
            }
        }
        let sc = closeness(needle, key);
        if sc >= threshold {
            let e = scores.entry(value).or_insert(0.0);
            if sc > *e {
                *e = sc;
            }
        }
    }
    let mut best: Vec<(T, f64)> = scores.into_iter().collect();
    best.sort_by(|a, b| b.1.total_cmp(&a.1));
    if !best.is_empty() && (best.len() == 1 || best[0].1 - best[1].1 >= lead) {
        return (Some(best[0].0), best[0].1);
    }
    (None, 0.0)
}

fn make_pattern(template: &str) -> (String, String) {
    if let Some(m) = PRINTF_RE.find(template) {
        let pre = &template[..m.start()];
        let post = template[m.end()..].replace("%%", "");
        (token(pre), token(&post))
    } else {
        (token(template), String::new())
    }
}

pub fn match_stat<'a>(line: &str, specs: &'a [Spec]) -> Option<(&'a Spec, Option<i32>)> {
    let mut text: String = normalize_d2r_stat(line)
        .nfkc()
        .collect::<String>()
        .replace('−', "-")
        .trim()
        .to_string();
    let mut shape = token(&DIGITS_ZERO_RE.replace_all(&text, ""));
    if shape.is_empty() || !ALPHA_HANGUL_RE.is_match(&text) {
        return None;
    }
    if SKIP_REQ_RE.is_match(&text) {
        return None;
    }
    let total_def = TOTAL_DEF_RE.is_match(&text);
    if !text.contains("내구도") {
        text = PCT_O_O_1.replace_all(&text, "0").into_owned();
        text = PCT_O_O_2
            .replace_all(&text, "%")
            .into_owned()
            .replace('Ø', "0")
            .replace('ø', "0");
    }
    let mut digits: Vec<String> = DIGITS_RE
        .find_iter(&text)
        .filter_map(|m| m.ok().map(|x| x.as_str().to_string()))
        .collect();
    // Skill-tree bonuses end in the class restriction; compare them without it.
    let class_shape = token(&DIGITS_ZERO_RE.replace_all(&CLASS_ONLY_RE.replace(&text, ""), ""));
    let mut scores: BTreeMap<usize, (f64, Option<i32>)> = BTreeMap::new();

    for (idx, spec) in specs.iter().enumerate() {
        if spec.key == "bonus_def" && (total_def || !PLUS_DIGIT_RE.is_match(&text)) {
            continue;
        }
        if matches!(spec.key.as_str(), "level" | "skills" | "class_sor") && text.contains('%') {
            continue;
        }
        if spec.key == "fcr" && FCR_EXCL_RE.is_match(&text) {
            continue;
        }
        let mut forms: Vec<String> = vec![spec.ko.clone(), spec.en.clone()];
        if spec.key == "fcr" {
            forms.push("시킨 속도 %+d%%".to_string());
            forms.push("시진해 속도 %+d%%".to_string());
        }
        if spec.key.starts_with("class_") {
            forms.push(spec.ko.replace(" 기술 레벨", " 기술"));
        }
        if spec.key == "sockets" && text.contains("수리 불가") {
            text = text.rsplit(',').next().unwrap_or(&text).trim().to_string();
            shape = token(&ONLY_DIGITS_RE.replace_all(&text, ""));
            digits = DIGITS_RE
                .find_iter(&text)
                .filter_map(|m| m.ok().map(|x| x.as_str().to_string()))
                .collect();
        }
        if spec.unit().is_empty()
            && text.contains('%')
            && !matches!(spec.key.as_str(), "level" | "@res")
        {
            continue;
        }
        let class_only = spec.key.starts_with("skill_") || spec.key.starts_with("skill:");
        let shape = if class_only { &class_shape } else { &shape };
        for form in &forms {
            let (pre, post) = make_pattern(form);
            let label = format!("{pre}{post}");
            let score = if label == *shape {
                1.0
            } else {
                let l_chars: Vec<char> = label.chars().collect();
                let s_chars: Vec<char> = shape.chars().collect();
                let prefix_eq = l_chars.len() >= 2 && s_chars.len() >= 2 && l_chars[..2] == s_chars[..2];
                let suffix_eq = l_chars.len() >= 3
                    && s_chars.len() >= 3
                    && l_chars[l_chars.len() - 3..] == s_chars[s_chars.len() - 3..];
                if has_hangul(shape) && l_chars.len() >= 4 && (prefix_eq || suffix_eq) {
                    closeness(shape, &label)
                } else {
                    continue;
                }
            };
            if score >= 0.85 {
                let mut observed: Option<i32> = if digits.len() == 1 {
                    let clean: String = digits[0].chars().filter(|c| !c.is_whitespace()).collect();
                    clean.parse().ok()
                } else {
                    None
                };
                if let Some(obs) = observed {
                    if form.contains("-%") && obs < 0 {
                        observed = Some(-obs);
                    }
                    // Sunder penalty "받는 물리 피해 %d%% 증가" is stored as dr < 0 but displayed positive.
                    if spec.key == "dr" && spec.high < 0 && obs > 0 {
                        observed = Some(-obs);
                    }
                }
                if !spec.fixed() && !spec.unit().is_empty() && !text.contains('%') && score < 1.0 {
                    continue;
                }
                let prev = scores.get(&idx).map(|x| x.0).unwrap_or(0.0);
                if score > prev {
                    scores.insert(idx, (score, observed));
                }
            }
        }
    }
    let mut ranked_specs: Vec<(usize, f64, Option<i32>)> = scores
        .into_iter()
        .map(|(i, (s, o))| (i, s, o))
        .collect();
    ranked_specs.sort_by(|a, b| b.1.total_cmp(&a.1));
    if !ranked_specs.is_empty()
        && (ranked_specs.len() == 1 || ranked_specs[0].1 - ranked_specs[1].1 >= 0.055)
    {
        return Some((&specs[ranked_specs[0].0], ranked_specs[0].2));
    }
    None
}

pub fn nearby(observed: i32, low: i32, high: i32) -> Vec<i32> {
    let text = observed.to_string();
    let chars: Vec<char> = text.chars().collect();
    let alphabet = "-0123456789";
    let mut probes: BTreeSet<String> = BTreeSet::new();
    for i in 0..chars.len() {
        for c in alphabet.chars() {
            let mut s = String::new();
            for (j, &ch) in chars.iter().enumerate() {
                s.push(if i == j { c } else { ch });
            }
            probes.insert(s);
        }
        let mut del = String::new();
        for (j, &ch) in chars.iter().enumerate() {
            if i != j {
                del.push(ch);
            }
        }
        probes.insert(del);
    }
    for i in 0..=chars.len() {
        for c in alphabet.chars() {
            let mut ins = String::new();
            for &ch in &chars[..i] {
                ins.push(ch);
            }
            ins.push(c);
            for &ch in &chars[i..] {
                ins.push(ch);
            }
            probes.insert(ins);
        }
    }
    let mut values: Vec<i32> = probes
        .into_iter()
        .filter_map(|p| p.parse::<i32>().ok())
        .filter(|&v| low <= v && v <= high)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    values.sort_by_key(|&v| ((v - observed).abs(), v));
    values.truncate(5);
    values
}
