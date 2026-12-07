//! Key price-driving roll extraction, listing similarity scoring, and skill-key classification (ports `pricing.py`).

use crate::appraisal::listing_tier_gap_with_rolls;
use crate::game_data::{GameData, Spec, is_named_kind};
use crate::model::{Item, Listing};
use crate::text::{compact, fmt_g, number_str, option_display_label, option_key, py_round_i64};
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub const SKILL_TREE_RULES: &[(&str, &str, &[&str])] = &[
    ("skill_warlock_eldritch", "기괴 기술", &["기괴", "eldritch"]),
    ("skill_warlock_demon", "악마 기술", &["악마기술", "demonskills"]),
    ("skill_warlock_chaos", "혼돈 기술", &["혼돈", "chaosskills"]),
    ("skill_sor_fire", "화염 기술", &["화염기술", "fireskills"]),
    ("skill_sor_ltng", "번개 기술", &["번개기술", "lightningskills"]),
    ("skill_sor_cold", "냉기 기술", &["냉기기술", "coldskills"]),
    ("skill_pal_combat", "성기사 전투", &["전투기술성기사", "전투기술팔라딘", "combatskillspaladin"]),
    ("skill_pal_off", "공격 오라", &["공격오라", "offensiveauras"]),
    ("skill_pal_def", "방어 오라", &["방어오라", "defensiveauras"]),
    ("skill_ama_bow", "활과 쇠뇌", &["활과쇠뇌", "bowandcrossbow"]),
    ("skill_ama_pass", "지속효과", &["지속효과", "passiveandmagic"]),
    ("skill_ama_jav", "창과 투창", &["창과투창", "투창과창", "javelinandspear"]),
    ("skill_asn_trap", "덫 기술", &["덫기술", "덫암살자", "traps"]),
    ("skill_asn_shadow", "그림자 단련", &["그림자단련", "shadowdisciplines"]),
    ("skill_asn_ma", "무술", &["무술", "martialarts"]),
    ("skill_nec_curse", "저주", &["저주", "curses"]),
    ("skill_nec_pb", "독과 뼈", &["독과뼈", "poisonandbone"]),
    ("skill_nec_sum", "강령 소환", &["소환기술강령", "소환기술네크", "summoningskillsnecromancer"]),
    ("skill_bar_combat", "야만 전투", &["전투기술야만", "전투기술바바", "combatskillsbarbarian"]),
    ("skill_bar_warcries", "함성", &["함성기술", "함성야만", "함성바바", "warcries"]),
    ("skill_bar_mastery", "전투 숙련", &["전투숙련", "combatmasteries", "masteries"]),
    ("skill_dru_sum", "드루 소환", &["소환기술드루", "summoningskillsdruid"]),
    ("skill_dru_shape", "변신 기술", &["변신기술", "shapeshifting"]),
    ("skill_dru_elem", "원소 기술", &["원소기술", "elementalskills", "elemental"]),
];

pub const CLASS_SKILL_RULES: &[(&str, &str, &[&str])] = &[
    ("class_skills_warlock", "악마술사 스킬", &["악마술사", "악마손사", "악마술", "warlock"]),
    ("class_skills_sor", "원소술사 스킬", &["원소술사", "소서리스", "sorceress"]),
    ("class_skills_pal", "성기사 스킬", &["성기사", "팔라딘", "paladin"]),
    ("class_skills_nec", "강령술사 스킬", &["강령술사", "네크로맨서", "necromancer"]),
    ("class_skills_dru", "드루이드 스킬", &["드루이드", "druid"]),
    ("class_skills_bar", "야만용사 스킬", &["야만용사", "바바리안", "barbarian"]),
    ("class_skills_asn", "암살자 스킬", &["암살자", "어쌔신", "assassin"]),
    ("class_skills_ama", "아마존 스킬", &["아마존", "마존", "amazon"]),
];

/// Tree names too short to match as substrings ("검 숙련" is a single skill, not Masteries).
const EXACT_TREE_LABELS: &[(&str, &str)] =
    &[("함성", "skill_bar_warcries"), ("숙련", "skill_bar_mastery"), ("덫", "skill_asn_trap")];

type ClassChoice = (&'static [&'static str], &'static str);

/// Tree labels shared by two classes (compact ko / en forms) and the class words that settle them.
const SHARED_TREE_LABELS: &[(&[&str], &[ClassChoice])] = &[
    (
        &["소환기술", "summoningskills"],
        &[
            (&["강령술사", "네크로맨서", "necromancer"], "skill_nec_sum"),
            (&["드루이드", "druid"], "skill_dru_sum"),
        ],
    ),
    (
        &["전투기술", "combatskills"],
        &[
            (&["성기사", "팔라딘", "paladin"], "skill_pal_combat"),
            (&["야만용사", "바바리안", "barbarian"], "skill_bar_combat"),
        ],
    ),
];

const INDIVIDUAL_SKILL_EXCLUSIONS: &[&str] = &[
    "전투의함성",
    "battlecry",
    "전투지시",
    "battleorders",
    "전투명령",
    "battlecommand",
];

pub const SIGNED_MAGNITUDE_KEYS: &[&str] = &[
    "passive_pois_pierce",
    "passive_ltng_pierce",
    "passive_cold_pierce",
    "passive_fire_pierce",
    "passive_mag_pierce",
    "passive_dmg_pierce",
];

const IGNORED_NON_ROLL: &[&str] = &["level", "durability", "qty", "한손피해", "양손피해", "투척피해"];

static STRIP_NUM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[+\-−]?\d+").unwrap());

