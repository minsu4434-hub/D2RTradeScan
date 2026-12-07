//! Anonymous, non-retrying Traderie JSON transport and conservative row parsing (ports `traderie.py`).

use chrono::DateTime;
use d2r_core::game_data::GameData;
use d2r_core::model::{Item, Listing, Query, item_rolls};
use d2r_core::text::{compact, normalized, number_str, option_key};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use url::form_urlencoded;

pub const API: &str = "https://traderie.com/api/diablo2resurrected";
pub const WEB: &str = "https://traderie.com/diablo2resurrected";
pub const TERMS_NOTICE: &str = "트레더리 이용약관 §4는 자동 접근을 금지합니다. 비로그인·1회 조회도 예외가 확인되지 않았으며 접근 제한·계정 제재 가능성이 있습니다. 기본값은 꺼짐입니다. 운영자 허가를 확인한 경우에만 켜세요.";
pub const MAX_BYTES: usize = 2_000_000;

pub const BASE_ITEM_IDS: &[(&str, &str, &str, &str)] = &[
    ("circlet", "3694218278", "Circlet", "써클릿"),
    ("coronet", "2387623923", "Coronet", "코로니트"),
    ("tiara", "3211735138", "Tiara", "티아라"),
    ("diadem", "3321654555", "Diadem", "다이어뎀"),
    ("ring", "2390453209", "Ring", "반지"),
    ("amulet", "3209126938", "Amulet", "목걸이"),
    ("jewel", "2732223103", "Jewel", "주얼"),
    ("small charm", "3551993524", "Small Charm", "작은 부적"),
    ("large charm", "4152254204", "Large Charm", "큰 부적"),
    ("grand charm", "3779798752", "Grand Charm", "거대 부적"),
    ("vampirebone gloves", "2449277359", "Vampirebone Gloves", "뱀파이어본 글러브"),
    ("bramble mitts", "2561156979", "Bramble Mitts", "브램블 미트"),
    ("vambraces", "2476237053", "Vambraces", "뱀브레이스"),
    ("heavy gloves", "2979417182", "Heavy Gloves", "헤비 글러브"),
    ("sharkskin gloves", "3788911467", "Sharkskin Gloves", "샤크스킨 글러브"),
    ("battle boots", "2261665814", "Battle Boots", "배틀 부츠"),
    ("war boots", "2540856717", "War Boots", "워 부츠"),
    ("greaves", "3861259142", "Greaves", "그리브"),
    ("sharkskin boots", "2401005965", "Sharkskin Boots", "샤크스킨 부츠"),
    ("scarabshell boots", "4271711051", "Scarabshell Boots", "스캐럽셸 부츠"),
    ("boneweave boots", "4104607493", "Boneweave Boots", "본위브 부츠"),
    ("myrmidon greaves", "3733995911", "Myrmidon Greaves", "미르미돈 그리브"),
    ("mithril coil", "3876261082", "Mithril Coil", "미스릴 코일"),
    ("vampirefang belt", "2276489102", "Vampirefang Belt", "뱀파이어팽 벨트"),
    ("spiderweb sash", "2230482163", "Spiderweb Sash", "스파이더웹 새시"),
    ("troll belt", "2719575971", "Troll Belt", "트롤 벨트"),
    ("sharkskin belt", "3830210499", "Sharkskin Belt", "샤크스킨 벨트"),
    ("mesh belt", "3079417748", "Mesh Belt", "메쉬 벨트"),
    ("monarch", "4283849324", "Monarch", "모너크"),
    ("sacred targe", "2588089657", "Sacred Targe", "세이크리드 타아지"),
    ("vortex shield", "4123538204", "Vortex Shield", "볼텍스 실드"),
    ("greater talons", "2321091478", "Greater Talons", "그레이터 탤런"),
    ("runic talons", "3764026520", "Runic Talons", "루닉 탤런"),
    ("suwayyah", "4008931257", "Suwayyah", "수웨이야"),
    ("scissors suwayyah", "2932415713", "Scissors Suwayyah", "시저스 수웨이야"),
    ("matriarchal javelin", "3493754760", "Matriarchal Javelin", "메이트리어컬 재벌린"),
    ("maiden javelin", "4222965581", "Maiden Javelin", "메이든 재벌린"),
    ("ceremonial javelin", "2685543227", "Ceremonial Javelin", "세러모니얼 재벌린"),
    ("dimensional shard", "2888252956", "Dimensional Shard", "디멘셔널 샤드"),
    ("eldritch orb", "3624747257", "Eldritch Orb", "엘드리치 오브"),
    ("swirling crystal", "3047577048", "Swirling Crystal", "스월링 크리스탈"),
    ("antlers", "3300786413", "Antlers", "앤틀러"),
    ("hawk helm", "4231599786", "Hawk Helm", "호크 헬름"),
    ("alpha helm", "2666810562", "Alpha Helm", "알파 헬름"),
    ("blood spirit", "3423886577", "Blood Spirit", "블러드 스피리트"),
    ("dream spirit", "3891930545", "Dream Spirit", "드림 스피리트"),
    ("slayer guard", "3695009781", "Slayer Guard", "슬레이어 가드"),
    ("conqueror crown", "2208893212", "Conqueror Crown", "컨커러 크라운"),
    ("fury visor", "3820359403", "Fury Visor", "퓨리 바이저"),
];

