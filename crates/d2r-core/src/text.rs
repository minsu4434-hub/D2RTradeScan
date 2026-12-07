//! Text normalization, D2R font OCR fixes, option key mapping, and Python-compatible difflib ratio.

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

pub const OPTIONS: &[(&str, &[&str])] = &[
    ("max_res", &["최대 저항", "maximum resist"]),
    ("ed", &["증가 피해", "enhanced damage", "피해 증가"]),
    ("edef", &["방어력 증가", "증가 방어", "enhanced defense"]),
    ("ias", &["공격 속도", "increased attack speed"]),
    ("fcr", &["시전 속도", "faster cast rate", "패캐", "시킨 속도", "시진해 속도"]),
    ("@res", &["모든 저항", "all resistances", "all resist", "올레"]),
    ("all_stats", &["모든 능력치", "all attributes", "올스탯"]),
    ("life", &["생명력", "생명", "life"]),
    ("mana_regen", &["마나 재생", "regenerate mana"]),
    ("mana", &["마나", "mana"]),
    ("dex", &["민첩", "dexterity"]),
    ("str", &["힘", "strength"]),
    ("vit", &["활력", "vitality"]),
    ("energy", &["마력", "energy"]),
    ("mf", &["매직 아이템 발견", "마법 아이템 발견", "magic items", "magic ltems", "매찬"]),
    ("gf", &["골드 발견", "extra gold", "금화 획득", "괴물에게서 얻는 금화"]),
    ("def", &["방어력", "defense"]),
    ("max_dmg", &["최대 피해", "maximum damage", "맥뎀"]),
    ("min_dmg", &["최소 피해", "minimum damage", "민뎀"]),
    ("dmg", &["피해", "damage"]),
    ("cb", &["강타 확률", "crushing blow"]),
    ("sockets", &["소켓", "홈", "socket", "socketed"]),
    ("skills", &["모든 기술", "all skills", "aii skills"]),
    ("class_skills", &["직업 기술", "class skills"]),
    ("aura", &["오라", "aura"]),
    ("level", &["요구 레벨", "필요 레벨", "required level", "level required", "required levei"]),
    ("durability", &["내구도", "durability"]),
    ("qty", &["수량", "quantity", "stack size"]),
    ("dr", &["피해 감소", "damage reduced"]),
    ("fhr", &["타격 회복 속도", "faster hit recovery"]),
    ("frw", &["달리기/걷기 속도", "faster run/walk", "달리기"]),
    ("ar", &["명중률", "attack rating"]),
    ("cold_res", &["냉기 저항", "cold resist"]),
    ("fire_res", &["화염 저항", "fire resist"]),
    ("light_res", &["번개 저항", "lightning resist"]),
    ("poison_res", &["독 저항", "poison resist"]),
    ("bonus_def", &["추가 방어력"]),
    ("flat_dr", &["물리 피해 감소 (수치)", "피해 감소 (수치)", "물리 피해 감소"]),
    ("magic_damage_reduction", &["마법 피해 감소", "magic damage reduced"]),
    ("lifedrainmindam", &["생명력 흡수", "적중당 생명력 훔침", "life stolen"]),
    ("manadrainmindam", &["마나 흡수", "적중당 마나 훔침", "mana stolen"]),
    ("hpregen", &["생명력 회복", "replenish life"]),
    ("heal_kill", &["적 처치 시 생명력"]),
    ("mana_kill", &["적 처치 시 마나"]),
    ("item_addexperience", &["경험치 획득량", "experience gained"]),
    ("item_reducedprices", &["상점 물품 가격 하락", "상점 물품 가격", "reduces all vendor prices", "vendor prices"]),
];

pub fn option_display_label(key: &str) -> Option<&'static str> {
    OPTIONS.iter().find(|(k, _)| *k == key).and_then(|(_, v)| v.first().copied())
}

static OPTION_TOKENS: LazyLock<Vec<(String, &'static str)>> = LazyLock::new(|| {
    let mut out = Vec::new();
    for (k, aliases) in OPTIONS {
        for a in *aliases {
            out.push((compact(a), *k));
        }
    }
    out
});

