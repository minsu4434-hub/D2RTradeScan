//! Builds the `rolls` table of `game_dictionary.json`: the roll ranges of magic affixes, class-item
//! automods and staff mods, so magic and white (base) items can be graded the way uniques are.
//!
//! Sources: [blizzhackers/d2data](https://github.com/blizzhackers/d2data) (MIT) `json/`
//! (`magicprefix`, `magicsuffix`, `automagic`, `armor`, `weapons`, `itemtypes`, `skills`,
//! `skilldesc`), plus D2R's own skill-name strings (`strings/skills.json`, `koKR`/`enUS`) for the
//! current Korean skill names (d2data's Korean strings are the legacy ones: "텔레포트" vs "순간이동").
//!
//! ```text
//! cargo run -p d2r-data --example d2data_audit -- <d2data>/json [data dir] --rolls <strings/skills.json>
//! ```
//!
//! Every mod reuses a ko/en template the dictionary already has for its key, so the app's tooltip
//! matcher reads affix lines exactly like unique-item lines. Properties without a known key (charged
//! skills, elemental damage pairs, per-level stats, ...) are left out.

use crate::d2data_audit::{display, english_strings, int, read_json, rows, skill_tabs, text};
use crate::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// One roll: `[key, low, high, ko template, en template]` (same shape as `GameModSpec`).
pub type RollMod = (String, i32, i32, String, String);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AffixRolls(
    pub String,       // role: "prefix" | "suffix" | "auto"
    pub String,       // English name (pairs with the dictionary's affix entry for Korean)
    pub i32,          // automagic group (0 for prefix/suffix)
    pub Vec<String>,  // include item types
    pub Vec<String>,  // exclude item types
    pub Vec<RollMod>, // mods
);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRolls {
    /// Class skills: `[en, ko, class code]` ("ama", "sor", ..., "war").
    #[serde(default)]
    pub skills: Vec<(String, String, String)>,
    /// Item type → class whose single skills it can roll as staff mods (`orb` → `sor`).
    #[serde(default)]
    pub staffmods: BTreeMap<String, String>,
    /// Base code → automagic group (`pab` → 304: paladin-shield resists).
    #[serde(default)]
    pub auto_groups: BTreeMap<String, i32>,
    #[serde(default)]
    pub affixes: Vec<AffixRolls>,
}

/// d2data property code → app key (as `pricing::item_option_map` names the tooltip line).
const PROP_KEYS: &[(&str, &str)] = &[
    ("hp", "life"),
    ("mana", "mana"),
    ("res-all", "@res"),
    ("res-fire", "fire_res"),
    ("res-cold", "cold_res"),
    ("res-ltng", "light_res"),
    ("res-pois", "poison_res"),
    ("str", "str"),
    ("dex", "dex"),
    ("vit", "vit"),
    ("enr", "energy"),
    ("att", "ar"),
    ("att%", "item_tohit_percent"),
    ("dmg%", "ed"),
    ("ac%", "edef"),
    ("ac", "bonus_def"),
    ("dmg-max", "max_dmg"),
    ("dmg-min", "min_dmg"),
    ("swing1", "ias"),
    ("swing2", "ias"),
    ("swing3", "ias"),
    ("cast1", "fcr"),
    ("cast2", "fcr"),
    ("cast3", "fcr"),
    ("move1", "frw"),
    ("move2", "frw"),
    ("move3", "frw"),
    ("balance1", "fhr"),
    ("balance2", "fhr"),
    ("balance3", "fhr"),
    ("block", "toblock"),
    ("block2", "item_fasterblockrate"),
    ("regen", "hpregen"),
    ("regen-mana", "manarecoverybonus"),
    ("lifesteal", "lifedrainmindam"),
    ("manasteal", "manadrainmindam"),
    ("mag%", "mf"),
    ("gold%", "gf"),
    ("red-dmg", "flat_dr"),
    ("red-mag", "magic_damage_reduction"),
    ("light", "item_lightradius"),
    ("thorns", "item_attackertakesdamage"),
    ("mana-kill", "mana_kill"),
    ("heal-kill", "heal_kill"),
    ("stam", "maxstamina"),
    ("regen-stam", "staminarecoverybonus"),
    ("abs-fire", "item_absorbfire"),
    ("abs-cold", "item_absorbcold"),
    ("abs-ltng", "item_absorblight"),
    ("att-demon", "item_demon_tohit"),
    ("att-undead", "item_undead_tohit"),
    ("dmg-demon", "item_demondamage_percent"),
    ("dmg-undead", "item_undeaddamage_percent"),
    ("pierce-fire", "passive_fire_pierce"),
    ("pierce-cold", "passive_cold_pierce"),
    ("pierce-ltng", "passive_ltng_pierce"),
    ("pierce-pois", "passive_pois_pierce"),
    ("pierce-mag", "passive_mag_pierce"),
    ("pierce-dmg", "passive_dmg_pierce"),
    ("dmg-to-mana", "item_damagetomana"),
    ("ease", "item_req_percent"),
    ("sock", "sockets"),
];