pub const AFFIX_PROPERTIES: &[(i64, &str, &str)] = &[
    (399, "bonus_def", "+{{value}} defense"),
    (400, "mana", "+{{value}} to mana"),
    (401, "poison_res", "poison resist +{{value}}%"),
    (402, "sockets", "socketed ({{value}})"),
    (403, "class_skills_bar", "+{{value}} to barbarian skill levels"),
    (404, "skill_bar_combat", "+{{value}} to combat skills (barbarian only)"),
    (406, "skill_bar_warcries", "+{{value}} to warcries (barbarian only)"),
    (408, "skill_asn_trap", "+{{value}} to traps (assassin only)"),
    (409, "skill_asn_shadow", "+{{value}} to shadow disciplines (assassin only)"),
    (410, "skill_asn_ma", "+{{value}} to martial arts (assassin only)"),
    (413, "flat_dr", "damage reduced by {{value}}"),
    (414, "magic_damage_reduction", "magic damage reduced by {{value}}"),
    (416, "min_dmg", "+{{value}} to minimum damage"),
    (418, "life", "+{{value}} to life"),
    (421, "energy", "+{{value}} to energy"),
    (423, "ar", "+{{value}} to attack rating"),
    (425, "edef", "+{{value}}% enhanced defense"),
    (426, "cold_res", "cold resist +{{value}}%"),
    (427, "fire_res", "fire resist +{{value}}%"),
    (428, "light_res", "lightning resist +{{value}}%"),
    (429, "dex", "+{{value}} to dexterity"),
    (430, "fhr", "+{{value}}% faster hit recovery"),
    (437, "str", "+{{value}} to strength"),
    (441, "@res", "+{{value}} to all resistances"),
    (442, "class_skills_pal", "+{{value}} to paladin skill levels"),
    (443, "skill_pal_combat", "+{{value}} to combat skills (paladin only)"),
    (444, "skill_pal_off", "+{{value}} to offensive auras (paladin only)"),
    (445, "skill_pal_def", "+{{value}} to defensive auras (paladin only)"),
    (448, "max_dmg", "+{{value}} to maximum damage"),
    (453, "class_skills_ama", "+{{value}} to amazon skill levels"),
    (454, "skill_ama_bow", "+{{value}} to bow and crossbow skills (amazon only)"),
    (455, "skill_ama_pass", "+{{value}} to passive and magic skills (amazon only)"),
    (456, "skill_ama_jav", "+{{value}} to javelin and spear skills (amazon only)"),
    (457, "ias", "+{{value}}% increased attack speed"),
    (460, "gf", "{{value}}% extra gold from monsters"),
    (461, "mf", "{{value}}% better chance of getting magic items"),
    (462, "lifedrainmindam", "{{value}}% life stolen per hit"),
    (463, "manadrainmindam", "{{value}}% mana stolen per hit"),
    (480, "frw", "+{{value}}% faster run/walk"),
    (485, "skill_dru_sum", "+{{value}} to summoning skills (druid only)"),
    (486, "skill_dru_shape", "+{{value}} to shape shifting skills (druid only)"),
    (487, "skill_dru_elem", "+{{value}} to elemental skills (druid only)"),
    (488, "class_skills_dru", "+{{value}} to druid skill levels"),
    (498, "class_skills_nec", "+{{value}} to necromancer skill levels"),
    (499, "skill_nec_curse", "+{{value}} to curses (necromancer only)"),
    (500, "skill_nec_pb", "+{{value}} to poison and bone skills (necromancer only)"),
    (501, "skill_nec_sum", "+{{value}} to summoning skills (necromancer only)"),
    (510, "ed", "+{{value}}% enhanced damage"),
    (511, "mana_kill", "+{{value}} to mana after each kill"),
    (514, "class_skills_sor", "+{{value}} to sorceress skill levels"),
    (515, "skill_sor_fire", "+{{value}} to fire skills (sorceress only)"),
    (516, "skill_sor_ltng", "+{{value}} to lightning skills (sorceress only)"),
    (517, "skill_sor_cold", "+{{value}} to cold skills (sorceress only)"),
    (519, "class_skills_asn", "+{{value}} to assassin skill levels"),
    (520, "fcr", "+{{value}}% faster cast rate"),
    (1546, "skill_warlock_demon", "+{{value}} to demon skills (warlock only)"),
    (1547, "skill_warlock_eldritch", "+{{value}} to eldritch skills (warlock only)"),
    (1548, "skill_warlock_chaos", "+{{value}} to chaos skills (warlock only)"),
    (1862, "class_skills_warlock", "+{{value}} to warlock skills"),
];

pub const SKILL_TREE_PROP_RULES: &[(i64, &str, &[&str])] = &[
    (1547, "기괴 기술", &["기괴", "eldritch"]),
    (1546, "악마 기술", &["악마기술", "demonskills"]),
    (1548, "혼돈 기술", &["혼돈", "chaos"]),
    (1862, "악마술사 스킬", &["악마술사", "warlock"]),
    (515, "화염 기술", &["화염기술", "fireskills"]),
    (516, "번개 기술", &["번개기술", "lightningskills"]),
    (517, "냉기 기술", &["냉기기술", "coldskills"]),
    (514, "원소술사 스킬", &["원소술사", "소서리스", "sorceress"]),
    (443, "성기사 전투", &["전투기술성기사", "combatskillspaladin"]),
    (444, "공격 오라", &["공격오라", "offensiveauras"]),
    (445, "방어 오라", &["방어오라", "defensiveauras"]),
    (442, "성기사 스킬", &["성기사", "팔라딘", "paladin"]),
    (454, "활과 쇠뇌", &["활과쇠뇌", "bowandcrossbow"]),
    (455, "지속효과", &["지속효과", "passiveandmagic"]),
    (456, "창과 투창", &["창과투창", "javelinandspear"]),
    (453, "아마존 스킬", &["아마존", "amazon"]),
    (408, "덫 기술", &["덫기술", "덫암살자", "traps"]),
    (409, "그림자 단련", &["그림자단련", "shadowdisciplines"]),
    (410, "무술", &["무술", "martialarts"]),
    (519, "암살자 스킬", &["암살자", "어쌔신", "assassin"]),
    (499, "저주", &["저주", "curses"]),
    (500, "독과 뼈", &["독과뼈", "poisonandbone"]),
    (501, "강령 소환", &["소환기술강령", "summoningskillsnecromancer"]),
    (498, "강령술사 스킬", &["강령술사", "네크로맨서", "necromancer"]),
    (404, "야만 전투", &["전투기술야만", "combatskillsbarbarian"]),
    (406, "함성", &["함성기술", "함성야만", "함성바바", "warcries"]),
    (403, "야만용사 스킬", &["야만용사", "바바리안", "barbarian"]),
    (485, "드루 소환", &["소환기술드루", "summoningskillsdruid"]),
    (486, "변신 기술", &["변신기술", "shapeshifting"]),
    (487, "원소 기술", &["원소기술", "elemental"]),
    (488, "드루이드 스킬", &["드루이드", "druid"]),
];