static COLORS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"ÿc.").unwrap());
static NON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w]").unwrap());
static RE_STAT_1: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=[+−-])\s*[|I]\s*②").unwrap());
static RE_STAT_2: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=\d)②").unwrap());
static RE_STAT_3: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"②(?=\d)").unwrap());
static RE_STAT_4: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=[+−\-\d:])[Øø]|[Øø](?=[\d%])").unwrap());
static RE_STAT_5: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=[가-힣A-Za-z\s])[†≠±](?=\s*[0-9|I])").unwrap());
static RE_STAT_DUR: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=\d)[|I](?=/\d)").unwrap());
static RE_STAT_11: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=[+−-])\s*[|I]\s*[|I](?=\s*(?:%|$|증가|감소|[^\w가-힣]))").unwrap());
static RE_STAT_1D: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=[+−-])\s*[|I](?=\d)").unwrap());
static RE_STAT_D1: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=\d)[|I](?=\d|\s*(?:%|$|증가|감소))").unwrap());
static RE_STAT_K1: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<=[가-힣\s])[|I](?=-\d)").unwrap());
// D2R's tooltip font draws "요" in "필요 힘" so OCR often drops it ("필힘: 80"), which then
// reads as a +80 Strength roll; restore the requirement label.
static RE_STAT_REQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\W*)필\s*[ㅛ요]?\s*(힘|민첩)").unwrap());
// D2R's tooltip font "8" is often read as "B" next to a sign or digit (`피해 +B7%`, `모든 능력치 +B`).
static RE_STAT_B8: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<=[+−\-\d])\s*B(?=\d|\s*(?:%|$|증가|감소))").unwrap());

static RE_OPT_LEVEL_SD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:착용\s*가능한|요구|필요|구)\s*레(?:벨|를)\s*[:.·•]?\s*\d").unwrap()
});
// A single class skill ("+3 생명력 추출 (강령술사 전용)", "+3 to Life Tap (Necromancer Only)"): never a stat,
// even when the skill name contains one ("생명력"). Skill trees ("변신 기술 +3", "... Skills (Druid Only)")
// are excluded by the caller.
static RE_OPT_SINGLE_SKILL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\+\d+\s*(?:to\s+)?[^\d()]+\(\s*[^()]{1,16}?\s*(?:전용|only)\s*\)\s*$").unwrap());
static RE_OPT_REQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"필요\s*힘|필요\s*민첩|required strength|required dexterity|requirements").unwrap());
static RE_OPT_LIFE_LEECH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:적?중당\s*)?생명력\s*\d+\s*%\s*훔침|적?중당\s*생명력\s*\d+\s*%|생명력\s*(?:\d+\s*%?\s*)?흡수|\blife\s+stolen\s+per\s+hit\b").unwrap()
});
static RE_OPT_MANA_LEECH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:적?중당\s*)?마나\s*\d+\s*%\s*훔침|적?중당\s*마나\s*\d+\s*%|마나\s*(?:\d+\s*%?\s*)?흡수|\bmana\s+stolen\s+per\s+hit\b").unwrap()
});
static RE_OPT_HP_REGEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"생명력\s*회복|\breplenish\s+life\b").unwrap()
});
static RE_OPT_ELEM_FULL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:한손|양손|투척)피해|^(?:화염|냉기|번개|독|마법)피해(?:\d+.*추가|추가)?$|adds\d+.*(?:fire|cold|lightning|poison|magic)damage|poisondamageover")
        .unwrap()
});
static RE_OPT_ELEM_MM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:최소|최대)(?:화염|냉기|번개|독)피해|(?:minimum|maximum)(?:fire|cold|lightning|poison)damage").unwrap());
static RE_OPT_MISC_DMG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"공격자가받는(?:번개)?피해|공격자가(?:번개)?피해를\d*받음|attackertakes(?:lightning)?damage|피해의\d+가마나로|받는피해의\d*만큼마나회복|damagetakengoestomana")
        .unwrap()
});
static RE_OPT_MAX_ELEM_RES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"최대\s*(?:화염|냉기|번개|독)\s*저항|\bmaximum\s+(?:fire|cold|lightning|poison)\s+resist").unwrap()
});
static RE_OPT_ED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"피해\s*[+−-]?\s*\d+\s*%\s*증가").unwrap());
static RE_OPT_EDEF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"방어력\s*[+−-]?\s*\d+\s*%\s*증가").unwrap());
static RE_OPT_MAGIC_DR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"마법\s*피해(?:\s*\d+\s*감소|\s*감소)|\bmagic\s+damage\s+reduced\b").unwrap()
});
static RE_OPT_DR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"피해\s*\d+\s*%\s*감소|\bdamage\s+reduced\s+by\s+\d+\s*%").unwrap()
});
static RE_OPT_FLAT_DR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:물리\s*)?피해\s*\d+\s*감소|\bdamage\s+reduced\s+by\s+\d+\b").unwrap()
});
static RE_OPT_MF_COMPAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:마?법아?이?템발견확[률를]\d+증가?|법아이템발견확[률를]\d+증가?)$").unwrap()
});
static RE_OPT_ALL_RES_COMPAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^['’‘\x22·•*\s]*고든\s*저항\s*[+−-]?\s*\d+$").unwrap()
});
static RE_RANGE_TILDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\d\s*%?\s*[~∼〜～]").unwrap()
});
static RE_RANGE_PCT_DASH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\d+\s*[-–−]\s*\d+\s*%").unwrap()
});
static RE_TITLE_BADGE_BRACKET_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*[\[{][^\]\[{}]*[\]}»]\s*[①②③④⑤⑥⑦⑧⑨⑩0-9a-zA-Z*★☆◆◇▶▷●◀•©®]*\s*$").unwrap()
});
static RE_TITLE_BADGE_BRACE_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*[*★☆◆◇•]*\s*(?:[\[{][^\]\[{}]*[»\]}]|\{[^{}]*)\s*$").unwrap()
});
static RE_TITLE_COLON_BADGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*:\s*\d{1,2}\s*[*★☆◆◇▶▷●◀•①②③④⑤⑥⑦⑧⑨⑩]*\s*$").unwrap()
});
static RE_TITLE_VER_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\['’‘\x22\s]*([^\[\]]+?)\]\s*v?\d+(?:\.\d+)*\s*$").unwrap()
});

