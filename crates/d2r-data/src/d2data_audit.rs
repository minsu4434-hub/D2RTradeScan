//! Cross-checks the bundled `game_dictionary.json` / `roll_templates.json` against a checkout of
//! [blizzhackers/d2data](https://github.com/blizzhackers/d2data) (MIT), the source both files were
//! derived from. `json/` is the Reign of the Warlock layer ("rotw") and `json/base/` the base D2R
//! layer ("base").
//!
//! After a game patch, point it at the new d2data commit to see which uniques, set items or
//! runewords were added, removed or re-rolled before regenerating the app data:
//!
//! ```text
//! cargo run -p d2r-data --example d2data_audit -- <d2data>/json [data dir]
//! cargo run -p d2r-data --example d2data_audit -- <d2data>/json [data dir] --enrich
//! ```
//!
//! Ranges are compared as numbers only (not per stat), so "0 differences" means every variable
//! d2data range appears somewhere on the item, not that every stat is mapped one-to-one.
//!
//! `--enrich` fills in what the original generator dropped or garbled in `game_dictionary.json`:
//! skill-tab bonuses ("+1-2 to Poison and Bone Skills"), variable single-skill bonuses ("+1-2 to
//! Feral Rage") and doubled skill names in single-skill templates ("%+d 전투 지시 전투 지시").

use crate::{load_game_dictionary, load_roll_templates, DataError, Result};
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// "rotw" (d2data `json/`) or "base" (d2data `json/base/`).
    pub layer: String,
    /// "unique" | "set" | "runeword".
    pub kind: String,
    /// English display name.
    pub name: String,
    pub issue: Issue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// In d2data but the app has no entry for it.
    Missing,
    /// The app has an entry d2data no longer has.
    Stale,
    /// Base item code differs (`d2data`, `app`).
    BaseCode(String, String),
    /// The app's required level is below d2data's (`d2data`, `app`).
    Level(i64, i32),
    /// A variable d2data property range that no app mod carries (`prop`, `min`, `max`).
    RangeMissing(String, i64, i64),
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let what = match &self.issue {
            Issue::Missing => "d2data에 있으나 앱 데이터에 없음".to_string(),
            Issue::Stale => "앱 데이터에 있으나 d2data에 없음".to_string(),
            Issue::BaseCode(d, a) => format!("베이스 코드 d2data={d} 앱={a}"),
            Issue::Level(d, a) => format!("요구 레벨 d2data={d} 앱={a}"),
            Issue::RangeMissing(p, lo, hi) => format!("변동 범위 {p} {lo}~{hi} 가 앱 데이터에 없음"),
        };
        write!(f, "[{}] {} {}: {what}", self.layer, self.kind, self.name)
    }
}

#[derive(Debug, Clone)]
struct Prop {
    code: String,
    par: Option<i64>,
    /// Text parameter, e.g. the skill name of `skill` ("feral rage").
    par_text: Option<String>,
    min: i64,
    max: i64,
}

struct Source {
    kind: &'static str,
    /// False for rows that never drop (quest/cube-only uniques, item level above 99).
    spawnable: bool,
    name: String,
    base: Option<String>,
    level: Option<i64>,
    props: Vec<Prop>,
}

pub(crate) fn read_json(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).map_err(|source| DataError::Io {
        path: path.display().to_string(),
        source,
    })?;
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).map_err(|source| DataError::Json {
        path: path.display().to_string(),
        source,
    })
}

pub(crate) fn rows(v: &Value) -> impl Iterator<Item = &serde_json::Map<String, Value>> {
    v.as_object().into_iter().flat_map(|o| o.values()).filter_map(Value::as_object)
}