const RARE_PRIORITY_KEYS: &[(&str, &str)] = &[
    ("fcr", "패캐"), ("ias", "공속"), ("frw", "달려"), ("fhr", "패힛"),
    ("ed", "증뎀"), ("@res", "올레"), ("mf", "매찬"), ("life", "생명"),
    ("str", "힘"), ("dex", "민첩"),
];

pub fn key_to_prop_id(key: &str) -> Option<i64> {
    match key {
        "fcr" => Some(520), "ias" => Some(457), "frw" => Some(480), "fhr" => Some(430),
        "ed" => Some(510), "@res" => Some(441), "mf" => Some(461), "gf" => Some(460),
        "life" => Some(418), "str" => Some(437), "dex" => Some(429), "mana" => Some(400),
        "sockets" => Some(402), "edef" => Some(425), "bonus_def" => Some(399), "ar" => Some(423),
        "max_dmg" => Some(448), "min_dmg" => Some(416),
        "fire_res" => Some(427), "cold_res" => Some(426), "light_res" => Some(428), "poison_res" => Some(401),
        "lifedrainmindam" => Some(462), "manadrainmindam" => Some(463), "flat_dr" => Some(413),
        "magic_damage_reduction" => Some(414), "mana_kill" => Some(511), "energy" => Some(421),
        _ => None,
    }
}

pub fn roll_property(key: &str) -> Option<(i64, &'static str)> {
    match key {
        "bonus_def" => Some((399, "+{{value}} defense")),
        "gf" => Some((460, "{{value}}% extra gold from monsters")),
        "mf" => Some((461, "{{value}}% better chance of getting magic items")),
        "item_reducedprices" => Some((764, "reduces all vendor prices {{value}}%")),
        _ => None,
    }
}

pub fn rune_id(en_norm: &str) -> Option<&'static str> {
    match en_norm {
        "vex rune" => Some("3806138905"),
        "ber rune" => Some("4149485449"),
        _ => None,
    }
}

static BASE_KO_ALIASES: LazyLock<IndexMap<String, &'static str>> = LazyLock::new(|| {
    let mut m = IndexMap::new();
    for &(en_key, _, _, ko) in BASE_ITEM_IDS {
        m.insert(compact(ko), en_key);
    }
    for (alias, en_key) in [
        ("쥬얼", "jewel"), ("스몰참", "small charm"), ("라지참", "large charm"),
        ("그랜드참", "grand charm"), ("거대부적", "grand charm"), ("작은부적", "small charm"),
        ("큰부적", "large charm"), ("세이크리드타지", "sacred targe"), ("볼텍스쉴드", "vortex shield"),
        ("그레이터탈론", "greater talons"), ("루닉탈론", "runic talons"),
    ] {
        m.insert(alias.to_string(), en_key);
    }
    m
});

static PRODUCT_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]{1,20}$").unwrap());
static ROW_ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,80}$").unwrap());
static BASE_PROP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^base item \([^()]+\)(?: [1-6])?$").unwrap());
static QTY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]{1,12}(?:\.[0-9]{1,8})?$").unwrap());
static NUM_STRIP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[+\-−]?\d+").unwrap());
static STAT_FMT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%(?:\+)?[di]").unwrap());

pub fn resolve_base_target(item: &Item) -> Option<(&'static str, &'static str, &'static str)> {
    if !matches!(item.kind.as_str(), "rare" | "magic" | "charm" | "jewel" | "other") {
        return None;
    }
    let mut candidates: Vec<String> = Vec::new();
    if !item.base.is_empty() {
        for part in item.base.split('/') {
            let s = part.trim();
            if !s.is_empty() {
                candidates.push(s.to_string());
            }
        }
    }
    for s in [&item.en, &item.ko] {
        if !s.trim().is_empty() {
            candidates.push(s.trim().to_string());
        }
    }
    if item.kind == "jewel" {
        candidates.push("Jewel".to_string());
    }
    let find_by_key = |en_key: &str| {
        BASE_ITEM_IDS
            .iter()
            .find(|(k, _, _, _)| *k == en_key)
            .map(|&(_, id, en, ko)| (id, en, ko))
    };
    for cand in &candidates {
        let low = normalized(cand);
        if let Some(hit) = find_by_key(&low) {
            return Some(hit);
        }
        let comp = compact(cand);
        if let Some(&en_key) = BASE_KO_ALIASES.get(&comp) {
            return find_by_key(en_key);
        }
        for (alias, &en_key) in BASE_KO_ALIASES.iter() {
            if alias.chars().count() >= 2 && comp.contains(alias.as_str()) {
                return find_by_key(en_key);
            }
        }
    }
    None
}