/// Returns true if a line is a skin-injected roll-range annotation (e.g. `피해 +[350~400]%증가`,
/// `시전속도 25~35%`, `마나 89~112/마흡 +3~8`, `냉피5-10%(or)냉깍5-10%`) rather than an actual item stat.
/// Never matches genuine D2R flat damage ranges like `한손 피해: 31-35` or `화염 피해 5-30 추가`.
pub fn is_range_annotation(text: &str) -> bool {
    let clean = COLORS_RE.replace_all(text, "");
    RE_RANGE_TILDE.is_match(&clean) || RE_RANGE_PCT_DASH.is_match(&clean)
}

/// Strip D2R skin ornaments, bracketed tags, colon-socket badges (`:5*`), and circled digits
/// (`①..⑩`) from a title/subtitle line BEFORE NFKC turns `②`/`③` into `2`/`3`.
pub fn strip_title_badges(line: &str) -> String {
    let no_color = COLORS_RE.replace_all(line, "");
    let mut s = no_color.trim().to_string();
    if let Some(caps) = RE_TITLE_VER_SUFFIX.captures(&s) {
        if let Some(inner) = caps.get(1) {
            s = inner.as_str().trim().to_string();
        }
    }
    let trim_edges = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '\'' | '’' | '‘' | '"' | '`'
                    | '*' | '★' | '☆' | '◆' | '◇' | '▶' | '▷' | '●' | '◀' | '•' | '·'
                    | '↑' | '↓' | '|' | '$' | '«' | '»'
                    | '①' | '②' | '③' | '④' | '⑤' | '⑥' | '⑦' | '⑧' | '⑨' | '⑩'
            )
    };
    s = s.trim_matches(trim_edges).to_string();
    // Unwrap a single outer bracket pair like `[영혼]` or `[슬픔]` (or leading orphan `[` in `[밀리터리픽[NO.6]`).
    if s.starts_with('[') && s.ends_with(']') && s.matches('[').count() == 1 && s.matches(']').count() == 1 {
        s = s[1..s.len() - 1].trim_matches(trim_edges).to_string();
    }
    for _ in 0..3 {
        let next = RE_TITLE_BADGE_BRACKET_TAIL.replace(&s, "").into_owned();
        let next = RE_TITLE_BADGE_BRACE_TAIL.replace(&next, "").into_owned();
        let next = next.trim_matches(trim_edges).to_string();
        if next == s || next.is_empty() {
            break;
        }
        s = next;
    }
    if s.starts_with('[') && !s.contains(']') {
        s = s[1..].trim_matches(trim_edges).to_string();
    }
    let no_colon = RE_TITLE_COLON_BADGE.replace(&s, "").trim_matches(trim_edges).to_string();
    if !no_colon.is_empty() && has_hangul(&no_colon) {
        s = no_colon;
    }
    s
}