/// Class-skill props (`ama` = "+1 to Amazon Skill Levels") → (app key, dictionary template key).
const CLASS_PROPS: &[(&str, &str, &str)] = &[
    ("ama", "class_skills_ama", "class_ama"),
    ("sor", "class_skills_sor", "class_sor"),
    ("nec", "class_skills_nec", "class_nec"),
    ("pal", "class_skills_pal", "class_pal"),
    ("bar", "class_skills_bar", "class_bar"),
    ("dru", "class_skills_dru", "class_dru"),
    ("ass", "class_skills_asn", "class_ass"),
];

/// Keys whose template comes from `tooltip_grammar.json` (no unique item uses them bare).
const GRAMMAR_TEMPLATES: &[(&str, &str)] = &[("max_dmg", "ModStr1f"), ("min_dmg", "ModStr1g")];

/// Dictionary key → (ko, en) template, from the mods it already carries.
fn templates(dict: &Value, grammar: &Value) -> BTreeMap<String, (String, String)> {
    let mut out = BTreeMap::new();
    let layers = dict.get("layers").and_then(Value::as_object).into_iter().flat_map(|l| l.values());
    for entry in layers.flat_map(|l| l.get("named").and_then(Value::as_array).into_iter().flatten()) {
        for m in entry.get(7).and_then(Value::as_array).into_iter().flatten() {
            if let (Some(k), Some(ko), Some(en)) =
                (m.get(0).and_then(Value::as_str), m.get(3).and_then(Value::as_str), m.get(4).and_then(Value::as_str))
            {
                out.entry(k.to_string()).or_insert_with(|| (ko.to_string(), en.to_string()));
            }
        }
    }
    for t in grammar.get("templates").and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = t.get(0).and_then(Value::as_str) else { continue };
        if let Some((key, _)) = GRAMMAR_TEMPLATES.iter().find(|(_, g)| *g == name) {
            if let (Some(ko), Some(en)) = (t.pointer("/1/0").and_then(Value::as_str), t.pointer("/1/1").and_then(Value::as_str)) {
                out.entry(key.to_string()).or_insert_with(|| (ko.to_string(), en.to_string()));
            }
        }
    }
    out
}

fn types(row: &serde_json::Map<String, Value>, col: &str) -> Vec<String> {
    (1..=7).filter_map(|i| text(row, &format!("{col}{i}")).map(str::to_string)).collect()
}

fn affix_mods(
    row: &serde_json::Map<String, Value>,
    tpl: &BTreeMap<String, (String, String)>,
    tabs: &BTreeMap<i64, [String; 3]>,
) -> Vec<RollMod> {
    let mut out = Vec::new();
    for i in 1..=3 {
        let Some(code) = text(row, &format!("mod{i}code")) else { continue };
        let (Some(lo), Some(hi)) = (int(row, &format!("mod{i}min")), int(row, &format!("mod{i}max"))) else {
            continue;
        };
        let (lo, hi) = (lo.min(hi) as i32, lo.max(hi) as i32);
        let code = code.to_ascii_lowercase();
        let entry = if code == "skilltab" {
            int(row, &format!("mod{i}param")).and_then(|p| tabs.get(&p)).map(|[k, ko, en]| (k.clone(), ko.clone(), en.clone()))
        } else if let Some((_, key, tkey)) = CLASS_PROPS.iter().find(|(c, _, _)| *c == code) {
            tpl.get(*tkey).map(|(ko, en)| (key.to_string(), ko.clone(), en.clone()))
        } else {
            PROP_KEYS
                .iter()
                .find(|(c, _)| *c == code)
                .and_then(|(_, key)| tpl.get(*key).map(|(ko, en)| (key.to_string(), ko.clone(), en.clone())))
        };
        if let Some((key, ko, en)) = entry {
            out.push((key, lo, hi, ko, en));
        }
    }
    out
}