pub fn rare_auto_filters(item: &Item) -> Vec<(i64, i64, &'static str)> {
    if !matches!(item.kind.as_str(), "rare" | "magic" | "charm" | "jewel" | "other") {
        return Vec::new();
    }
    let mut skill_pick: Option<(i64, i64, &'static str)> = None;
    let mut stat_vals: IndexMap<String, i64> = IndexMap::new();
    let raw_c = compact(&item.raw);
    let excl = ["전투의함성", "battlecry", "전투지시", "battleorders", "전투명령", "battlecommand"];

    for [label, raw_v, _] in &item.options {
        let Some(val) = number_str(raw_v) else {
            continue;
        };
        if val <= 0.0 || label.contains("캐릭터 레벨에 비례") || label.contains("Based on Character Level") {
            continue;
        }
        let c = compact(label);
        let c_nonum = NUM_STRIP_RE.replace_all(&c, "").into_owned();
        // "+3 전장의 함성 (야만용사 전용)" is War Cry: never the Warcries tree (prop 406).
        if skill_pick.is_none()
            && !d2r_core::pricing::is_individual_skill_line(label)
            && !excl.iter().any(|ex| c_nonum.contains(ex))
            && (c_nonum.contains("기술")
                || label.to_lowercase().contains("skill")
                || c_nonum.contains("오라")
                || c_nonum.contains("함성")
                || c_nonum.contains("저주")
                || c_nonum.contains("무술"))
            && !c_nonum.starts_with("모든기술")
        {
            for &(pid, short_lbl, needles) in SKILL_TREE_PROP_RULES {
                if needles.iter().any(|n| c_nonum.contains(n)) {
                    skill_pick = Some((pid, val as i64, short_lbl));
                    break;
                }
            }
            if skill_pick.is_none() && !raw_c.is_empty() {
                let raw_nonum = NUM_STRIP_RE.replace_all(&raw_c, "").into_owned();
                for &(pid, short_lbl, needles) in SKILL_TREE_PROP_RULES {
                    if needles.iter().any(|n| raw_nonum.contains(n)) {
                        skill_pick = Some((pid, val as i64, short_lbl));
                        break;
                    }
                }
            }
        }
        let k = option_key(label);
        if key_to_prop_id(&k).is_some() && !stat_vals.contains_key(&k) {
            stat_vals.insert(k, val as i64);
        }
    }

    let mut picked = Vec::new();
    if let Some(sp) = skill_pick {
        picked.push(sp);
    }
    for &(k, short_lbl) in RARE_PRIORITY_KEYS {
        if let Some(&v) = stat_vals.get(k) {
            if let Some(pid) = key_to_prop_id(k) {
                picked.push((pid, v, short_lbl));
                break;
            }
        }
    }
    picked.truncate(2);
    picked
}

pub fn encode_query_params(params: &[(String, String)]) -> String {
    let mut ser = form_urlencoded::Serializer::new(String::new());
    for (k, v) in params {
        ser.append_pair(k, v);
    }
    ser.finish()
}

pub fn product_browser_url(q: &Query) -> Option<(String, String, Vec<String>)> {
    let (item_id, _base_en, base_ko) = resolve_base_target(&q.item)?;
    let mut params: Vec<(String, String)> = Vec::new();
    if matches!(q.item.kind.as_str(), "rare" | "magic") {
        params.push(("prop_Rarity".into(), q.item.kind.clone()));
    }
    let mut filter_labels = Vec::new();
    if !q.ignore_options {
        let user_pids: BTreeSet<i64> = q
            .filters
            .iter()
            .filter(|(_, lo, hi)| lo.is_some() || hi.is_some())
            .filter_map(|(k, _, _)| key_to_prop_id(k))
            .collect();
        for (pid, val, lbl) in rare_auto_filters(&q.item) {
            if user_pids.contains(&pid) {
                continue;
            }
            params.push((format!("prop_{pid}Min"), val.to_string()));
            filter_labels.push(format!("{lbl} {val}+"));
        }
        for (key, lo, hi) in &q.filters {
            if let Some(pid) = key_to_prop_id(key) {
                if let Some(l) = lo {
                    params.push((format!("prop_{pid}Min"), (*l as i64).to_string()));
                }
                if let Some(h) = hi {
                    params.push((format!("prop_{pid}Max"), (*h as i64).to_string()));
                }
            }
        }
    }
    if let Some(v) = match q.season.as_str() {
        "ladder" => Some("true"),
        "nonladder" => Some("false"),
        _ => None,
    } {
        params.push(("prop_Ladder".into(), v.into()));
    }
    if let Some(v) = match q.mode.as_str() {
        "sc" => Some("softcore"),
        "hc" => Some("hardcore"),
        _ => None,
    } {
        params.push(("prop_Mode".into(), v.into()));
    }
    if let Some(v) = match q.platform.as_str() {
        "pc" => Some("PC"),
        "ps" => Some("PlayStation"),
        "xbox" => Some("Xbox"),
        "switch" => Some("Switch"),
        _ => None,
    } {
        params.push(("prop_Platform".into(), v.into()));
    }
    if q.side == "buy" {
        params.push(("buying".into(), "true".into()));
    }
    let prefix = match q.item.kind.as_str() {
        "rare" => "레어 ",
        "magic" => "매직 ",
        _ => "",
    };
    let qs = encode_query_params(&params);
    let url = if qs.is_empty() {
        format!("{WEB}/product/{item_id}")
    } else {
        format!("{WEB}/product/{item_id}?{qs}")
    };
    Some((url, format!("{prefix}{base_ko}"), filter_labels))
}

pub fn api_url(route: &str, params: &[(String, String)]) -> String {
    format!("{API}/{route}?{}", encode_query_params(params))
}

pub fn roll_filters(q: &Query, game: &GameData) -> Vec<(String, Option<f64>, Option<f64>)> {
    if q.ignore_options {
        return Vec::new();
    }
    let Some(rolls) = item_rolls(&q.item, game) else {
        return q.filters.clone();
    };
    let mut out = Vec::new();
    for (key, lo, hi) in &q.filters {
        let Some(spec) = rolls.get(key) else {
            continue;
        };
        if lo.is_none() && hi.is_none() {
            continue;
        }
        let valid = |v: f64| v.is_finite() && v.fract() == 0.0 && v >= spec.low as f64 && v <= spec.high as f64;
        if lo.is_some_and(|v| !valid(v)) || hi.is_some_and(|v| !valid(v)) {
            continue;
        }
        if let (Some(l), Some(h)) = (*lo, *hi) {
            if l > h {
                continue;
            }
        }
        out.push((key.clone(), *lo, *hi));
    }
    out
}

pub fn listing_query(q: &Query, item_id: &str, kind: &str, rare_mode: bool, game: &GameData) -> Vec<(String, String)> {
    let mut params = vec![
        ("item".into(), item_id.into()),
        ("itemTags".into(), "true".into()),
        ("page".into(), "0".into()),
        ("auction".into(), "false".into()),
    ];
    if kind == "completed" {
        params.push(("completed".into(), "true".into()));
    } else {
        params.push(("selling".into(), if kind == "sell" { "true" } else { "false" }.into()));
    }
    if let Some(v) = match q.season.as_str() {
        "ladder" => Some("true"),
        "nonladder" => Some("false"),
        _ => None,
    } {
        params.push(("prop_Ladder".into(), v.into()));
    }
    if let Some(v) = match q.mode.as_str() {
        "sc" => Some("softcore"),
        "hc" => Some("hardcore"),
        _ => None,
    } {
        params.push(("prop_Mode".into(), v.into()));
    }
    if let Some(v) = match q.platform.as_str() {
        "pc" => Some("PC"),
        "ps" => Some("PlayStation"),
        "xbox" => Some("Xbox"),
        "switch" => Some("Switch"),
        _ => None,
    } {
        params.push(("prop_Platform".into(), v.into()));
    }

    if rare_mode {
        if matches!(q.item.kind.as_str(), "rare" | "magic") {
            params.push(("prop_Rarity".into(), q.item.kind.clone()));
        }
        if !q.ignore_options {
            let user_pids: BTreeSet<i64> = q
                .filters
                .iter()
                .filter(|(_, lo, hi)| lo.is_some() || hi.is_some())
                .filter_map(|(k, _, _)| key_to_prop_id(k))
                .collect();
            for (pid, val, _) in rare_auto_filters(&q.item) {
                if !user_pids.contains(&pid) {
                    params.push((format!("prop_{pid}Min"), val.to_string()));
                }
            }
            for (key, lo, hi) in &q.filters {
                if let Some(pid) = key_to_prop_id(key) {
                    if let Some(l) = lo {
                        params.push((format!("prop_{pid}Min"), (*l as i64).to_string()));
                    }
                    if let Some(h) = hi {
                        params.push((format!("prop_{pid}Max"), (*h as i64).to_string()));
                    }
                }
            }
        }
    } else if item_rolls(&q.item, game).is_some() {
        for (key, lo, hi) in roll_filters(q, game) {
            if let Some((pid, _)) = roll_property(&key) {
                if let Some(l) = lo {
                    params.push((format!("prop_{pid}Min"), (l as i64).to_string()));
                }
                if let Some(h) = hi {
                    params.push((format!("prop_{pid}Max"), (h as i64).to_string()));
                }
            }
        }
    }
    params
}

pub fn get_json(url: &str) -> (String, Option<u16>, String, Option<Value>) {
    get_json_with_cancel(url, None)
}

pub fn get_json_with_cancel(
    url: &str,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> (String, Option<u16>, String, Option<Value>) {
    let headers = [
        ("User-Agent", "D2RTradeScan/1.0 (local personal use)"),
        ("Accept", "application/json"),
    ];
    let resp = match crate::http_win::request_with_cancel("GET", url, &headers, None, MAX_BYTES, true, 9000, cancel) {
        Ok(r) => r,
        Err(e) if e == "cancelled" => return ("cancelled".into(), None, "검색이 중지되었습니다.".into(), None),
        Err(_) => return ("error".into(), None, "연결 또는 TLS 오류".into(), None),
    };
    let status = resp.status;
    let ct = resp
        .content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if matches!(status, 401 | 403 | 429) || (300..400).contains(&status) || resp.cf_mitigated {
        return ("blocked".into(), Some(status), "챌린지 또는 서버 접근 제한".into(), None);
    }
    if status != 200 {
        return ("error".into(), Some(status), "서버 오류".into(), None);
    }
    if ct != "application/json" {
        return ("blocked".into(), Some(status), "챌린지 또는 JSON 응답 형식 변경".into(), None);
    }
    if resp.exceeded_limit || resp.body.len() > MAX_BYTES {
        return ("blocked".into(), Some(status), "예상하지 못한 응답 상태 또는 크기".into(), None);
    }
    match serde_json::from_slice::<Value>(&resp.body) {
        Ok(v) => ("ok".into(), Some(status), String::new(), Some(v)),
        Err(_) => ("blocked".into(), Some(status), "JSON 응답 형식 변경".into(), None),
    }
}

fn identifier(val: Option<&Value>, re: &Regex) -> Option<String> {
    let s = match val? {
        Value::String(s) => s.clone(),
        Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
        _ => return None,
    };
    if re.is_match(&s) { Some(s) } else { None }
}

fn objects<'a>(payload: &'a Value, key: &str) -> Result<&'a [Value], String> {
    let arr = payload
        .as_object()
        .and_then(|o| o.get(key))
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("unexpected {key} collection"))?;
    if arr.len() > 100 || arr.iter().any(|r| !r.is_object()) {
        return Err(format!("unexpected {key} collection"));
    }
    Ok(arr)
}