pub fn canonical_check_alias(key: &str) -> &str {
    match key {
        "item_fasterattackrate" => "ias",
        "item_fastercastrate" => "fcr",
        "item_fasterhitrecovery" | "item_fastergethitrate" => "fhr",
        "item_fastermovevelocity" => "frw",
        "manarecoverybonus" => "mana_regen",
        "item_normaldamage" => "dmg",
        "item_magicbonus" => "mf",
        "item_goldbonus" => "gf",
        "item_crushingblow" => "cb",
        "class_sor" => "class_skills_sor",
        "class_pal" => "class_skills_pal",
        "class_ama" => "class_skills_ama",
        "class_asn" | "class_ass" => "class_skills_asn",
        "class_nec" => "class_skills_nec",
        "class_bar" => "class_skills_bar",
        "class_dru" => "class_skills_dru",
        "class_warlock" | "class_war" => "class_skills_warlock",
        other => other,
    }
}

pub fn class_skill_key(text: &str, context: &str) -> String {
    let blob = STRIP_NUM_RE.replace_all(&compact(text), "").into_owned();
    if INDIVIDUAL_SKILL_EXCLUSIONS.iter().any(|ex| blob.contains(ex)) {
        return format!("staffmod:{blob}");
    }
    if let Some((_, key)) = EXACT_TREE_LABELS.iter().find(|(label, _)| blob == *label) {
        return (*key).to_string();
    }
    // "소환 기술" / "전투 기술" exist for two classes: decide by the class named in the tooltip,
    // never by whichever other tree happens to appear in it first.
    let bare = blob.strip_prefix("to").unwrap_or(&blob);
    if let Some((_, choices)) = SHARED_TREE_LABELS.iter().find(|(label, _)| label.contains(&bare)) {
        let cblob = compact(context);
        if let Some((_, key)) = choices.iter().find(|(classes, _)| classes.iter().any(|c| cblob.contains(c))) {
            return (*key).to_string();
        }
    }
    for (key, _, needles) in SKILL_TREE_RULES {
        if needles.iter().any(|n| blob.contains(n)) {
            return (*key).to_string();
        }
    }
    for (key, _, needles) in CLASS_SKILL_RULES {
        if needles.iter().any(|n| blob.contains(n)) {
            return (*key).to_string();
        }
    }
    if !context.is_empty() {
        let cblob = STRIP_NUM_RE.replace_all(&compact(context), "").into_owned();
        for (key, _, needles) in SKILL_TREE_RULES {
            if needles.iter().any(|n| cblob.contains(n)) {
                return (*key).to_string();
            }
        }
        for (key, _, needles) in CLASS_SKILL_RULES {
            if needles.iter().any(|n| cblob.contains(n)) {
                return (*key).to_string();
            }
        }
    }
    "class_skills".to_string()
}

pub fn is_skill_key(key: &str) -> bool {
    key == "class_skills" || key.starts_with("skill_") || key.starts_with("class_skills")
}

pub fn roll_weight(key: &str) -> Option<f64> {
    if SKILL_TREE_RULES.iter().any(|(k, _, _)| *k == key)
        || CLASS_SKILL_RULES.iter().any(|(k, _, _)| *k == key)
    {
        return Some(3.5);
    }
    match key {
        "skills" => Some(3.6),
        "class_skills" | "dmg" | "aura" | "oskill:Battle Orders"
        | "passive_ltng_pierce" | "passive_cold_pierce" | "passive_fire_pierce" => Some(3.5),
        "fcr" => Some(3.4),
        "oskill" | "sockets" | "bonus_def" => Some(3.2),
        "@res" => Some(3.1),
        "all_stats" => Some(2.9),
        "cb" | "ias" | "mf" | "ed" | "dr"
        | "passive_ltng_mastery" | "passive_cold_mastery" | "passive_fire_mastery" => Some(3.0),
        "max_dmg" => Some(2.8),
        "life" => Some(2.7),
        "frw" => Some(2.6),
        "str" | "edef" => Some(2.5),
        "dex" | "cold_res" | "fire_res" | "light_res" => Some(2.4),
        "min_dmg" | "poison_res" | "vit" | "max_res" => Some(2.2),
        "fhr" => Some(2.1),
        "def" => Some(2.0),
        "gf" => Some(1.8),
        "mana" | "lifedrainmindam" => Some(1.7),
        // Same as the unknown-key default the golden Uber Jewel / Annihilus grades were set with.
        "item_addexperience" | "item_reducedprices" => Some(1.5),
        "ar" => Some(1.6),
        "manadrainmindam" => Some(1.5),
        "passive_pois_pierce" | "flat_dr" | "magic_damage_reduction" => Some(1.0),
        "heal_kill" => Some(0.9),
        "mana_kill" | "energy" => Some(0.8),
        _ => None,
    }
}