pub static NUM_RE: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"(?<![\d.,])([+\-−]?\s*\d+(?:[.,]\d+)?)\s*(%)?").unwrap());

/// Fix D2R font-specific OCR confusions before NFKC turns ② into 2.
pub fn normalize_d2r_stat(text: &str) -> String {
    let mut s = RE_STAT_REQ.replace(text, "${1}필요 ${2}").into_owned();
    s = RE_STAT_1.replace_all(&s, "10").into_owned();
    s = RE_STAT_2.replace_all(&s, "0").into_owned();
    s = RE_STAT_3.replace_all(&s, "0").into_owned();
    s = RE_STAT_4.replace_all(&s, "0").into_owned();
    s = RE_STAT_5.replace_all(&s, "+").into_owned();
    s = RE_STAT_B8.replace_all(&s, "8").into_owned();
    if s.contains("내구도") {
        s = RE_STAT_DUR.replace_all(&s, "1").into_owned();
    } else {
        s = RE_STAT_11.replace_all(&s, "11").into_owned();
        s = RE_STAT_1D.replace_all(&s, "1").into_owned();
        s = RE_STAT_D1.replace_all(&s, "1").into_owned();
        s = RE_STAT_K1.replace_all(&s, "1").into_owned();
    }
    s
}

pub fn normalized(text: &str) -> String {
    let no_color = COLORS_RE.replace_all(text, "");
    let nfkc: String = no_color.nfkc().collect();
    let translated: String = nfkc
        .chars()
        .map(|c| match c {
            '’' | '‘' => '\'',
            '−' | '–' => '-',
            _ => c,
        })
        .collect();
    let lowered = translated.to_lowercase();
    lowered.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn compact(text: &str) -> String {
    let n = normalized(text);
    NON_WORD_RE.replace_all(&n, "").replace('_', "")
}

pub fn token(text: &str) -> String {
    let no_color = COLORS_RE.replace_all(text, "");
    no_color
        .nfkc()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub fn jamo(text: &str) -> String {
    text.nfd().collect()
}

pub fn has_hangul(text: &str) -> bool {
    text.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))
}