pub fn product(payload: &Value, q: &Query) -> Result<Option<String>, String> {
    let mut wanted = BTreeSet::new();
    let en = normalized(&q.item.en);
    wanted.insert(en.clone());
    if q.item.kind == "rune" && !en.ends_with(" rune") {
        wanted.insert(format!("{en} rune"));
    }
    let mut ids = BTreeSet::new();
    for row in objects(payload, "items")? {
        let item_id = identifier(row.get("id"), &PRODUCT_ID_RE).ok_or("unexpected item shape")?;
        let name = row.get("name").and_then(|v| v.as_str()).ok_or("unexpected item shape")?;
        if wanted.contains(&normalized(name)) {
            ids.insert(item_id);
        }
    }
    Ok(if ids.len() == 1 { ids.into_iter().next() } else { None })
}

fn props_from(raw: Option<&Value>) -> Result<IndexMap<String, Value>, String> {
    let Some(val) = raw else {
        return Ok(IndexMap::new());
    };
    if val.is_null() {
        return Ok(IndexMap::new());
    }
    let arr = val.as_array().ok_or("unexpected properties shape")?;
    let mut props: IndexMap<String, Value> = IndexMap::new();
    for p in arr {
        let obj = p.as_object().ok_or("unexpected properties shape")?;
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or("unexpected properties shape")?
            .to_lowercase();
        let value = match obj.get("type").and_then(|v| v.as_str()) {
            Some("bool") => obj.get("bool").cloned().unwrap_or(Value::Null),
            Some("number") => obj.get("number").cloned().unwrap_or(Value::Null),
            Some(_) => obj.get("string").cloned().unwrap_or(Value::Null),
            None => Value::Null,
        };
        if let Some(prev) = props.get(&name) {
            if prev != &value && matches!(name.as_str(), "platform" | "ladder" | "mode" | "game version") {
                return Err("conflicting market properties".into());
            }
        }
        props.insert(name, value);
    }
    Ok(props)
}