pub(crate) fn int(row: &serde_json::Map<String, Value>, key: &str) -> Option<i64> {
    match row.get(key)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub(crate) fn text<'a>(row: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// Numbered property columns (`prop1`/`par1`/`min1`/`max1`, `T1Code1`/`T1Param1`/...).
fn props(row: &serde_json::Map<String, Value>, [code, par, min, max]: [&str; 4]) -> Vec<Prop> {
    (1..=12)
        .filter_map(|i| {
            let p = text(row, &format!("{code}{i}"))?;
            let lo = int(row, &format!("{min}{i}"))?;
            let hi = int(row, &format!("{max}{i}"))?;
            Some(Prop {
                code: p.to_ascii_lowercase(),
                par: int(row, &format!("{par}{i}")),
                par_text: text(row, &format!("{par}{i}")).map(str::to_string),
                min: lo.min(hi),
                max: lo.max(hi),
            })
        })
        .collect()
}

pub(crate) fn display(strings: &Value, key: &str) -> String {
    strings.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or(key).to_string()
}

fn sources(dir: &Path, strings: &Value) -> Result<Vec<Source>> {
    let mut out = Vec::new();
    for row in rows(&read_json(&dir.join("uniqueitems.json"))?) {
        let (Some(index), Some(code)) = (text(row, "index"), text(row, "code")) else { continue };
        out.push(Source {
            kind: "unique",
            spawnable: int(row, "spawnable") == Some(1),
            name: display(strings, index),
            base: Some(code.to_string()),
            level: int(row, "lvl req"),
            props: props(row, ["prop", "par", "min", "max"]),
        });
    }
    for row in rows(&read_json(&dir.join("setitems.json"))?) {
        let (Some(index), Some(code)) = (text(row, "index"), text(row, "item")) else { continue };
        out.push(Source {
            kind: "set",
            spawnable: int(row, "lvl").is_none_or(|l| l <= 99),
            name: display(strings, index),
            base: Some(code.to_string()),
            level: int(row, "lvl req"),
            props: props(row, ["prop", "par", "min", "max"]),
        });
    }
    for row in rows(&read_json(&dir.join("runes.json"))?) {
        if int(row, "complete") != Some(1) {
            continue;
        }
        let Some(key) = text(row, "Name") else { continue };
        out.push(Source {
            kind: "runeword",
            spawnable: true,
            name: display(strings, key),
            base: None,
            level: None,
            props: props(row, ["T1Code", "T1Param", "T1Min", "T1Max"]),
        });
    }
    Ok(out)
}

pub(crate) fn english_strings(d2data_json: &Path) -> Result<Value> {
    match read_json(&d2data_json.join("allstrings-eng.json")) {
        Ok(v) => Ok(v),
        Err(_) => read_json(&d2data_json.join("localestrings-eng.json")),
    }
}

fn layers(d2data_json: &Path) -> Vec<(&'static str, std::path::PathBuf)> {
    [("rotw", d2data_json.to_path_buf()), ("base", d2data_json.join("base"))]
        .into_iter()
        .filter(|(_, d)| d.join("uniqueitems.json").exists())
        .collect()
}

/// Properties whose min/max columns are not a single rolled number: charges and procs (`par` is
/// the skill, min/max are chance and level), damage pairs, durations and per-level stats.
fn fixed_shape(prop: &str) -> bool {
    let p = prop.trim_start_matches('*');
    p == "charged"
        || p.ends_with("-skill")
        || matches!(p, "dmg-fire" | "dmg-cold" | "dmg-ltng" | "dmg-pois" | "dmg-mag" | "dmg-elem" | "dmg-norm" | "dmg-throw")
        || p.ends_with("-len")
        || p.contains("/lvl")
        || matches!(p, "dur" | "bloody" | "freeze" | "skill-rand" | "randclassskill")
}

fn add_range(set: &mut BTreeSet<(i64, i64)>, a: i64, b: i64) {
    let (lo, hi) = (a.min(b), a.max(b));
    set.insert((lo, hi));
    set.insert((-hi, -lo));
}

/// Compares every d2data layer present under `d2data_json` with the app data in `data_dir`.
pub fn audit(d2data_json: &Path, data_dir: &Path) -> Result<Vec<Finding>> {
    let templates = load_roll_templates(data_dir.join("roll_templates.json"))?;
    let dictionary = load_game_dictionary(data_dir.join("game_dictionary.json"))?;
    let eng = english_strings(d2data_json)?;

    let mut findings = Vec::new();
    for (layer, dir) in layers(d2data_json) {
        // (kind, en) -> (base, level, ranges) from both app files of this layer.
        let mut app: BTreeMap<(String, String), (String, i32, BTreeSet<(i64, i64)>)> = BTreeMap::new();
        if let Some(l) = dictionary.layers.get(layer) {
            for n in &l.named {
                let e = app.entry((n.0.clone(), n.2.clone())).or_insert_with(|| (n.4.clone(), n.5, BTreeSet::new()));
                for m in &n.7 {
                    add_range(&mut e.2, m.1.into(), m.2.into());
                }
            }
        }
        if let Some(l) = templates.layers.get(layer) {
            for (name, kinds) in l {
                for (kind, rec) in kinds {
                    if !matches!(kind.as_str(), "unique" | "set" | "runeword") {
                        continue;
                    }
                    let e = app
                        .entry((kind.clone(), name.clone()))
                        .or_insert_with(|| (rec.base.clone(), rec.level, BTreeSet::new()));
                    for m in rec.mods.iter().chain(rec.rune_mods.values().flatten()) {
                        add_range(&mut e.2, m.2.into(), m.3.into());
                    }
                }
            }
        }

        let mut groups: IndexMap<(String, String), Vec<Source>> = IndexMap::new();
        for s in sources(&dir, &eng)? {
            groups.entry((s.kind.to_string(), s.name.clone())).or_default().push(s);
        }
        let push = |findings: &mut Vec<Finding>, (kind, name): &(String, String), issue| {
            findings.push(Finding { layer: layer.into(), kind: kind.clone(), name: name.clone(), issue })
        };
        for (id, rows) in &groups {
            let Some((base, level, ranges)) = app.get(id) else {
                if rows.iter().any(|s| s.spawnable) {
                    push(&mut findings, id, Issue::Missing);
                }
                continue;
            };
            // Same-name rows (e.g. a disabled classic Azurewrath): judge the one on the app's base.
            let s = rows
                .iter()
                .find(|s| s.base.as_deref() == Some(base.as_str()))
                .or_else(|| rows.iter().find(|s| s.spawnable))
                .unwrap_or(&rows[0]);
            if let Some(b) = &s.base {
                if !base.is_empty() && b != base {
                    push(&mut findings, id, Issue::BaseCode(b.clone(), base.clone()));
                }
            }
            // The app stores the effective requirement (max with the base item's), so only a
            // lower app level is a real difference.
            if let Some(l) = s.level {
                if *level != 0 && i64::from(*level) < l {
                    push(&mut findings, id, Issue::Level(l, *level));
                }
            }
            for p in &s.props {
                if p.min != p.max && !fixed_shape(&p.code) && !ranges.contains(&(p.min, p.max)) {
                    push(&mut findings, id, Issue::RangeMissing(p.code.clone(), p.min, p.max));
                }
            }
        }
        for id in app.keys() {
            if !groups.contains_key(id) {
                push(&mut findings, id, Issue::Stale);
            }
        }
    }
    Ok(findings)
}

/// `StrSklTabItemN` → the app's skill-tree key (shared with `pricing::SKILL_TREE_RULES`).
const SKILL_TAB_KEYS: &[(&str, &str)] = &[
    ("StrSklTabItem1", "skill_ama_jav"),
    ("StrSklTabItem2", "skill_ama_pass"),
    ("StrSklTabItem3", "skill_ama_bow"),
    ("StrSklTabItem4", "skill_pal_def"),
    ("StrSklTabItem5", "skill_pal_off"),
    ("StrSklTabItem6", "skill_pal_combat"),
    ("StrSklTabItem7", "skill_nec_pb"),
    ("StrSklTabItem8", "skill_nec_curse"),
    ("StrSklTabItem9", "skill_nec_sum"),
    ("StrSklTabItem10", "skill_bar_warcries"),
    ("StrSklTabItem11", "skill_bar_combat"),
    ("StrSklTabItem12", "skill_bar_mastery"),
    ("StrSklTabItem13", "skill_sor_cold"),
    ("StrSklTabItem14", "skill_sor_ltng"),
    ("StrSklTabItem15", "skill_sor_fire"),
    ("StrSklTabItem16", "skill_dru_sum"),
    ("StrSklTabItem17", "skill_dru_shape"),
    ("StrSklTabItem18", "skill_dru_elem"),
    ("StrSklTabItem19", "skill_asn_trap"),
    ("StrSklTabItem20", "skill_asn_shadow"),
    ("StrSklTabItem21", "skill_asn_ma"),
    ("StrSklTabItem22", "skill_warlock_eldritch"),
    ("StrSklTabItem23", "skill_warlock_chaos"),
    ("StrSklTabItem24", "skill_warlock_demon"),
];

/// Game class order; a `skilltab` parameter is `class * 3 + tab`.
const CLASS_ORDER: &[&str] =
    &["Amazon", "Sorceress", "Necromancer", "Paladin", "Barbarian", "Druid", "Assassin", "Warlock"];

/// `skilltab` parameter → (app key, ko template, en template).
pub(crate) fn skill_tabs(d2data_json: &Path, data_dir: &Path) -> Result<BTreeMap<i64, [String; 3]>> {
    let charstats = read_json(&d2data_json.join("charstats.json"))?;
    let grammar = read_json(&data_dir.join("tooltip_grammar.json"))?;
    let mut strings: BTreeMap<String, (String, String)> = BTreeMap::new();
    for t in grammar.get("templates").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(k), Some(ko), Some(en)) = (t.get(0).and_then(Value::as_str), t.pointer("/1/0"), t.pointer("/1/1")) {
            if let (Some(ko), Some(en)) = (ko.as_str(), en.as_str()) {
                strings.insert(k.to_string(), (ko.to_string(), en.to_string()));
            }
        }
    }
    let mut out = BTreeMap::new();
    for row in rows(&charstats) {
        let Some(class) = text(row, "class") else { continue };
        let Some(ci) = CLASS_ORDER.iter().position(|c| *c == class) else { continue };
        for tab in 0..3 {
            let Some(str_key) = text(row, &format!("StrSkillTab{}", tab + 1)) else { continue };
            let key = SKILL_TAB_KEYS.iter().find(|(s, _)| *s == str_key).map(|(_, k)| *k);
            if let (Some(key), Some((ko, en))) = (key, strings.get(str_key)) {
                out.insert(ci as i64 * 3 + tab, [key.to_string(), ko.clone(), en.clone()]);
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Enriched {
    /// `skilltab` bonuses added ("+1-2 to Poison and Bone Skills").
    pub skill_tabs: usize,
    /// `skill` single-skill bonuses added ("+1-2 to Feral Rage").
    pub single_skills: usize,
    /// Existing single-skill templates whose skill name was doubled ("%+d 전투 지시 전투 지시").
    pub templates_fixed: usize,
}

impl Enriched {
    pub fn total(&self) -> usize {
        self.skill_tabs + self.single_skills + self.templates_fixed
    }
}

/// "%+d 전투 지시 전투 지시" → "%+d 전투 지시"; `None` when the name is not doubled.
fn undouble(template: &str, prefix: &str) -> Option<String> {
    let name = template.strip_prefix(prefix)?;
    let words: Vec<&str> = name.split(' ').collect();
    let half = words.len() / 2;
    (words.len() % 2 == 0 && half > 0 && words[..half] == words[half..])
        .then(|| format!("{prefix}{}", words[..half].join(" ")))
}

/// Skill names known to the dictionary from its `skill:`/`oskill:` mods: lowercase en → (en, ko).
fn skill_names(dict: &Value) -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    let layers = dict.get("layers").and_then(Value::as_object).into_iter().flat_map(|l| l.values());
    for entry in layers.flat_map(|l| l.get("named").and_then(Value::as_array).into_iter().flatten()) {
        for m in entry.get(7).and_then(Value::as_array).into_iter().flatten() {
            let (Some(key), Some(ko)) = (m.get(0).and_then(Value::as_str), m.get(3).and_then(Value::as_str)) else {
                continue;
            };
            let Some(en) = key.strip_prefix("skill:").or_else(|| key.strip_prefix("oskill:")) else { continue };
            let ko = undouble(ko, "%+d ").unwrap_or_else(|| ko.to_string());
            if let Some(name) = ko.strip_prefix("%+d ") {
                out.entry(en.to_ascii_lowercase()).or_insert_with(|| (en.to_string(), name.to_string()));
            }
        }
    }
    out
}

/// Returns `game_dictionary.json` with what the original generator dropped or garbled, filled in
/// from d2data: `skilltab` bonuses, variable `skill` bonuses, and doubled skill names in existing
/// single-skill templates. Formatting matches the generator (sorted keys, compact, trailing
/// newline), so untouched entries stay byte-identical.
pub fn enrich(d2data_json: &Path, data_dir: &Path) -> Result<(String, Enriched)> {
    let path = data_dir.join("game_dictionary.json");
    let mut dict = read_json(&path)?;
    let eng = english_strings(d2data_json)?;
    let tabs = skill_tabs(d2data_json, data_dir)?;
    let skills = skill_names(&dict);
    let mut done = Enriched::default();
    for (layer, dir) in layers(d2data_json) {
        let mut wanted: BTreeMap<(String, String), Vec<(bool, Value)>> = BTreeMap::new();
        for s in sources(&dir, &eng)? {
            for p in &s.props {
                let add = match p.code.as_str() {
                    "skilltab" => p
                        .par
                        .and_then(|par| tabs.get(&par))
                        .map(|[key, ko, en]| (true, serde_json::json!([key, p.min, p.max, ko, en]))),
                    "skill" => p.par_text.as_deref().and_then(|n| skills.get(&n.to_ascii_lowercase())).map(|(en, ko)| {
                        let m = serde_json::json!([format!("skill:{en}"), p.min, p.max, format!("%+d {ko}"), format!("%+d to {en}")]);
                        (false, m)
                    }),
                    _ => None,
                };
                if let Some(a) = add {
                    wanted.entry((s.kind.to_string(), s.name.clone())).or_default().push(a);
                }
            }
        }
        let Some(named) = dict.pointer_mut(&format!("/layers/{layer}/named")).and_then(Value::as_array_mut) else {
            continue;
        };
        for entry in named.iter_mut() {
            let id = match (entry.get(0).and_then(Value::as_str), entry.get(2).and_then(Value::as_str)) {
                (Some(kind), Some(en)) => (kind.to_string(), en.to_string()),
                _ => continue,
            };
            let Some(mods) = entry.get_mut(7).and_then(Value::as_array_mut) else { continue };
            for m in mods.iter_mut() {
                if !m.get(0).and_then(Value::as_str).is_some_and(|k| k.starts_with("skill:")) {
                    continue;
                }
                let fixed_ko = m.get(3).and_then(Value::as_str).and_then(|t| undouble(t, "%+d "));
                let fixed_en = m.get(4).and_then(Value::as_str).and_then(|t| undouble(t, "%+d to "));
                if fixed_ko.is_some() || fixed_en.is_some() {
                    if let Some(t) = fixed_ko {
                        m[3] = Value::String(t);
                    }
                    if let Some(t) = fixed_en {
                        m[4] = Value::String(t);
                    }
                    done.templates_fixed += 1;
                }
            }
            for (is_tab, m) in wanted.get(&id).into_iter().flatten() {
                if !mods.iter().any(|x| x.get(0) == m.get(0)) {
                    mods.push(m.clone());
                    if *is_tab {
                        done.skill_tabs += 1;
                    } else {
                        done.single_skills += 1;
                    }
                }
            }
            mods.sort_by(|a, b| {
                let key = |v: &Value| v.get(0).and_then(Value::as_str).unwrap_or("").to_string();
                key(a).cmp(&key(b)).then_with(|| a.to_string().cmp(&b.to_string()))
            });
        }
    }
    let out = serde_json::to_string(&dict).map_err(|source| DataError::Json { path: path.display().to_string(), source })?;
    Ok((out + "\n", done))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Set `D2DATA_JSON` to a d2data checkout's `json/` folder to check the bundled data against it.
    #[test]
    fn bundled_data_matches_d2data_checkout() {
        let Ok(json) = std::env::var("D2DATA_JSON") else { return };
        let data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let findings = audit(Path::new(&json), &data).expect("audit");
        let text: Vec<String> = findings.iter().map(ToString::to_string).collect();
        assert!(findings.is_empty(), "{}", text.join("\n"));
        let (enriched, done) = enrich(Path::new(&json), &data).expect("enrich");
        assert_eq!(done.total(), 0, "game_dictionary.json is behind d2data; run d2data_audit --enrich: {done:?}");
        assert_eq!(enriched.trim_end(), fs::read_to_string(data.join("game_dictionary.json")).unwrap().trim_end());
        // The roll table also needs D2R's skill strings (`strings/skills.json`).
        if let Ok(strings) = std::env::var("D2R_SKILL_STRINGS") {
            let (rebuilt, _) =
                crate::item_rolls::write_into_dictionary(Path::new(&json), Path::new(&strings), &data).expect("rolls");
            assert_eq!(
                rebuilt.trim_end(),
                fs::read_to_string(data.join("game_dictionary.json")).unwrap().trim_end(),
                "game_dictionary.json rolls are behind d2data; run d2data_audit --rolls"
            );
        }
    }

    #[test]
    fn undoubles_single_skill_templates() {
        assert_eq!(undouble("%+d 전투 지시 전투 지시", "%+d ").as_deref(), Some("%+d 전투 지시"));
        assert_eq!(undouble("%+d to Battle Orders Battle Orders", "%+d to ").as_deref(), Some("%+d to Battle Orders"));
        assert_eq!(undouble("%+d 흉포한 격노", "%+d "), None);
        assert_eq!(undouble("%+d 종말 종말", "%+d ").as_deref(), Some("%+d 종말"));
    }

    #[test]
    fn fixed_shape_props_are_not_rolls() {
        for p in ["charged", "*charged", "hit-skill", "gethit-skill", "dmg-fire", "cold-len", "hp/lvl", "dur"] {
            assert!(fixed_shape(p), "{p}");
        }
        for p in ["skilltab", "res-all", "dmg%", "ac", "mag%"] {
            assert!(!fixed_shape(p), "{p}");
        }
    }
}