pub fn number_str(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    let v: f64 = trimmed.parse().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

pub fn fmt_g(v: f64) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    if (v - v.trunc()).abs() < 1e-9 && v.abs() < 1e12 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

pub fn py_round_i64(v: f64) -> i64 {
    v.round_ties_even() as i64
}

/// A single class skill line ("+3 전장의 함성 (야만용사 전용)"), never a skill tree or a stat.
pub fn is_single_skill_line(text: &str) -> bool {
    let x = normalized(text);
    RE_OPT_SINGLE_SKILL.is_match(&x) && !x.contains("기술") && !x.to_lowercase().contains("skill")
}

pub fn option_key(name: &str) -> String {
    let x = normalized(name);
    if OPTIONS.iter().any(|(k, _)| *k == x) {
        return x;
    }
    if RE_OPT_LEVEL_SD.is_match(&x) {
        return "level".to_string();
    }
    if RE_OPT_REQ.is_match(&x) {
        return compact(&x);
    }
    if RE_OPT_SINGLE_SKILL.is_match(&x) && !x.contains("기술") && !x.contains("skill") {
        return compact(&x);
    }
    if RE_OPT_LIFE_LEECH.is_match(&x) {
        return "lifedrainmindam".to_string();
    }
    if RE_OPT_MANA_LEECH.is_match(&x) {
        return "manadrainmindam".to_string();
    }
    if RE_OPT_HP_REGEN.is_match(&x) {
        return "hpregen".to_string();
    }
    let c = compact(&x);
    if RE_OPT_MF_COMPAT.is_match(&c) {
        return "mf".to_string();
    }
    if RE_OPT_ALL_RES_COMPAT.is_match(&x) {
        return "@res".to_string();
    }
    if RE_OPT_MAGIC_DR.is_match(&x) {
        return "magic_damage_reduction".to_string();
    }
    if RE_OPT_DR.is_match(&x) {
        return "dr".to_string();
    }
    if !x.contains('%') && RE_OPT_FLAT_DR.is_match(&x) {
        return "flat_dr".to_string();
    }
    if RE_OPT_MAX_ELEM_RES.is_match(&x) {
        return "max_res".to_string();
    }
    if c.starts_with("적의")
        || c.starts_with("대상의")
        || c.starts_with("악마에게주는")
        || c.starts_with("언데드에게주는")
        || c.starts_with("악마에대한")
        || c.starts_with("언데드에대한")
        || c.starts_with("악마처치시")
        || c.starts_with("명중률보너스")
        || c.starts_with("최대생명력")
        || c.starts_with("최대마나")
        || c.starts_with("최대내구도")
        || c.contains("원거리공격방어력")
        || c.contains("근접공격방어력")
        || c.contains("괴물방어력")
        || c.contains("defensevsmissile")
        || c.contains("defensevsmelee")
        || c.contains("monsterdefense")
        || c.contains("againstdemons")
        || c.contains("againstundead")
        || c.contains("aftereachdemonkill")
        || c.contains("bonustoattackrating")
        || c.contains("increasemaximumlife")
        || c.contains("increasemaximummana")
        || c.contains("increasemaximumdurability")
        || c.contains("캐릭터레벨에비례")
        || c.contains("basedoncharacterlevel")
        || RE_OPT_ELEM_FULL.is_match(&c)
        || RE_OPT_ELEM_MM.is_match(&c)
        || RE_OPT_MISC_DMG.is_match(&c)
    {
        return c;
    }
    if RE_OPT_ED.is_match(&x) {
        return "ed".to_string();
    }
    if RE_OPT_EDEF.is_match(&x) {
        return "edef".to_string();
    }
    let mut best: Option<(usize, &str)> = None;
    for (tok, key) in OPTION_TOKENS.iter() {
        if c.contains(tok.as_str()) {
            let cand = (tok.chars().count(), *key);
            if best.is_none_or(|b| cand > b) {
                best = Some(cand);
            }
        }
    }
    best.map(|(_, k)| k.to_string()).unwrap_or(c)
}

/// Exact Python `difflib.SequenceMatcher(None, a, b, autojunk=False).ratio()`.
pub fn difflib_ratio(a: &str, b: &str) -> f64 {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let total = ac.len() + bc.len();
    if total == 0 {
        return 1.0;
    }
    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    for (i, &ch) in bc.iter().enumerate() {
        b2j.entry(ch).or_default().push(i);
    }

    let find_longest_match = |alo: usize, ahi: usize, blo: usize, bhi: usize| -> (usize, usize, usize) {
        let mut besti = alo;
        let mut bestj = blo;
        let mut bestsize = 0usize;
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            if let Some(js) = b2j.get(&ac[i]) {
                for &j in js {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = if j > 0 { j2len.get(&(j - 1)).copied().unwrap_or(0) } else { 0 } + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
            }
            j2len = newj2len;
        }
        (besti, bestj, bestsize)
    };

    let mut queue = vec![(0usize, ac.len(), 0usize, bc.len())];
    let mut matches = 0usize;
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = find_longest_match(alo, ahi, blo, bhi);
        if k > 0 {
            matches += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    (2.0 * matches as f64) / (total as f64)
}

pub fn closeness(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let al = a.chars().count();
    let bl = b.chars().count();
    if al == 0 || bl == 0 || al.abs_diff(bl) > 1.max(bl / 5) {
        return 0.0;
    }
    let j1 = jamo(a);
    let j2 = jamo(b);
    let base_r = difflib_ratio(a, b);
    if j1 != a || j2 != b {
        base_r.max(difflib_ratio(&j1, &j2))
    } else {
        base_r
    }
}