pub fn shown_price(raw: Option<&Value>) -> Result<String, String> {
    let Some(val) = raw else {
        return Ok(String::new());
    };
    if val.is_null() {
        return Ok(String::new());
    }
    let arr = val.as_array().ok_or("unexpected price collection")?;
    if arr.is_empty() {
        return Ok(String::new());
    }
    if arr.len() > 50 {
        return Err("unexpected price collection".into());
    }
    let mut groups: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for p in arr {
        let obj = p.as_object().ok_or("unexpected price shape")?;
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or("unexpected price component")?;
        if name.trim().is_empty() || name.len() > 140 {
            return Err("unexpected price component".into());
        }
        let group = match obj.get("group") {
            None => 0,
            Some(v) => v.as_i64().ok_or("unexpected price component")?,
        };
        let qty = match obj.get("quantity") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => {
                if !QTY_RE.is_match(s) {
                    return Err("unexpected price quantity".into());
                }
                s.clone()
            }
            Some(Value::Number(n)) => {
                let s = n.to_string();
                if !QTY_RE.is_match(&s) {
                    return Err("unexpected price quantity".into());
                }
                s
            }
            _ => return Err("unexpected price quantity".into()),
        };
        let entry = if qty.is_empty() || qty == "1" {
            name.to_string()
        } else {
            format!("{qty}× {name}")
        };
        groups.entry(group).or_default().push(entry);
    }
    let joined: Vec<String> = groups.into_values().map(|g| g.join(" + ")).collect();
    Ok(joined.join(" OR "))
}

fn timestamp_iso(val: Option<&Value>) -> String {
    let Some(s) = val.and_then(|v| v.as_str()) else {
        return String::new();
    };
    if s.len() > 40 {
        return String::new();
    }
    let norm = if let Some(strip) = s.strip_suffix('Z') {
        format!("{strip}+00:00")
    } else {
        s.to_string()
    };
    DateTime::parse_from_rfc3339(&norm)
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
        .unwrap_or_default()
}

fn row_product(raw: &Value) -> Result<String, String> {
    let mut vals = BTreeSet::new();
    for k in ["item_id", "itemID", "item"] {
        if let Some(v) = raw.get(k) {
            if v.is_null() {
                continue;
            }
            let target = if v.is_object() { v.get("id") } else { Some(v) };
            match identifier(target, &PRODUCT_ID_RE) {
                Some(id) => {
                    vals.insert(id);
                }
                None => return Err("unconfirmed item ID field".into()),
            }
        }
    }
    if vals.len() != 1 {
        return Err("unconfirmed item ID field".into());
    }
    Ok(vals.into_iter().next().unwrap())
}

fn stat_label(template: &str) -> String {
    let unesc = template.replace("%%", "%");
    normalized(&STAT_FMT_RE.replace_all(&unesc, "{{value}}"))
}