/// D2R skill strings (`[{Key, enUS, koKR}]`) → key → (en, ko).
fn d2r_strings(path: &Path) -> Result<BTreeMap<String, (String, String)>> {
    let v = read_json(path)?;
    let mut out = BTreeMap::new();
    for row in v.as_array().into_iter().flatten() {
        let (Some(k), Some(en), Some(ko)) =
            (row.get("Key").and_then(Value::as_str), row.get("enUS").and_then(Value::as_str), row.get("koKR").and_then(Value::as_str))
        else {
            continue;
        };
        out.insert(k.to_string(), (en.trim().to_string(), ko.trim().to_string()));
    }
    Ok(out)
}

/// Builds the roll table from a d2data `json/` directory and D2R's `strings/skills.json`.
pub fn build(d2data_json: &Path, skill_strings: &Path, data_dir: &Path) -> Result<ItemRolls> {
    let dict = read_json(&data_dir.join("game_dictionary.json"))?;
    let grammar = read_json(&data_dir.join("tooltip_grammar.json"))?;
    let tpl = templates(&dict, &grammar);
    let tabs = skill_tabs(d2data_json, data_dir)?;
    let mut rolls = ItemRolls::default();

    let skilldesc = read_json(&d2data_json.join("skilldesc.json"))?;
    let mut desc_name: BTreeMap<String, String> = BTreeMap::new();
    for row in rows(&skilldesc) {
        if let (Some(d), Some(s)) = (text(row, "skilldesc"), text(row, "str name")) {
            desc_name.insert(d.to_string(), s.to_string());
        }
    }
    let strings = d2r_strings(skill_strings)?;
    for row in rows(&read_json(&d2data_json.join("skills.json"))?) {
        let (Some(class), Some(desc)) = (text(row, "charclass"), text(row, "skilldesc")) else { continue };
        let Some((en, ko)) = desc_name.get(desc).and_then(|s| strings.get(s)) else { continue };
        if !en.is_empty() && !ko.is_empty() {
            rolls.skills.push((en.clone(), ko.clone(), class.to_string()));
        }
    }

    for row in rows(&read_json(&d2data_json.join("itemtypes.json"))?) {
        if let (Some(code), Some(class)) = (text(row, "Code"), text(row, "StaffMods")) {
            rolls.staffmods.insert(code.to_string(), class.to_string());
        }
    }
    for file in ["armor.json", "weapons.json"] {
        for row in rows(&read_json(&d2data_json.join(file))?) {
            if let (Some(code), Some(group)) = (text(row, "code"), int(row, "auto prefix")) {
                if group > 0 {
                    rolls.auto_groups.insert(code.to_string(), group as i32);
                }
            }
        }
    }

    // `Name` is a string key, sometimes misspelled ("of the Colosuss"); the dictionary's affix
    // entries use the displayed English name ("of the Colossus").
    let eng = english_strings(d2data_json)?;
    for (file, role) in [("magicprefix.json", "prefix"), ("magicsuffix.json", "suffix"), ("automagic.json", "auto")] {
        for row in rows(&read_json(&d2data_json.join(file))?) {
            let Some(key) = text(row, "Name") else { continue };
            let name = display(&eng, key);
            // Pre-expansion / disabled rows have spawnable != 1 or frequency <= 0 (blank = 0 in D2R).
            if int(row, "spawnable") != Some(1) || int(row, "frequency").unwrap_or(0) <= 0 {
                continue;
            }
            let mods = affix_mods(row, &tpl, &tabs);
            if mods.is_empty() {
                continue;
            }
            let group = if role == "auto" { int(row, "group").unwrap_or(0) as i32 } else { 0 };
            rolls.affixes.push(AffixRolls(
                role.to_string(),
                name,
                group,
                types(row, "itype"),
                types(row, "etype"),
                mods,
            ));
        }
    }
    Ok(rolls)
}

/// Returns `game_dictionary.json` with its `rolls` table rebuilt (other content untouched).
pub fn write_into_dictionary(d2data_json: &Path, skill_strings: &Path, data_dir: &Path) -> Result<(String, ItemRolls)> {
    let rolls = build(d2data_json, skill_strings, data_dir)?;
    let mut dict = read_json(&data_dir.join("game_dictionary.json"))?;
    if let Some(obj) = dict.as_object_mut() {
        obj.insert("rolls".to_string(), serde_json::to_value(&rolls).unwrap_or_else(|_| json!({})));
    }
    Ok((format!("{}\n", serde_json::to_string(&dict).unwrap_or_default()), rolls))
}