pub fn short_label(key: &str, fallback: &str) -> String {
    if let Some((_, lbl, _)) = SKILL_TREE_RULES.iter().find(|(k, _, _)| *k == key) {
        return (*lbl).to_string();
    }
    if let Some((_, lbl, _)) = CLASS_SKILL_RULES.iter().find(|(k, _, _)| *k == key) {
        return (*lbl).to_string();
    }
    let static_lbl = match key {
        "ias" => Some("공속"),
        "dmg" => Some("피해"),
        "max_dmg" => Some("최대 피해"),
        "min_dmg" => Some("최소 피해"),
        "cb" => Some("강타"),
        "fcr" => Some("패캐"),
        "mf" => Some("매찬"),
        "gf" => Some("골찬"),
        "@res" => Some("올레"),
        "all_stats" => Some("모든 능력치"),
        "ed" => Some("증뎀"),
        "edef" => Some("방증"),
        "bonus_def" => Some("추방"),
        "def" => Some("방어"),
        "dr" => Some("피감"),
        "fhr" => Some("패힛"),
        "frw" => Some("달려"),
        "ar" => Some("명중"),
        "life" => Some("생명"),
        "mana" => Some("마나"),
        "str" => Some("힘"),
        "dex" => Some("민첩"),
        "vit" => Some("활력"),
        "energy" => Some("마력"),
        "sockets" => Some("홈"),
        "skills" => Some("올스킬"),
        "class_skills" => Some("직업스킬"),
        "aura" => Some("오라"),
        "oskill:Battle Orders" => Some("전투 지시(BO)"),
        "heal_kill" => Some("적처생"),
        "mana_kill" => Some("적처마"),
        "flat_dr" => Some("물피감"),
        "magic_damage_reduction" => Some("마피감"),
        "passive_pois_pierce" => Some("독깎"),
        "passive_ltng_pierce" => Some("라깎"),
        "passive_cold_pierce" => Some("냉깎"),
        "passive_fire_pierce" => Some("화깎"),
        "passive_mag_pierce" => Some("마깎"),
        "passive_dmg_pierce" => Some("물깎"),
        "passive_ltng_mastery" => Some("라피"),
        "passive_cold_mastery" => Some("냉피"),
        "passive_fire_mastery" => Some("화피"),
        "passive_mag_mastery" => Some("마법피"),
        "cold_res" => Some("냉저"),
        "fire_res" => Some("화저"),
        "light_res" => Some("번저"),
        "poison_res" => Some("독저"),
        "lifedrainmindam" => Some("라흡"),
        "manadrainmindam" => Some("마흡"),
        "mana_regen" => Some("마나 재생"),
        "item_addexperience" => Some("경험치 획득량"),
        "item_reducedprices" => Some("상점 할인"),
        _ => None,
    };
    if let Some(s) = static_lbl {
        return s.to_string();
    }
    if let Some(s) = option_display_label(key) {
        return s.to_string();
    }
    if !fallback.is_empty() {
        fallback.to_string()
    } else {
        key.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyRoll {
    pub key: String,
    pub label: String,
    pub value: f64,
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub unit: String,
    pub weight: f64,
}

impl KeyRoll {
    pub fn pct(&self) -> Option<f64> {
        let (lo, hi) = (self.low?, self.high?);
        if hi <= lo {
            return None;
        }
        let v = if SIGNED_MAGNITUDE_KEYS.contains(&self.key.as_str()) {
            self.value.abs()
        } else {
            self.value
        };
        Some(((v - lo) / (hi - lo)).clamp(0.0, 1.0))
    }

    pub fn fmt_value(&self) -> String {
        if SIGNED_MAGNITUDE_KEYS.contains(&self.key.as_str()) && self.value > 0.0 {
            format!("-{}{}", fmt_g(self.value), self.unit)
        } else {
            format!("{}{}", fmt_g(self.value), self.unit)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchScore {
    pub similarity: Option<i64>,
    pub matched_count: usize,
    pub total_key: usize,
    pub same_base: Option<bool>,
    pub roll_text: String,
    #[serde(default)]
    pub tier_note: String,
}

const KO_TREE_NAMES: &[&str] = &[
    "공격오라", "방어오라", "함성", "저주", "무술", "그림자단련", "전투숙련", "독과뼈",
    "창과투창", "활과쇠뇌", "지속효과", "변신기술", "덫",
];
const EN_TREE_NAMES: &[&str] = &[
    "traps (", "curses (", "warcries (", "martial arts (", "shadow disciplines (",
    "offensive auras (", "defensive auras (",
];

/// A single class skill line ("+3 전장의 함성 (야만용사 전용)" = War Cry), never its skill tree.
/// A bare tree name in that shape ("+2 함성 (야만용사 전용)") is still the tree.
pub fn is_individual_skill_line(label: &str) -> bool {
    if !crate::text::is_single_skill_line(label) {
        return false;
    }
    let low = label.to_lowercase();
    let head = compact(label.split('(').next().unwrap_or(""));
    let name = STRIP_NUM_RE.replace_all(&head, "");
    let name = name.strip_prefix("to").unwrap_or(&name);
    !KO_TREE_NAMES.contains(&name)
        && !EXACT_TREE_LABELS.iter().any(|(t, _)| *t == name)
        && !EN_TREE_NAMES.iter().any(|t| low.contains(t))
}

/// The option key `item_option_map` gives a tooltip row label (`None`: not an option).
pub fn option_row_key(label: &str, item_raw: &str) -> Option<String> {
    let ko_trees = KO_TREE_NAMES;
    let en_trees = EN_TREE_NAMES;
    let skip_prefixes = ["필요힘", "필요민첩", "대상의", "악마에게", "언데드에게", "한손피해", "양손피해"];
    let c = compact(label);
    let low = label.to_lowercase();
    // Base shield header "막기 확률: 70%" (the affix reads "막기 확률 20% 증가").
    if c.starts_with("막기확률") && label.contains(':') {
        return None;
    }
    let k: String = if c.starts_with("적의독저항") || low.contains("enemy poison resistance") {
        "passive_pois_pierce".to_string()
    } else if c.starts_with("적의번개저항") || low.contains("enemy lightning resistance") {
        "passive_ltng_pierce".to_string()
    } else if c.starts_with("적의냉기저항") || low.contains("enemy cold resistance") {
        "passive_cold_pierce".to_string()
    } else if c.starts_with("적의화염저항") || low.contains("enemy fire resistance") {
        "passive_fire_pierce".to_string()
    } else if c.starts_with("적마법저항") || low.contains("enemy magic resistance") {
        "passive_mag_pierce".to_string()
    } else if c.starts_with("적물리피해저항") || low.contains("enemy physical damage resistance") {
        "passive_dmg_pierce".to_string()
    } else if c.contains("번개기술피해") || low.contains("lightning skill damage") {
        "passive_ltng_mastery".to_string()
    } else if c.contains("냉기기술피해") || low.contains("cold skill damage") {
        "passive_cold_mastery".to_string()
    } else if c.contains("화염기술피해") || low.contains("fire skill damage") {
        "passive_fire_mastery".to_string()
    } else if c.contains("마법기술피해") || low.contains("magic skill damage") {
        "passive_mag_mastery".to_string()
    } else if c.contains("독기술피해") || low.contains("poison skill damage") {
        "passive_pois_mastery".to_string()
    } else if c == "추가방어력" || (low.starts_with('+') && low.contains("defense") && !low.contains('%')) {
        "bonus_def".to_string()
    } else if c == "적처치시생명력" {
        "heal_kill".to_string()
    } else if c == "적처치시마나" {
        "mana_kill".to_string()
    } else if c.contains("전투지시") || low.contains("battle orders") {
        "oskill:Battle Orders".to_string()
    } else if c.contains("전투명령") || low.contains("battle command") {
        "oskill:Battle Command".to_string()
    } else if c.contains("전투의함성") || low.contains("battle cry") {
        "oskill:Battle Cry".to_string()
    } else if is_individual_skill_line(label) {
        // "+3 전장의 함성 (야만용사 전용)" is War Cry, not the Warcries tree ("함성").
        option_key(label)
    } else if ((c.contains("기술")
        && (c.contains("전용")
            || c.contains("레벨")
            || c.ends_with("기술")
            || STRIP_NUM_RE.replace_all(&c, "").ends_with("기술")
            || label.contains("기술+")
            || label.contains("기술 +")))
        || (low.contains("skill") && !low.contains("all skills") && !low.contains("skill damage"))
        || ko_trees.iter().any(|t| c.contains(t))
        || en_trees.iter().any(|t| low.contains(t)))
        && !c.starts_with("모든기술")
    {
        class_skill_key(label, item_raw)
    } else if c.contains("생명력흡수") || low.contains("life stolen") {
        "lifedrainmindam".to_string()
    } else if c.contains("마나흡수") || low.contains("mana stolen") {
        "manadrainmindam".to_string()
    } else if skip_prefixes.iter().any(|p| c.starts_with(p)) {
        return None;
    } else {
        option_key(label)
    };
    Some(k)
}

pub fn item_option_map(item: &Item) -> (IndexMap<String, f64>, IndexMap<String, String>) {
    let (values, units, _) = item_option_map_with_all(item);
    (values, units)
}

fn item_option_map_with_all(
    item: &Item,
) -> (IndexMap<String, f64>, IndexMap<String, String>, IndexMap<String, Vec<f64>>) {
    let mut values: IndexMap<String, f64> = IndexMap::new();
    let mut units: IndexMap<String, String> = IndexMap::new();
    let mut all_vals: IndexMap<String, Vec<f64>> = IndexMap::new();

    for row in &item.options {
        let label = &row[0];
        let raw_val = &row[1];
        let unit = &row[2];
        let Some(val) = number_str(raw_val) else {
            continue;
        };
        if label.contains("캐릭터 레벨에 비례") || label.contains("Based on Character Level") {
            continue;
        }
        let Some(k_owned) = option_row_key(label, &item.raw) else {
            continue;
        };
        let k = canonical_check_alias(&k_owned).to_string();
        all_vals.entry(k.clone()).or_default().push(val);
        if is_skill_key(&k) {
            let cur = values.get(&k).copied().unwrap_or(0.0);
            values.insert(k.clone(), cur.max(val));
        } else {
            values.entry(k.clone()).or_insert(val);
        }
        units.entry(k).or_insert_with(|| unit.clone());
    }

    if item.options.is_empty() && item.raw.is_empty() {
        for (k, rec) in &item.option_checks {
            if rec.status == "variable" {
                if let Some(v) = rec.value {
                    let ck = canonical_check_alias(k).to_string();
                    all_vals.entry(ck.clone()).or_default().push(v as f64);
                    values.insert(ck.clone(), v as f64);
                    units.entry(ck).or_insert_with(|| rec.unit.clone());
                }
            }
        }
    }
    (values, units, all_vals)
}

pub fn canonical_specs(item: &Item, game: &GameData) -> Option<IndexMap<String, Spec>> {
    if !is_named_kind(&item.kind) {
        return None;
    }
    let ident = game.identity_for(&item.kind, &item.ko, &item.en)?;
    let bcode = if !item.base.is_empty() {
        game.base_code(item.base.split('/').next().unwrap_or("").trim(), false)
            .unwrap_or_default()
    } else {
        String::new()
    };
    let mut specs = IndexMap::new();
    for s in game.specs(&ident, &bcode, item.sockets) {
        if !s.fixed() {
            specs.insert(s.key.clone(), s);
        }
    }
    if specs.is_empty() { None } else { Some(specs) }
}

pub fn item_key_rolls(item: &Item, game: &GameData) -> Vec<KeyRoll> {
    let (values, units, all_vals) = item_option_map_with_all(item);
    let specs = canonical_specs(item, game);
    let mut out: Vec<KeyRoll> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    if let Some(ref sp_map) = specs {
        for (key, spec) in sp_map {
            let ck = canonical_check_alias(key).to_string();
            let mut val = values.get(&ck).copied().or_else(|| values.get(key).copied());
            // Prefer the reading the game-table validator already matched to this exact spec template
            // (e.g. Phoenix "원거리 공격 방어력 +400" -> armorclass_vs_missile), before any generic
            // label fallback that could collide with base stats like "방어력: 148".
            if val.is_none() {
                val = item
                    .option_checks
                    .get(key)
                    .filter(|c| c.status == "variable")
                    .and_then(|c| c.value)
                    .map(f64::from);
            }
            if val.is_none() {
                let lbl = spec.label();
                let opt_k = option_key(&lbl);
                let exact_alias = crate::text::OPTIONS
                    .iter()
                    .find(|(k, _)| *k == opt_k)
                    .is_some_and(|(_, aliases)| aliases.iter().any(|a| compact(a) == compact(&lbl)));
                const COLLISION_KEYS: &[&str] = &[
                    "def", "dmg", "life", "mana", "ar", "str", "dex", "vit", "energy", "ed", "edef",
                    "cold_res", "fire_res", "light_res", "poison_res", "@res",
                ];
                if exact_alias || !COLLISION_KEYS.contains(&opt_k.as_str()) {
                    val = values.get(&opt_k).copied();
                }
            }
            // Disambiguate duplicate option keys (e.g. Grief's base "한손 피해: 24" vs roll "피해 +375"):
            // if the first row falls outside [spec.low, spec.high] but another row for the same key is in range, pick it.
            if let Some(v) = val {
                let lo = spec.low as f64;
                let hi = spec.high as f64;
                let mag = |x: f64| if SIGNED_MAGNITUDE_KEYS.contains(&ck.as_str()) { x.abs() } else { x };
                if hi > lo && !(lo..=hi).contains(&mag(v)) {
                    let cands = all_vals.get(&ck).or_else(|| all_vals.get(key));
                    if let Some(list) = cands {
                        if let Some(&in_range) = list.iter().find(|&&x| (lo..=hi).contains(&mag(x))) {
                            val = Some(in_range);
                        }
                    }
                }
            }
            let Some(v) = val else {
                continue;
            };
            let w = roll_weight(&ck)
                .or_else(|| roll_weight(key))
                .unwrap_or(1.5);
            let unit = if !spec.unit().is_empty() {
                spec.unit().to_string()
            } else {
                units.get(&ck).cloned().unwrap_or_default()
            };
            out.push(KeyRoll {
                key: ck.clone(),
                label: short_label(&ck, &spec.label()),
                value: v,
                low: Some(spec.low as f64),
                high: Some(spec.high as f64),
                unit,
                weight: w,
            });
            seen.insert(ck);
        }
    }

    if matches!(item.kind.as_str(), "unique" | "set") && out.is_empty() {
        if let Some(&v) = values.get("def") {
            out.push(KeyRoll {
                key: "def".to_string(),
                label: short_label("def", ""),
                value: v,
                low: None,
                high: None,
                unit: String::new(),
                weight: roll_weight("def").unwrap_or(2.0),
            });
            seen.insert("def".to_string());
        }
    }

    // Magic / base items: lines the roll table matched (magic affixes, automods, staff mods).
    if !is_named_kind(&item.kind) {
        for (k, c) in &item.option_checks {
            let Some(v) = c.value.filter(|_| c.status == "variable" && c.min < c.max) else {
                continue;
            };
            // The same line as the label rules read it ("+3 순간이동 (원소술사 전용)"). Keep the label
            // rules' key where listings use it ("oskill:Battle Orders"); hide that line's own label
            // key, but never another stat's key.
            let rk = crate::model::parse_option(&c.raw)
                .and_then(|row| option_row_key(&row[0], &item.raw))
                .map(|r| canonical_check_alias(&r).to_string());
            let ck = canonical_check_alias(k).to_string();
            let key = match rk {
                Some(ref r) if r.starts_with("oskill:") && ck.starts_with("skill:") => r.clone(),
                _ => ck,
            };
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(r) = rk {
                let is_stat = crate::text::OPTIONS.iter().any(|(o, _)| *o == r) || roll_weight(&r).is_some();
                if r == key || !is_stat {
                    seen.insert(r);
                }
            }
            let ck = key;
            let weight = roll_weight(&ck).unwrap_or(if ck.starts_with("skill:") { 3.0 } else { 1.5 });
            out.push(KeyRoll {
                key: ck.clone(),
                label: short_label(&ck, &c.label),
                value: v as f64,
                low: Some(c.min as f64),
                high: Some(c.max as f64),
                unit: c.unit.clone(),
                weight,
            });
        }
    }

    if !is_named_kind(&item.kind) {
        let non_def_count = values
            .keys()
            .filter(|k| {
                !IGNORED_NON_ROLL.contains(&k.as_str())
                    && k.as_str() != "def"
                    && !k.starts_with("필요")
                    && !k.starts_with("착용")
            })
            .count();
        for (k, &val) in &values {
            if seen.contains(k)
                || IGNORED_NON_ROLL.contains(&k.as_str())
                || k.starts_with("필요")
                || k.starts_with("착용")
            {
                continue;
            }
            if k == "def" && non_def_count >= 2 {
                continue;
            }
            let w = roll_weight(k).unwrap_or(1.2);
            out.push(KeyRoll {
                key: k.clone(),
                label: short_label(k, ""),
                value: val,
                low: None,
                high: None,
                unit: units.get(k).cloned().unwrap_or_default(),
                weight: w,
            });
            seen.insert(k.clone());
        }
    }

    out.sort_by(|a, b| b.weight.total_cmp(&a.weight).then_with(|| a.key.cmp(&b.key)));
    out
}

pub fn roll_grade(key_rolls: &[KeyRoll]) -> (Option<i64>, &'static str) {
    let mut num = 0.0;
    let mut den = 0.0;
    for kr in key_rolls {
        if let Some(p) = kr.pct() {
            num += p * kr.weight;
            den += kr.weight;
        }
    }
    if den <= 0.0 {
        return (None, "");
    }
    let pct = py_round_i64(100.0 * num / den);
    let tier = if pct >= 90 {
        "으뜸급"
    } else if pct >= 75 {
        "최상급"
    } else if pct >= 55 {
        "상급"
    } else if pct >= 35 {
        "중급"
    } else {
        "하급"
    };
    (Some(pct), tier)
}

pub fn json_val_as_f64(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        serde_json::Value::String(s) => number_str(s),
        serde_json::Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

pub fn json_val_truthy(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Null => false,
        serde_json::Value::Array(a) => !a.is_empty(),
        serde_json::Value::Object(m) => !m.is_empty(),
    }
}

pub fn listing_val(listing: &Listing, key: &str) -> Option<f64> {
    if let Some(v) = listing.options.get(key) {
        return json_val_as_f64(v);
    }
    let alts: &[&str] = match key {
        "ias" => &["item_fasterattackrate"],
        "fcr" => &["item_fastercastrate"],
        "fhr" => &["item_fasterhitrecovery"],
        "frw" => &["item_fastermovevelocity"],
        "mf" => &["item_magicbonus"],
        "gf" => &["item_goldbonus"],
        "dmg" => &["item_normaldamage"],
        "cb" => &["item_crushingblow"],
        "oskill:Battle Orders" => &["oskill", "전투지시"],
        "passive_pois_pierce" => &["적의독저항"],
        "bonus_def" => &["추가방어력"],
        "heal_kill" => &["적처치시생명력"],
        _ => &[],
    };
    for a in alts {
        if let Some(v) = listing.options.get(*a) {
            return json_val_as_f64(v);
        }
    }
    None
}

pub fn format_listing_rolls(listing: &Listing, key_rolls: &[KeyRoll]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for kr in key_rolls {
        let Some(v) = listing_val(listing, &kr.key) else {
            continue;
        };
        seen.insert(kr.key.clone());
        let disp = if SIGNED_MAGNITUDE_KEYS.contains(&kr.key.as_str()) && v != 0.0 {
            format!("-{}{}", fmt_g(v.abs()), kr.unit)
        } else {
            format!("{}{}", fmt_g(v), kr.unit)
        };
        parts.push(format!("{} {disp}", kr.label));
        if parts.len() >= 6 {
            break;
        }
    }
    if parts.len() < 6 {
        let pct_keys = [
            "ias", "fcr", "mf", "gf", "ed", "edef", "dr", "fhr", "frw", "cold_res", "fire_res",
            "light_res", "poison_res", "passive_pois_pierce", "lifedrainmindam", "manadrainmindam",
        ];
        let mut cands: Vec<(f64, String, f64)> = Vec::new();
        for (k, v) in &listing.options {
            if seen.contains(k)
                || matches!(k.as_str(), "ethereal" | "superior" | "level" | "durability" | "qty" | "def")
                || (is_named_kind(&listing.kind) && k == "sockets")
            {
                continue;
            }
            let Some(w) = roll_weight(k) else {
                continue;
            };
            let Some(nv) = json_val_as_f64(v) else {
                continue;
            };
            if nv == 0.0 {
                continue;
            }
            cands.push((w, k.clone(), nv));
        }
        cands.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.total_cmp(&a.2))
        });
        for (_, k, nv) in cands.into_iter().take(6 - parts.len()) {
            let unit = if pct_keys.contains(&k.as_str()) { "%" } else { "" };
            parts.push(format!("{} {}{unit}", short_label(&k, ""), fmt_g(nv)));
        }
    }
    parts.join(" · ")
}

pub fn score_listing(listing: &Listing, item: &Item, key_rolls: &[KeyRoll]) -> MatchScore {
    let roll_text = format_listing_rolls(listing, key_rolls);
    let tier_gap = listing_tier_gap_with_rolls(listing, item, key_rolls);
    let tier_note = tier_gap.as_ref().map(|g| g.reason.clone()).unwrap_or_default();

    let mut same_base: Option<bool> = None;
    if item.kind == "runeword" && !item.base.is_empty() {
        let my_bases: BTreeSet<String> = item
            .base
            .split('/')
            .map(compact)
            .filter(|s| !s.is_empty())
            .collect();
        if !listing.base.is_empty() {
            same_base = Some(my_bases.contains(&compact(&listing.base)));
        } else if !listing.names.is_empty() {
            same_base = Some(listing.names.iter().any(|n| my_bases.contains(&compact(n))));
        }
    }

    if key_rolls.is_empty() {
        if same_base == Some(true) {
            let base_score = tier_gap.as_ref().map(|g| 85.min(g.cap)).unwrap_or(85);
            return MatchScore {
                similarity: Some(base_score),
                matched_count: 0,
                total_key: 0,
                same_base: Some(true),
                roll_text,
                tier_note,
            };
        }
        return MatchScore {
            similarity: None,
            matched_count: 0,
            total_key: 0,
            same_base,
            roll_text,
            tier_note,
        };
    }

    let my_skills: BTreeSet<&str> = key_rolls
        .iter()
        .filter(|kr| is_skill_key(&kr.key))
        .map(|kr| kr.key.as_str())
        .collect();
    let l_skills: BTreeSet<&str> = listing
        .options
        .iter()
        .filter(|(k, v)| is_skill_key(k) && json_val_as_f64(v).unwrap_or(0.0) > 0.0)
        .map(|(k, _)| k.as_str())
        .collect();
    if !my_skills.is_empty() && !l_skills.is_empty() && my_skills.is_disjoint(&l_skills) {
        return MatchScore {
            similarity: None,
            matched_count: 0,
            total_key: key_rolls.len(),
            same_base,
            roll_text,
            tier_note: "다른 직업/트리 스킬".to_string(),
        };
    }

    let mut sim_num = 0.0;
    let mut sim_den = 0.0;
    let mut matched = 0usize;
    let mut matched_major = false;
    let has_major = key_rolls.iter().any(|kr| kr.weight >= 2.5);

    for kr in key_rolls {
        let Some(lv) = listing_val(listing, &kr.key) else {
            continue;
        };
        matched += 1;
        if kr.weight >= 2.5 {
            matched_major = true;
        }
        let mv = if SIGNED_MAGNITUDE_KEYS.contains(&kr.key.as_str()) {
            kr.value.abs()
        } else {
            kr.value
        };
        let cv = if SIGNED_MAGNITUDE_KEYS.contains(&kr.key.as_str()) {
            lv.abs()
        } else {
            lv
        };
        let span = match (kr.low, kr.high) {
            (Some(lo), Some(hi)) if hi > lo => hi - lo,
            _ => mv.abs().max(10.0),
        };
        let dist = (cv - mv).abs() / span.max(1.0);
        let stat_sim = (1.0 - dist).max(0.0);
        sim_num += stat_sim * kr.weight;
        sim_den += kr.weight;
    }

    if sim_den <= 0.0 {
        return MatchScore {
            similarity: None,
            matched_count: 0,
            total_key: key_rolls.len(),
            same_base,
            roll_text,
            tier_note,
        };
    }

    let total_w: f64 = key_rolls.iter().map(|kr| kr.weight).sum();
    let coverage = if total_w > 0.0 { sim_den / total_w } else { 1.0 };
    if is_named_kind(&item.kind) && has_major && (!matched_major || coverage < 0.35) {
        return MatchScore {
            similarity: None,
            matched_count: matched,
            total_key: key_rolls.len(),
            same_base,
            roll_text,
            tier_note,
        };
    }

    let mut score = 100.0 * (sim_num / sim_den);
    if key_rolls.len() >= 2 && coverage < 1.0 {
        if is_named_kind(&item.kind) {
            score *= 0.70 + 0.30 * coverage;
        } else {
            score *= 0.55 + 0.45 * coverage;
        }
    }
    if has_major && !matched_major {
        score = score.min(75.0);
    }
    if same_base == Some(false) {
        score = (score - 12.0).max(0.0);
    }
    if let Some(eth_v) = listing.options.get("ethereal") {
        if json_val_truthy(eth_v) != item.ethereal {
            score = (score - 15.0).max(0.0);
        }
    }
    if let Some(ref tg) = tier_gap {
        score = score.min(tg.cap as f64);
    }
    MatchScore {
        similarity: Some(py_round_i64(score)),
        matched_count: matched,
        total_key: key_rolls.len(),
        same_base,
        roll_text,
        tier_note,
    }
}

fn fmt_commas(v: f64) -> String {
    let n = py_round_i64(v);
    let neg = n < 0;
    let s = n.abs().to_string();
    let b = s.as_bytes();
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    for (i, &ch) in b.iter().enumerate() {
        if i > 0 && (b.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch as char);
    }
    out
}

/// Market segment label of a listing: "래더 SC 판매 완료" etc.
fn segment_tag(r: &Listing) -> String {
    let side_lbl = match r.side.as_str() {
        "buy" => " 구매",
        "sell" => " 판매",
        _ => "",
    };
    let comp = if r.completed { " 완료" } else { "" };
    format!(
        "{} {}{side_lbl}{comp}",
        crate::model::label_of(&r.season),
        crate::model::label_of(&r.mode)
    )
}

pub fn summarize_prices(
    rows: &[Listing],
    item: &Item,
    key_rolls: &[KeyRoll],
    scores: &IndexMap<(String, String), MatchScore>,
    game: &GameData,
) -> (String, String) {
    let name = if !item.ko.is_empty() {
        item.ko.as_str()
    } else if !item.en.is_empty() {
        item.en.as_str()
    } else {
        "아이템"
    };
    let base_ko = item.base.split('/').next().unwrap_or("").trim();
    let mut head = if matches!(item.kind.as_str(), "rare" | "magic") && !base_ko.is_empty() {
        let rk = if item.kind == "rare" { "레어" } else { "매직" };
        if compact(base_ko) != compact(name) {
            format!("{rk} {base_ko} ({name})")
        } else {
            format!("{rk} {base_ko}")
        }
    } else if !base_ko.is_empty() && compact(base_ko) != compact(name) {
        format!("{name} ({base_ko})")
    } else {
        name.to_string()
    };
    if item.ethereal {
        head = format!("[무형] {head}");
    }
    let my_line = if !key_rolls.is_empty() {
        let bits: Vec<String> = key_rolls
            .iter()
            .take(7)
            .map(|kr| {
                let rng = match (kr.low, kr.high) {
                    (Some(lo), Some(hi)) => format!(" ({}~{})", fmt_g(lo), fmt_g(hi)),
                    _ => String::new(),
                };
                format!("{} {}{rng}", kr.label, kr.fmt_value())
            })
            .collect();
        let (pct, tier) = roll_grade(key_rolls);
        let grade_s = pct
            .map(|p| format!("  ·  핵심 옵션 {tier} ({p}%)"))
            .unwrap_or_default();
        format!("내 아이템  ·  {head}   |   {}{grade_s}", bits.join(" · "))
    } else {
        format!("내 아이템  ·  {head}")
    };

    if rows.is_empty() {
        return (my_line, "조회된 매물이 없어 시세를 추정할 수 없습니다.".to_string());
    }

    let sim70: Vec<&Listing> = rows
        .iter()
        .filter(|r| {
            scores
                .get(&(r.site.clone(), r.id.clone()))
                .and_then(|s| s.similarity)
                .is_some_and(|v| v >= 70)
        })
        .collect();
    let (sim_rows, threshold) = if !sim70.is_empty() {
        (sim70, 70)
    } else {
        let sim50: Vec<&Listing> = rows
            .iter()
            .filter(|r| {
                scores
                    .get(&(r.site.clone(), r.id.clone()))
                    .and_then(|s| s.similarity)
                    .is_some_and(|v| v >= 50)
            })
            .collect();
        (sim50, 50)
    };
    let pool: Vec<&Listing> = if !sim_rows.is_empty() {
        sim_rows.clone()
    } else {
        rows.iter().collect()
    };
    let scope_label = if !sim_rows.is_empty() {
        format!("비슷한 매물 {}건 (유사도 {threshold}%+)", sim_rows.len())
    } else {
        format!("전체 매물 {}건 기준", rows.len())
    };

    let mut cp_buckets: IndexMap<(String, String), Vec<f64>> = IndexMap::new();
    let mut tr_quotes: Vec<(i64, String)> = Vec::new();
    for r in &pool {
        if let Some(p) = r.price {
            if r.currency != "unknown" {
                cp_buckets
                    .entry((segment_tag(r), r.currency.clone()))
                    .or_default()
                    .push(p);
                continue;
            }
        }
        if r.site == "traderie" && !r.price_raw.is_empty() {
            let sc = scores.get(&(r.site.clone(), r.id.clone()));
            let sim_v = sc.and_then(|s| s.similarity);
            let sim_tag = sim_v.map(|v| format!(" ({v}%)")).unwrap_or_default();
            tr_quotes.push((sim_v.unwrap_or(-1), format!("{}{sim_tag}", r.price_raw)));
        }
    }

    let mut parts = vec![scope_label];
    let mut buckets: Vec<((String, String), Vec<f64>)> = cp_buckets.into_iter().collect();
    buckets.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
    for ((tag, cur), vals) in buckets.into_iter().take(3) {
        let Some(st) = crate::market::price_stats(&vals) else { continue };
        let n = st.count;
        if n == 1 {
            parts.push(format!("{tag} {} {cur} (1건)", fmt_commas(st.median)));
        } else if n < 4 {
            parts.push(format!(
                "{tag} 중앙값 {} {cur} ({}~{}, {n}건)",
                fmt_commas(st.median),
                fmt_commas(st.min),
                fmt_commas(st.max)
            ));
        } else {
            // Middle half instead of min~max so one troll listing doesn't stretch the range.
            parts.push(format!(
                "{tag} 중앙값 {} {cur} (중간 50% {}~{}, {n}건, 신뢰도 {})",
                fmt_commas(st.median),
                fmt_commas(st.p25),
                fmt_commas(st.p75),
                st.confidence
            ));
        }
    }
    // Barter quotes in one unit, per market segment (season, mode, side, completed) like the CP
    // buckets; multi-unit listings are left out because their price may be for the whole stack.
    let mut tr_groups: IndexMap<String, Vec<&str>> = IndexMap::new();
    for r in &pool {
        if r.site == "traderie" && r.price.is_none() && !r.price_raw.is_empty() && r.quantity.is_none_or(|q| q <= 1) {
            tr_groups.entry(segment_tag(r)).or_default().push(r.price_raw.as_str());
        }
    }
    let mut tr_groups: Vec<(String, Vec<&str>)> = tr_groups.into_iter().collect();
    tr_groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()));
    let valued = tr_groups.iter().filter_map(|(tag, quotes)| Some((tag, crate::market::value_quotes(quotes)?)));
    for (tag, qv) in valued.take(2) {
        let unit = crate::market::payment_label(&qv.anchor);
        let r = |v: f64| fmt_g(crate::market::round_value(v));
        let st = &qv.stats;
        parts.push(format!(
            "트레더리 {tag} 환산 중앙값 {} {unit} ({}~{}, {}건, 신뢰도 {})",
            r(st.median),
            r(if st.count >= 4 { st.p25 } else { st.min }),
            r(if st.count >= 4 { st.p75 } else { st.max }),
            st.count,
            st.confidence
        ));
    }
    if !tr_quotes.is_empty() {
        tr_quotes.sort_by(|a, b| b.0.cmp(&a.0));
        let top_q: Vec<String> = tr_quotes.into_iter().take(3).map(|(_, q)| q).collect();
        parts.push(format!("트레더리 호가 {}", top_q.join(" / ")));
    }
    if item.kind == "runeword" && !base_ko.is_empty() {
        let same_b = pool
            .iter()
            .filter(|r| {
                scores
                    .get(&(r.site.clone(), r.id.clone()))
                    .and_then(|s| s.same_base)
                    == Some(true)
            })
            .count();
        if same_b == 0 {
            parts.push(format!("같은 베이스({base_ko}) 매물 없음 · 타 베이스 참고가"));
        } else {
            parts.push(format!("같은 베이스({base_ko}) {same_b}건 포함"));
        }
    }
    let appr = crate::appraisal::appraise_item(item, game);
    if !appr.short_warning.is_empty() {
        parts.push(format!("⚠ {} (아이템 판별 탭 확인)", appr.short_warning));
    }
    (my_line, parts.join("  |  "))
}