fn equipment_properties(props: &IndexMap<String, Value>, kind: &str) -> (String, String, IndexMap<String, Value>) {
    let mut bases = BTreeSet::new();
    for (k, v) in props {
        if BASE_PROP_RE.is_match(k) {
            if let Some(s) = v.as_str() {
                let t = s.trim();
                if !t.is_empty() && t.len() <= 100 && !t.chars().any(|c| c.is_control()) {
                    bases.insert(t.to_string());
                }
            }
        }
    }
    let base = if bases.len() == 1 && kind == "runeword" {
        bases.into_iter().next().unwrap()
    } else {
        String::new()
    };
    let rarity_key = if kind == "runeword" { "base item rarity" } else { "rarity" };
    let mut rarity = props
        .get(rarity_key)
        .and_then(|v| v.as_str())
        .map(normalized)
        .unwrap_or_default();
    if rarity == "rune word" {
        rarity = "runeword".to_string();
    }
    let valid_base_rar = ["normal", "superior", "low quality", "inferior", "cracked", "damaged", "crude", "base"];
    let valid_other_rar = ["magic", "rare", "set", "unique", "crafted", "runeword"];
    if !valid_base_rar.contains(&rarity.as_str()) && !valid_other_rar.contains(&rarity.as_str()) {
        rarity.clear();
    }
    let mut socks = BTreeSet::new();
    for sk in ["socketed ({{value}})", "sockets", "socketed"] {
        if let Some(v) = props.get(sk).and_then(|v| v.as_f64()) {
            if v.fract() == 0.0 && (0.0..=6.0).contains(&v) {
                socks.insert(v as i64);
            }
        }
    }
    let mut traits: IndexMap<String, Value> = IndexMap::new();
    if socks.len() == 1 {
        traits.insert("sockets".into(), Value::from(socks.into_iter().next().unwrap()));
    }
    if let Some(eth) = props.get("ethereal").and_then(|v| v.as_bool()) {
        traits.insert("ethereal".into(), Value::from(i64::from(eth)));
    }
    let by_rarity = if valid_base_rar.contains(&rarity.as_str()) && rarity != "base" {
        Some(i64::from(rarity == "superior"))
    } else {
        None
    };
    if let Some(sup) = props.get("superior").and_then(|v| v.as_bool()) {
        let s_i = i64::from(sup);
        if by_rarity.is_none() || by_rarity == Some(s_i) {
            traits.insert("superior".into(), Value::from(s_i));
        }
    } else if let Some(br) = by_rarity {
        traits.insert("superior".into(), Value::from(br));
    }
    (base, rarity, traits)
}

pub fn listings(
    payload: &Value,
    q: &Query,
    item_id: &str,
    kind: &str,
    observed: &str,
    rare_label: &str,
    base_en: &str,
    game: &GameData,
) -> Result<(Vec<Listing>, usize, IndexMap<String, usize>), String> {
    let batch = objects(payload, "listings")?;
    let mut rows = Vec::new();
    let mut tally: IndexMap<String, usize> = IndexMap::new();
    let specs = item_rolls(&q.item, game).unwrap_or_default();
    let mut roll_labels: IndexMap<String, String> = IndexMap::new();
    for (k, s) in &specs {
        roll_labels.insert(k.clone(), stat_label(&s.en));
    }
    for k in ["bonus_def", "gf", "mf", "item_reducedprices"] {
        if let Some((_, lbl)) = roll_property(k) {
            roll_labels.insert(k.to_string(), lbl.to_string());
        }
    }
    let mut bump = |k: &str| {
        *tally.entry(k.to_string()).or_insert(0) += 1;
    };

    for raw in batch {
        let rid = identifier(raw.get("id"), &ROW_ID_RE).ok_or("unexpected listing ID or direction field")?;
        let selling = raw
            .get("selling")
            .and_then(|v| v.as_bool())
            .ok_or("unexpected listing ID or direction field")?;
        if row_product(raw)? != item_id {
            bump("item_mismatch");
            continue;
        }
        if let Some(cv) = raw.get("completed") {
            if !cv.is_null() && !cv.is_boolean() {
                return Err("unexpected completed field".into());
            }
        }
        let complete = raw.get("completed").and_then(|v| v.as_bool()) == Some(true);
        let state_known = raw.get("completed").is_some_and(|v| v.is_boolean())
            || raw.get("active").is_some_and(|v| v.is_boolean());
        if kind != "completed"
            && (!state_known
                || complete
                || raw.get("active").and_then(|v| v.as_bool()) == Some(false)
                || selling != (kind == "sell"))
        {
            bump("state_or_side_excluded");
            continue;
        }
        if kind == "completed" && !complete {
            bump("completion_unconfirmed");
            continue;
        }
        let raw_props = raw.get("properties");
        let props = props_from(raw_props)?;
        let season = match props.get("ladder").and_then(|v| v.as_bool()) {
            Some(true) => "ladder",
            Some(false) => "nonladder",
            None => "unknown",
        };
        let mode = match props.get("mode").and_then(|v| v.as_str()) {
            Some("softcore") => "sc",
            Some("hardcore") => "hc",
            _ => "unknown",
        };
        let tokens: BTreeSet<String> = props
            .get("platform")
            .and_then(|v| v.as_str())
            .map(|s| s.split(',').map(|x| x.trim().to_lowercase()).collect())
            .unwrap_or_default();
        let mut platforms = Vec::new();
        for (pk, pv) in [("pc", "pc"), ("ps", "playstation"), ("xbox", "xbox"), ("switch", "switch")] {
            if tokens.contains(pv) {
                platforms.push(pk);
            }
        }
        if (q.season != "all" && season != "unknown" && season != q.season)
            || (q.mode != "all" && mode != "unknown" && mode != q.mode)
            || (q.platform != "all" && !platforms.contains(&q.platform.as_str()))
        {
            bump("market_mismatch");
            continue;
        }
        if (season == "unknown" && !q.unknown_season) || (mode == "unknown" && !q.unknown_mode) {
            bump("unmarked_excluded");
            continue;
        }
        let side = if selling { "sell" } else { "buy" };
        if q.side != "both" && q.side != side {
            bump("state_or_side_excluded");
            continue;
        }
        let pf = if q.platform != "all" {
            q.platform.clone()
        } else if platforms.len() == 1 {
            platforms[0].to_string()
        } else if platforms.len() > 1 {
            "multi".to_string()
        } else {
            "unknown".to_string()
        };
        let edition = props
            .get("game version")
            .and_then(|v| v.as_str())
            .map(|s| s.chars().take(80).collect::<String>())
            .unwrap_or_default();

        let mut options: IndexMap<String, Value> = IndexMap::new();
        for (k, v) in &props {
            if let Some(num) = v.as_f64() {
                if num.is_finite() {
                    let ok = option_key(k);
                    if !matches!(ok.as_str(), "sockets" | "ethereal" | "superior") {
                        options.insert(ok, v.clone());
                    }
                }
            }
        }
        let mut confirmed_by_pid = BTreeSet::new();
        if let Some(arr) = raw_props.and_then(|v| v.as_array()) {
            for p in arr {
                let Some(obj) = p.as_object() else { continue };
                if obj.get("type").and_then(|v| v.as_str()) != Some("number") {
                    continue;
                }
                let Some(val) = obj.get("number").and_then(|v| v.as_f64()).filter(|n| n.is_finite()) else {
                    continue;
                };
                let pid = obj.get("property_id").and_then(|v| v.as_i64());
                let name_low = obj.get("name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                let mapped = pid
                    .and_then(|id| AFFIX_PROPERTIES.iter().find(|(p, _, _)| *p == id).map(|(_, k, _)| *k))
                    .or_else(|| AFFIX_PROPERTIES.iter().find(|(_, _, tmpl)| *tmpl == name_low).map(|(_, k, _)| *k));
                let Some(mk) = mapped else { continue };
                if matches!(mk, "sockets" | "ethereal" | "superior") {
                    continue;
                }
                if mk.starts_with("class_skills") || mk.starts_with("skill_") {
                    let prev = options.get(mk).and_then(|v| v.as_f64()).unwrap_or(0.0);
                    options.insert(mk.to_string(), serde_json::json!(prev.max(val)));
                } else {
                    options.insert(mk.to_string(), serde_json::json!(val));
                }
                confirmed_by_pid.insert(mk.to_string());
            }
        }
        for (key, label) in &roll_labels {
            let mut val = props.get(label);
            if val.is_none() && !label.starts_with('+') {
                val = props.get(&format!("+{label}"));
            }
            if let Some(num) = val.and_then(|v| v.as_f64()).filter(|n| n.is_finite()) {
                options.insert(key.clone(), serde_json::json!(num));
            } else if specs.contains_key(key) && !confirmed_by_pid.contains(key) {
                options.shift_remove(key);
            }
        }

        let (mut base, rarity, traits) = equipment_properties(&props, &q.item.kind);
        if base.is_empty()
            && !base_en.is_empty()
            && matches!(q.item.kind.as_str(), "rare" | "magic" | "charm" | "jewel" | "other")
        {
            base = base_en.to_string();
        }
        for (k, v) in traits {
            options.insert(k, v);
        }
        let quantity = if raw.get("stock").and_then(|v| v.as_bool()) == Some(true) {
            Some(1)
        } else {
            raw.get("amount")
                .and_then(|v| v.as_i64())
                .filter(|&a| a > 0)
                .and_then(|a| i32::try_from(a).ok())
        };
        let row_title = if !rare_label.is_empty() {
            rare_label.to_string()
        } else {
            q.item.en.clone()
        };
        let row_names: Vec<String> = [rare_label, base_en, q.item.en.as_str(), q.item.ko.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        rows.push(Listing {
            id: rid.clone(),
            title: row_title,
            url: format!("{WEB}/listing/{rid}"),
            site: "traderie".to_string(),
            side: side.to_string(),
            season: season.to_string(),
            mode: mode.to_string(),
            platform: pf.clone(),
            price_raw: shown_price(raw.get("prices"))?,
            currency: "unknown".to_string(),
            price: None,
            posted: timestamp_iso(raw.get("created_at")),
            observed: observed.to_string(),
            completed: complete,
            names: row_names,
            options,
            kind: q.item.kind.clone(),
            season_src: if season != "unknown" { "field".into() } else { String::new() },
            mode_src: if mode != "unknown" { "field".into() } else { String::new() },
            edition,
            quantity,
            updated: timestamp_iso(raw.get("updated_at")),
            base,
            rarity,
            match_note: String::new(),
        });
        bump("accepted");
        if season != "unknown" && mode != "unknown" && pf != "unknown" {
            bump("verified_ladder_mode_platform");
        } else {
            bump("unmarked_shown");
        }
    }
    if !batch.is_empty()
        && tally.get("completion_unconfirmed").copied().unwrap_or(0) == batch.len()
        && !batch.iter().any(|r| r.get("completed").is_some())
    {
        return Err("completion field absent".into());
    }
    Ok((rows, batch.len(), tally))
}
