//! D2R item appraisal engine: breakpoints, tier mismatch caps, slot max rolls, safeguards, and affix counts (ports `appraisal.py`).

use crate::game_data::{GameData, is_named_kind};
use crate::model::{Item, Listing};
use crate::pricing::{
    KeyRoll, canonical_check_alias, is_skill_key, item_key_rolls, item_option_map, json_val_as_f64,
    json_val_truthy, listing_val, option_row_key, roll_grade, roll_weight, short_label,
};
use crate::text::{compact, fmt_g, option_key, py_round_i64};
use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::LazyLock;

pub fn verdict_meta(code: &str) -> (&'static str, &'static str, &'static str) {
    match code {
        "jackpot" => ("득템 (거래 가치 높음)", "#0f5132", "#e6f4ea"),
        "tradeable" => ("거래 가능 (중급 · 시세 확인)", "#000080", "#e8f0fe"),
        "self_use" => ("내수용 (직접 사용 추천)", "#7a4100", "#fff8e1"),
        "charsi_hint" => ("환 참고 (시세 낮음 · 특수옵션 없으면 상점)", "#444444", "#eeeeee"),
        _ => ("판별 보류 (직접 확인 필요)", "#4a148c", "#f3e5f5"),
    }
}

struct SlotRule {
    key: &'static str,
    label: &'static str,
    ko_needles: &'static [&'static str],
    en_re: Regex,
}

macro_rules! slot_rule {
    ($k:expr, $lbl:expr, $ko:expr, $en:expr) => {
        SlotRule {
            key: $k,
            label: $lbl,
            ko_needles: $ko,
            en_re: Regex::new($en).unwrap(),
        }
    };
}

static SLOT_RULES: LazyLock<Vec<SlotRule>> = LazyLock::new(|| vec![
    slot_rule!("small_charm", "작은 부적", &["작은부적", "스몰참"], r"\bsmall\s+charm\b"),
    slot_rule!("large_charm", "큰 부적", &["큰부적", "라지참"], r"\blarge\s+charm\b"),
    slot_rule!("grand_charm", "거대 부적", &["거대부적", "그랜드참"], r"\bgrand\s+charm\b"),
    slot_rule!("jewel", "주얼", &["주얼", "쥬얼"], r"\bjewel\b"),
    slot_rule!("circlet", "써클릿류", &["써클릿", "코로니트", "티아라", "다이어뎀"], r"\b(?:circlet|coronet|tiara|diadem)\b"),
    slot_rule!("amulet", "목걸이", &["목걸이", "목걸", "아뮬렛"], r"\bamulet\b"),
    slot_rule!("ring", "반지", &["반지"], r"\bring\b"),
    slot_rule!("gloves", "장갑", &["장갑", "글러브", "건틀릿", "미트", "브레이서", "뱀브레이스"], r"\b(?:gloves|gauntlets|mitts|bracers|vambraces)\b"),
    slot_rule!("boots", "부츠", &["부츠", "그리브"], r"\b(?:boots|greaves)\b"),
    slot_rule!("belt", "벨트", &["벨트", "새시", "코일"], r"\b(?:belt|sash|coil)\b"),
    slot_rule!("orb", "오브", &["오브", "샤드", "크리스탈", "글로브"], r"\b(?:orb|dimensional\s+shard|swirling\s+crystal|globe)\b"),
    slot_rule!("claw", "클러", &["탤런", "탈론", "클러", "수웨이야", "카타르", "세스터스"], r"\b(?:talons|claw|suwayyah|katar|cestus)\b"),
    slot_rule!("javelin", "재벌린", &["재벌린", "투창"], r"\b(?:javelin|pilum)\b"),
    slot_rule!("pelt", "드루이드 투구", &["앤틀러", "펠트", "호크헬름", "스피리트", "알파헬름"], r"\b(?:antlers|pelt|hawk\s+helm|alpha\s+helm|blood\s+spirit|dream\s+spirit)\b"),
    slot_rule!("barb_helm", "야만용사 투구", &["슬레이어가드", "컨커러크라운", "퓨리바이저", "어썰트헬름"], r"\b(?:slayer\s+guard|conqueror\s+crown|fury\s+visor|assault\s+helmet)\b"),
    slot_rule!("shield", "방패", &["모너크", "타아지", "타지", "볼텍스실드", "볼텍스쉴드", "실드", "쉴드", "이지스", "워드"], r"\b(?:monarch|targe|shield|aegis|ward)\b"),
    slot_rule!("body_armor", "갑옷", &["아칸플레이트", "더스크슈라우드", "메이지플레이트", "와이어플리스", "갑옷"], r"\b(?:archon\s+plate|dusk\s+shroud|mage\s+plate|wire\s+fleece|sacred\s+armor)\b"),
]);

const HIGH_VALUE_NAMED: &[&str] = &[
    "enigma", "infinity", "call to arms", "grief", "fortitude", "heart of the oak",
    "chains of honor", "faith", "phoenix", "last wish", "pride", "exile", "mosaic",
    "breath of the dying", "beast", "doom", "dream", "dragon", "hand of justice",
    "griffon's eye", "death's web", "death's fathom", "arachnid mesh",
    "the stone of jordan", "stone of jordan", "bul-kathos' wedding band",
    "mara's kaleidoscope", "annihilus", "hellfire torch", "harlequin crest",
    "crown of ages", "nightwing's veil", "andariel's visage", "war traveler",
    "skin of the vipermagi", "dracul's grasp", "highlord's wrath", "tal rasha's guardianship",
    "windforce", "tyrael's might", "mang song's lesson", "astreon's iron ward",
];

const ETH_CRITICAL_NAMES: &[&str] = &[
    "infinity", "insight", "fortitude", "pride", "breath of the dying", "death", "oath",
    "andariel's visage", "the reaper's toll", "titan's revenge", "skullder's ire",
    "shaftstop", "vampire gaze", "duriel's shell", "sandstorm trek", "herald of zakarum",
    "warshrike", "lacerator", "tomb reaver", "hone sundan",
];

const CRAFTABLE_SLOTS: &[&str] = &[
    "amulet", "ring", "gloves", "boots", "belt", "shield", "body_armor", "circlet",
];

const NON_ETHEREAL_SLOTS: &[&str] = &[
    "small_charm", "large_charm", "grand_charm", "jewel", "ring", "amulet",
];

const HEADER_NON_AFFIX_KEYS: &[&str] = &["level", "durability", "qty"];

const HEADER_PREFIXES: &[&str] = &[
    "필요힘", "필요민첩", "요구레벨", "필요레벨", "착용가능한레벨", "내구도",
    "한손피해", "양손피해", "투척피해", "막기확률", "수량",
    "requiredstrength", "requireddexterity", "requiredlevel", "levelrequired",
    "durability", "onehanddamage", "twohanddamage", "throwdamage", "chancetoblock", "quantity", "stacksize",
];

const USEFUL_AFFIX_KEYS: &[&str] = &[
    "skills", "fcr", "frw", "fhr", "ias", "cb", "sockets", "@res",
    "fire_res", "cold_res", "light_res", "poison_res",
    "str", "dex", "life", "mana", "ed", "max_dmg", "min_dmg", "ar",
    "lifedrainmindam", "manadrainmindam", "mf", "gf", "dr", "flat_dr",
    "magic_damage_reduction", "mana_kill", "edef", "mana_regen",
];

static RE_SELF_REPAIR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)내구도\s*회복|수량\s*회복|파괴\s*불가|repairs|replenishes|indestructible").unwrap());
static RE_FOOLS_VISIO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)캐릭터\s*레벨에\s*비례.*(?:최대\s*피해|명중률)|based\s+on\s+character\s+level.*(?:maximum\s+damage|attack\s+rating)").unwrap());
static RE_POISON_SC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:175|209|251|281|313|330|377|451)\s*독|poison\s+damage\s+over").unwrap());
static RE_TELE_CHARGES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)순간이동.*충전|teleport.*charges").unwrap());

fn named_breakpoints(name_en: &str) -> &'static [(&'static str, f64, &'static str, i64, &'static str)] {
    match name_en {
        "spirit" => &[("fcr", 35.0, "35패캐 으뜸", 52, "영혼은 35패캐(으뜸)와 34 이하의 가격 차이가 큽니다.")],
        "call to arms" => &[("oskill:Battle Orders", 6.0, "6오더(BO)", 52, "소집은 전투 지시(BO) +6과 5 이하의 티어 차이가 큽니다.")],
        "grief" => &[
            ("ias", 34.0, "34공속+", 55, "슬픔(페이즈)은 공속 34% 이상이 프레임 컷라인입니다."),
            ("dmg", 390.0, "피해 390+", 60, "슬픔은 피해 +390 이상이 상급/으뜸 구간입니다."),
        ],
        "insight" => &[("aura", 17.0, "17명상 오라", 55, "통찰은 명상 오라 17(으뜸)이 프리미엄 구간입니다.")],
        "faith" => &[("aura", 15.0, "15광신 오라", 52, "신념은 광신 오라 15(으뜸)가 핵심 컷라인입니다.")],
        "phoenix" => &[("aura", 15.0, "15속죄 오라", 55, "불사조는 속죄 오라 15(으뜸)가 핵심 컷라인입니다.")],
        "griffon's eye" => &[("passive_ltng_pierce", 20.0, "라깎 -20%", 55, "그리폰은 번개 저항 -20%(으뜸)가 최상급 컷라인입니다.")],
        "death's web" => &[
            ("passive_pois_pierce", 50.0, "독깎 -50%", 55, "데스웹은 독 저항 -50%가 최상급 컷라인입니다."),
            ("skill_nec_pb", 2.0, "독과 뼈 +2", 50, "데스웹은 +2스킬과 +1스킬의 티어 차이가 큽니다."),
        ],
        "death's fathom" => &[("passive_cold_mastery", 30.0, "냉피 30%", 55, "데스팬텀은 냉기 피해 30%(으뜸)가 최상급 구간입니다.")],
        "mara's kaleidoscope" => &[("@res", 30.0, "올레 30 으뜸", 58, "마라는 모든 저항 30(으뜸)이 프리미엄 구간입니다.")],
        _ => &[],
    }
}

fn slot_affix_base(slot_key: &str, stat_key: &str) -> Option<(f64, f64, &'static str, &'static str)> {
    match (slot_key, stat_key) {
        ("circlet", "class_skills") => Some((1.0, 2.0, "", "레어 최대 +2 (매직 트리 최대 +3)")),
        ("circlet", "fcr") => Some((10.0, 20.0, "%", "캐스터 써클릿 필수 컷라인 20%")),
        ("circlet", "frw") => Some((10.0, 30.0, "%", "물리/이동 핵심 옵션 (최대 30%)")),
        ("circlet", "sockets") => Some((1.0, 2.0, "", "레어 최대 2홈 (매직 티아라/다이어뎀 최대 3홈)")),
        ("circlet", "@res") => Some((5.0, 20.0, "", "써클릿 모든 저항 최대 +20")),
        ("circlet", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((10.0, 40.0, "%", "단일 저항 최대 40%")),
        ("circlet", "str") => Some((1.0, 30.0, "", "써클릿 힘 최대 +30")),
        ("circlet", "dex") => Some((1.0, 20.0, "", "써클릿 민첩 최대 +20")),
        ("circlet", "life") => Some((1.0, 60.0, "", "레어 써클릿 생명력 최대 +60 (매직 최대 +100)")),
        ("circlet", "mana") => Some((1.0, 90.0, "", "써클릿 마나 최대 +90")),
        ("circlet", "lifedrainmindam") => Some((3.0, 8.0, "%", "생명력 흡수 최대 8%")),
        ("circlet", "manadrainmindam") => Some((3.0, 8.0, "%", "마나 흡수 최대 8%")),
        ("circlet", "mf") => Some((5.0, 25.0, "%", "접사 매찬 최대 25%")),
        ("circlet", "fhr") => Some((10.0, 10.0, "%", "투구 패힛 10%")),
        ("circlet", "ar") => Some((10.0, 120.0, "", "단일 명중률 최대 +120")),
        ("circlet", "energy") => Some((1.0, 20.0, "", "마력 최대 +20")),

        ("amulet", "class_skills") => Some((1.0, 2.0, "", "레어·크래프트 최대 +2 (매직 트리 최대 +3)")),
        ("amulet", "fcr") => Some((10.0, 10.0, "%", "레어 최대 10% (크래프트 캐스터 최대 20%)")),
        ("amulet", "@res") => Some((5.0, 20.0, "", "목걸이 모든 저항 최대 +20")),
        ("amulet", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((10.0, 40.0, "%", "단일 저항 최대 40%")),
        ("amulet", "str") => Some((1.0, 30.0, "", "목걸이 힘 최대 +30")),
        ("amulet", "dex") => Some((1.0, 20.0, "", "목걸이 민첩 최대 +20")),
        ("amulet", "life") => Some((1.0, 60.0, "", "레어 목걸이 생명력 최대 +60 (매직 최대 +100)")),
        ("amulet", "mana") => Some((1.0, 90.0, "", "목걸이 마나 최대 +90 (크래프트 캐스터 +110)")),
        ("amulet", "lifedrainmindam") => Some((3.0, 6.0, "%", "생명력 흡수 최대 6%")),
        ("amulet", "manadrainmindam") => Some((3.0, 8.0, "%", "마나 흡수 최대 8%")),
        ("amulet", "mf") => Some((5.0, 25.0, "%", "단일 접사 최대 25% (매직 최대 50%)")),
        ("amulet", "gf") => Some((25.0, 80.0, "%", "골찬 최대 80%")),

        ("ring", "fcr") => Some((10.0, 10.0, "%", "캐스터링 필수 컷라인 10%")),
        ("ring", "str") => Some((1.0, 20.0, "", "레어 반지 힘 최대 +20 (크래프트 블러드 최대 +25)")),
        ("ring", "dex") => Some((1.0, 15.0, "", "반지 민첩 최대 +15")),
        ("ring", "life") => Some((1.0, 40.0, "", "레어 반지 생명력 최대 +40 (크래프트 블러드 최대 +60)")),
        ("ring", "mana") => Some((1.0, 90.0, "", "반지 마나 최대 +90")),
        ("ring", "@res") => Some((3.0, 11.0, "", "반지 모든 저항 최대 +11")),
        ("ring", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((5.0, 30.0, "%", "반지 단일 저항 최대 30%")),
        ("ring", "ar") => Some((10.0, 120.0, "", "반지 명중률 최대 +120")),
        ("ring", "lifedrainmindam") => Some((3.0, 8.0, "%", "레어 라흡 최대 8% (크래프트 블러드 최대 11%)")),
        ("ring", "manadrainmindam") => Some((2.0, 6.0, "%", "반지 마흡 최대 6%")),
        ("ring", "mf") => Some((5.0, 25.0, "%", "레어 반지 매찬 최대 25%")),
        ("ring", "energy") => Some((1.0, 15.0, "", "마력 최대 +15")),

        ("gloves", "class_skills") => Some((1.0, 2.0, "", "레어 최대 +2 (매직 최대 +3)")),
        ("gloves", "ias") => Some((10.0, 20.0, "%", "장갑 필수 컷라인 공속 20%")),
        ("gloves", "cb") => Some((5.0, 10.0, "%", "크래프트 강타 장갑 최대 10%")),
        ("gloves", "str") => Some((1.0, 15.0, "", "장갑 힘 최대 +15")),
        ("gloves", "dex") => Some((1.0, 15.0, "", "장갑 민첩 최대 +15")),
        ("gloves", "life") => Some((10.0, 20.0, "", "크래프트 강타 장갑 생명력 최대 +20")),
        ("gloves", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((5.0, 30.0, "%", "단일 저항 최대 30%")),
        ("gloves", "lifedrainmindam") => Some((1.0, 3.0, "%", "레어 장갑 라흡 3% (크래프트 최대 6%)")),
        ("gloves", "manadrainmindam") => Some((1.0, 3.0, "%", "장갑 마흡 최대 3%")),
        ("gloves", "mf") => Some((5.0, 25.0, "%", "장갑 매찬 최대 25%")),

        ("boots", "frw") => Some((10.0, 30.0, "%", "부츠 핵심 컷라인 달려 30%")),
        ("boots", "fhr") => Some((10.0, 10.0, "%", "부츠 패힛 10% (최상급 보조옵)")),
        ("boots", "fire_res" | "cold_res" | "light_res") => Some((5.0, 40.0, "%", "단일 저항 최대 40% (삼중 저항 합계 최대 120%)")),
        ("boots", "poison_res") => Some((5.0, 40.0, "%", "독 저항 최대 40%")),
        ("boots", "dex") => Some((1.0, 9.0, "", "부츠 민첩 최대 +9")),
        ("boots", "mana") => Some((1.0, 40.0, "", "부츠 마나 최대 +40")),
        ("boots", "mf") => Some((5.0, 25.0, "%", "부츠 매찬 최대 25%")),
        ("boots", "gf") => Some((25.0, 80.0, "%", "부츠 골찬 최대 80%")),

        ("belt", "fhr") => Some((10.0, 24.0, "%", "벨트 패힛 최대 24%")),
        ("belt", "str") => Some((1.0, 30.0, "", "벨트 힘 최대 +30")),
        ("belt", "life") => Some((1.0, 60.0, "", "벨트 생명력 최대 +60")),
        ("belt", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((5.0, 30.0, "%", "단일 저항 최대 30%")),
        ("belt", "gf") => Some((25.0, 80.0, "%", "벨트 골찬 최대 80%")),

        ("small_charm", "life") => Some((5.0, 20.0, "", "스몰참 생명력 최대 +20")),
        ("small_charm", "mana") => Some((1.0, 17.0, "", "스몰참 마나 최대 +17")),
        ("small_charm", "frw") => Some((3.0, 3.0, "%", "스몰참 달려 3%")),
        ("small_charm", "fhr") => Some((5.0, 5.0, "%", "스몰참 패힛 5%")),
        ("small_charm", "@res") => Some((3.0, 5.0, "", "스몰참 모든 저항 최대 +5")),
        ("small_charm", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((3.0, 11.0, "%", "스몰참 단일 저항 최대 11%")),
        ("small_charm", "max_dmg") => Some((1.0, 3.0, "", "스몰참 맥뎀 최대 +3 (접두+접미 최대 +4)")),
        ("small_charm", "mf") => Some((3.0, 7.0, "%", "스몰참 매찬 최대 7%")),
        ("small_charm", "gf") => Some((5.0, 10.0, "%", "스몰참 골찬 최대 10%")),
        ("small_charm", "ar") => Some((10.0, 36.0, "", "단독 어레 최대 36 (맥어레 조합 시 최대 20)")),
        ("small_charm", "str") => Some((1.0, 2.0, "", "스몰참 힘 최대 +2")),
        ("small_charm", "dex") => Some((1.0, 2.0, "", "스몰참 민첩 최대 +2")),

        ("large_charm", "life") => Some((5.0, 35.0, "", "라지참 생명력 최대 +35")),
        ("large_charm", "mana") => Some((5.0, 34.0, "", "라지참 마나 최대 +34")),
        ("large_charm", "frw") => Some((5.0, 5.0, "%", "라지참 달려 5%")),
        ("large_charm", "fhr") => Some((8.0, 8.0, "%", "라지참 패힛 8%")),
        ("large_charm", "@res") => Some((3.0, 8.0, "", "라지참 모든 저항 최대 +8")),
        ("large_charm", "max_dmg") => Some((2.0, 6.0, "", "라지참 맥뎀 최대 +6 (접두+접미 최대 +8)")),
        ("large_charm", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((4.0, 15.0, "%", "라지참 단일 저항 최대 15%")),
        ("large_charm", "str") => Some((1.0, 5.0, "", "라지참 힘 최대 +5")),
        ("large_charm", "dex") => Some((1.0, 5.0, "", "라지참 민첩 최대 +5")),

        ("grand_charm", "class_skills") => Some((1.0, 1.0, "", "스킬참 +1 (피 35~45+ 시 고가)")),
        ("grand_charm", "life") => Some((5.0, 45.0, "", "그랜드참 생명력 최대 +45 (바알/테러존 기준)")),
        ("grand_charm", "mana") => Some((10.0, 59.0, "", "그랜드참 마나 최대 +59")),
        ("grand_charm", "frw") => Some((7.0, 7.0, "%", "그랜드참 달려 7%")),
        ("grand_charm", "fhr") => Some((12.0, 12.0, "%", "그랜드참 패힛 12%")),
        ("grand_charm", "@res") => Some((3.0, 15.0, "", "그랜드참 모든 저항 최대 +15")),
        ("grand_charm", "max_dmg") => Some((4.0, 10.0, "", "그랜드참 맥어레 최대 +10 (단독 최대 +14)")),
        ("grand_charm", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((7.0, 30.0, "%", "그랜드참 단일 저항 최대 30%")),
        ("grand_charm", "ar") => Some((20.0, 132.0, "", "단독 어레 최대 132 (맥어레 조합 시 최대 76)")),
        ("grand_charm", "gf") => Some((10.0, 40.0, "%", "그랜드참 골찬 최대 40%")),
        ("grand_charm", "mf") => Some((5.0, 12.0, "%", "그랜드참 매찬 최대 12%")),

        ("jewel", "ias") => Some((15.0, 15.0, "%", "주얼 핵심 공속 15%")),
        ("jewel", "ed") => Some((5.0, 40.0, "%", "매직 주얼 증뎀 최대 40% (레어 최대 30%)")),
        ("jewel", "max_dmg") => Some((5.0, 15.0, "", "단일 접사 최대 +15 (매직 접두+접미 최대 +30)")),
        ("jewel", "min_dmg") => Some((4.0, 10.0, "", "주얼 민뎀 최대 +10 (매직 접두+접미 최대 +18)")),
        ("jewel", "fhr") => Some((7.0, 7.0, "%", "주얼 패힛 7%")),
        ("jewel", "@res") => Some((5.0, 15.0, "", "매직 주얼 올레 최대 +15 (레어 최대 +10)")),
        ("jewel", "fire_res" | "cold_res" | "light_res" | "poison_res") => Some((5.0, 30.0, "%", "주얼 단일 저항 최대 30%")),
        ("jewel", "str") => Some((1.0, 9.0, "", "주얼 힘 최대 +9")),
        ("jewel", "dex") => Some((1.0, 9.0, "", "주얼 민첩 최대 +9")),
        ("jewel", "life") => Some((5.0, 20.0, "", "주얼 생명력 최대 +20")),
        ("jewel", "mana") => Some((5.0, 20.0, "", "주얼 마나 최대 +20")),
        ("jewel", "mf") => Some((5.0, 7.0, "%", "주얼 매찬 접사 최대 7%")),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierGap {
    pub cap: i64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatBreakdown {
    pub key: String,
    pub label: String,
    pub value_text: String,
    pub range_text: String,
    pub pct: Option<i64>,
    pub grade: String,
    pub impact: String,
    #[serde(default)]
    pub missing_required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Appraisal {
    pub code: String,
    pub label: String,
    pub fg: String,
    pub bg: String,
    pub slot_label: String,
    pub summary: String,
    pub short_warning: String,
    pub reasons: Vec<(String, String)>,
    pub safeguards: Vec<String>,
    pub stats: Vec<StatBreakdown>,
}

fn match_slot_text(text: &str) -> (&'static str, &'static str) {
    if text.is_empty() {
        return ("", "");
    }
    let comp = compact(text);
    let low = text.to_lowercase();
    for rule in SLOT_RULES.iter() {
        if rule.ko_needles.iter().any(|n| comp.contains(n)) {
            return (rule.key, rule.label);
        }
        if rule.en_re.is_match(&low) {
            return (rule.key, rule.label);
        }
    }
    ("", "")
}

pub fn detect_slot(item: &Item) -> (&'static str, &'static str) {
    if item.kind == "jewel" {
        return ("jewel", "주얼");
    }
    if !item.base.is_empty() {
        let hit = match_slot_text(&item.base);
        if !hit.0.is_empty() {
            return hit;
        }
    }
    let combined = format!("{} {}", item.ko, item.en);
    if item.kind == "charm" {
        let hit = match_slot_text(&combined);
        if matches!(hit.0, "small_charm" | "large_charm" | "grand_charm") {
            return hit;
        }
    }
    let hit = match_slot_text(&combined);
    if !hit.0.is_empty() {
        return hit;
    }
    if !item.raw.is_empty() {
        for line in item.raw.lines().take(3) {
            let h = match_slot_text(line);
            if !h.0.is_empty() {
                return h;
            }
        }
    }
    ("", "")
}

/// Item-type codes (game data) → slot, for bases the name rules don't list
/// (e.g. normal/exceptional armor like "풀 플레이트 메일").
const BASE_TYPE_SLOTS: &[(&str, &str, &str)] = &[
    ("tors", "body_armor", "갑옷"),
    ("shie", "shield", "방패"),
    ("ashd", "shield", "방패"),
    ("glov", "gloves", "장갑"),
    ("boot", "boots", "부츠"),
    ("belt", "belt", "벨트"),
    ("circ", "circlet", "써클릿류"),
    ("pelt", "pelt", "드루이드 투구"),
    ("phlm", "barb_helm", "야만용사 투구"),
    ("head", "necro_head", "강령술사 머리"),
    ("ring", "ring", "반지"),
    ("amul", "amulet", "목걸이"),
];

/// `detect_slot`, falling back to the base's item types when the name rules miss.
pub fn detect_slot_in(item: &Item, game: &GameData) -> (&'static str, &'static str) {
    let hit = detect_slot(item);
    if !hit.0.is_empty() {
        return hit;
    }
    let names = if item.base.is_empty() { item.ko.as_str() } else { item.base.as_str() };
    for part in names.split(" / ") {
        let Some(entry) = game.base_code(part, false).and_then(|c| game.all_bases.get(&c)) else {
            continue;
        };
        if let Some(&(_, key, label)) = BASE_TYPE_SLOTS.iter().find(|(t, _, _)| entry.5.iter().any(|x| x == t)) {
            return (key, label);
        }
    }
    hit
}

/// Item-type codes of the item's base (`["armo", "ashd", "clas", ...]`); empty when unknown.
fn base_types<'g>(item: &Item, game: &'g GameData) -> &'g [String] {
    let names = if item.base.is_empty() { item.ko.as_str() } else { item.base.as_str() };
    names
        .split(" / ")
        .find_map(|part| game.base_code(part, false).and_then(|c| game.all_bases.get(&c)))
        .map(|b| b.5.as_slice())
        .unwrap_or(&[])
}

fn has_base_type(item: &Item, game: &GameData, t: &str) -> bool {
    base_types(item, game).iter().any(|x| x == t)
}

/// Single class-skill bonuses the roll table matched ("+3 순간이동 (원소술사 전용)"):
/// (Korean skill name, value).
fn single_skills(item: &Item) -> Vec<(String, f64)> {
    item.option_checks
        .iter()
        .filter(|(k, c)| k.starts_with("skill:") && c.status == "variable")
        .filter_map(|(_, c)| c.value.map(|v| (c.label.clone(), f64::from(v))))
        .collect()
}

fn max_class_skill(vals: &IndexMap<String, f64>) -> (Option<String>, f64) {
    let mut best_k: Option<String> = None;
    let mut best_v = 0.0;
    for (k, &v) in vals {
        if (k == "skills" || is_skill_key(k)) && v > best_v {
            best_k = Some(k.clone());
            best_v = v;
        }
    }
    (best_k, best_v)
}

fn listing_max_class_skill(opts: &IndexMap<String, serde_json::Value>) -> Option<f64> {
    let mut best_v: Option<f64> = None;
    for (k, v) in opts {
        if k == "skills" || is_skill_key(k) {
            if let Some(nv) = json_val_as_f64(v) {
                if best_v.is_none_or(|b| nv > b) {
                    best_v = Some(nv);
                }
            }
        }
    }
    best_v
}

fn tri_res_sum(vals: &IndexMap<String, f64>) -> f64 {
    ["fire_res", "cold_res", "light_res"]
        .iter()
        .map(|k| vals.get(*k).copied().unwrap_or(0.0).max(0.0))
        .sum()
}

fn grade_for_pct(pct: Option<i64>) -> &'static str {
    let Some(p) = pct else { return "참고" };
    if p >= 95 {
        "최상(으뜸)"
    } else if p >= 78 {
        "상급"
    } else if p >= 55 {
        "중상급"
    } else if p >= 30 {
        "보통"
    } else {
        "하급"
    }
}

fn is_crafted(item: &Item, slot_key: &str, vals: &IndexMap<String, f64>) -> bool {
    if matches!(slot_key, "jewel" | "small_charm" | "large_charm" | "grand_charm")
        || matches!(item.kind.as_str(), "jewel" | "charm" | "magic")
    {
        return false;
    }
    let get = |k: &str| vals.get(k).copied().unwrap_or(0.0);
    if slot_key == "amulet"
        && (get("fcr") > 10.0
            || get("mana") > 90.0
            || get("life") > 60.0
            || get("lifedrainmindam") > 6.0
            || (item.kind == "other" && get("mana_regen") >= 4.0))
    {
        return true;
    }
    if slot_key == "gloves" && (get("cb") >= 5.0 || get("lifedrainmindam") > 3.0) {
        return true;
    }
    if slot_key == "ring"
        && (get("str") > 20.0 || get("life") > 40.0 || get("lifedrainmindam") > 8.0)
    {
        return true;
    }
    if item.kind == "other"
        && CRAFTABLE_SLOTS.contains(&slot_key)
        && (get("mana_regen") >= 4.0 || get("cb") >= 5.0)
    {
        return true;
    }
    false
}

fn is_tiara_diadem(item: &Item) -> bool {
    let s = format!("{} {} {}", item.base, item.ko, item.en).to_lowercase();
    ["tiara", "diadem", "티아라", "다이어뎀"]
        .iter()
        .any(|t| s.contains(t))
}

fn special_safeguards(item: &Item, vals: &IndexMap<String, f64>, slot_key: &str) -> Vec<String> {
    let mut guards: Vec<String> = Vec::new();
    let opt_str: String = item
        .options
        .iter()
        .map(|r| format!("{} {}", r[0], r[1]))
        .collect::<Vec<_>>()
        .join(" ");
    let raw = format!("{} {}", item.raw, opt_str);
    let sock = item
        .sockets
        .max(vals.get("sockets").copied().unwrap_or(0.0) as i32);
    let (_, sk) = max_class_skill(vals);
    let get = |k: &str| vals.get(k).copied().unwrap_or(0.0);

    if item.ethereal && RE_SELF_REPAIR.is_match(&raw) {
        guards.push("무형(에테리얼) + 자가수리/파괴불가 (PVP·특수 고가 가능)".to_string());
    }
    // Slots whose verdict rule scores sockets itself (and keeps its own 4-socket guards) skip this.
    if matches!(item.kind.as_str(), "rare" | "magic" | "other")
        && sock >= 2
        && !matches!(slot_key, "body_armor" | "shield" | "claw" | "orb" | "pelt" | "barb_helm" | "necro_head")
    {
        guards.push(format!("{sock}홈 보유 (레어·매직 다중 홈 고가 티어)"));
    }
    if RE_FOOLS_VISIO.is_match(&raw) {
        guards.push("레벨 비례 맥뎀/어레(어리석음·비저너리 접사 · PVP 고가 가능)".to_string());
    }
    if matches!(item.kind.as_str(), "rare" | "magic") && get("ed") >= 250.0 {
        guards.push(format!("고증뎀 {}% (물리 레어 고가 가능)", fmt_g(get("ed"))));
    }
    if slot_key == "body_armor"
        && item.kind == "magic"
        && sock >= 4
        && (get("life") >= 70.0 || get("fhr") >= 24.0)
    {
        guards.push("매직 4홈 피갑/패힛갑 (최상급 PVP·재료 가능)".to_string());
    }
    if slot_key == "shield" && item.kind == "magic" && sock >= 4 {
        guards.push("매직 4홈 방패 (쌍패 모너크 등 초고가 가능)".to_string());
    }
    if matches!(slot_key, "circlet" | "amulet")
        && item.kind == "magic"
        && sk >= 3.0
        && (get("life") >= 75.0 || get("fcr") >= 10.0 || get("mf") >= 25.0 || get("gf") >= 60.0)
    {
        guards.push(format!(
            "매직 +3스킬 트리 고옵션 조합 (생명 {} / 패캐 {}%)",
            fmt_g(get("life")),
            fmt_g(get("fcr"))
        ));
    }
    if slot_key == "circlet"
        && item.kind == "magic"
        && is_tiara_diadem(item)
        && sock >= 3
        && (get("frw") >= 20.0 || get("fcr") >= 20.0 || get("life") >= 70.0)
    {
        guards.push("매직 3홈 티아라/다이어뎀 고가 조합".to_string());
    }
    if slot_key == "javelin" && sk >= 5.0 && get("ias") >= 30.0 {
        guards.push(format!(
            "고스킬·고공속 재벌린 (+{}스킬 / {}% 공속)",
            fmt_g(sk),
            fmt_g(get("ias"))
        ));
    }
    if matches!(slot_key, "orb" | "claw" | "pelt" | "barb_helm")
        && sk >= 2.0
        && (get("fcr") >= 20.0 || get("ias") >= 20.0 || sock >= 2)
    {
        guards.push(format!(
            "직업 전용 {slot_key} 고스킬·핵심옵션 조합 (단일 스킬 합산 시 초고가 가능)"
        ));
    }
    if slot_key == "small_charm" && RE_POISON_SC.is_match(&raw) {
        guards.push("고독 피해 스몰참 (독참 거래 가능)".to_string());
    }
    if matches!(item.kind.as_str(), "rare" | "magic" | "jewel" | "charm")
        && item.level.is_some_and(|l| (1..=30).contains(&l))
    {
        let good_n = [
            "fcr", "frw", "fhr", "ias", "life", "mana", "@res", "str", "dex", "ed", "max_dmg",
        ]
        .iter()
        .filter(|k| get(k) > 0.0)
        .count();
        if sk >= 2.0
            || good_n >= 3
            || (slot_key == "jewel"
                && (get("ed") >= 18.0 || get("max_dmg") >= 14.0 || get("@res") >= 10.0))
        {
            guards.push(format!(
                "요구 레벨 {} 이하 저렙 듀얼(LLD) 가능성",
                item.level.unwrap()
            ));
        }
    }
    if RE_TELE_CHARGES.is_match(&raw) {
        guards.push("순간이동 충전 보유 (초반/유틸 거래·사용 가능)".to_string());
    }
    guards
}

pub fn listing_tier_gap(listing: &Listing, item: &Item) -> Option<TierGap> {
    listing_tier_gap_with_rolls(listing, item, &[])
}

pub fn listing_tier_gap_with_rolls(
    listing: &Listing,
    item: &Item,
    key_rolls: &[KeyRoll],
) -> Option<TierGap> {
    let (mut my_vals, _) = item_option_map(item);
    // Collect all numeric values per canonical key so duplicate rows (e.g. Grief base weapon
    // "피해 24" vs runeword roll "피해 +395") disambiguate cleanly even without GameData.
    let mut all_my_vals: IndexMap<String, Vec<f64>> = IndexMap::new();
    for [label, raw_v, _] in &item.options {
        let Some(v) = crate::text::number_str(raw_v) else { continue };
        let k = crate::text::option_key(label);
        if !k.is_empty() {
            all_my_vals.entry(k).or_default().push(v);
        }
    }
    for kr in key_rolls {
        my_vals.insert(kr.key.clone(), kr.value);
    }
    let lopts = &listing.options;
    let name_en = item.en.trim().to_lowercase();
    let get_my = |k: &str| my_vals.get(k).copied().unwrap_or(0.0);

    // 1. Ethereal mismatch
    if let Some(eth_v) = lopts.get("ethereal") {
        let l_eth = json_val_truthy(eth_v);
        if l_eth != item.ethereal {
            let (slot_k_eth, _) = detect_slot(item);
            if !NON_ETHEREAL_SLOTS.contains(&slot_k_eth)
                && (ETH_CRITICAL_NAMES.contains(&name_en.as_str())
                    || matches!(item.kind.as_str(), "rare" | "magic" | "base"))
            {
                let lbl = if l_eth { "무형 매물" } else { "일반(비무형) 매물" };
                return Some(TierGap {
                    cap: 45,
                    reason: format!("무형 여부 다름 ({lbl})"),
                });
            }
        }
    }

    // 2. Named item cliff breakpoints
    if is_named_kind(&item.kind) {
        let has_roll_key = |k: &str| key_rolls.iter().any(|kr| kr.key == k);
        for &(key, thresh, lbl, cap, _) in named_breakpoints(&name_en) {
            let mut mv = my_vals.get(key).copied();
            if !has_roll_key(key) {
                if let Some(list) = all_my_vals.get(key) {
                    if list.len() > 1 {
                        if let Some(&best) = list.iter().max_by(|a, b| a.abs().total_cmp(&b.abs())) {
                            mv = Some(best);
                        }
                    }
                }
            }
            if mv.is_none() && key == "oskill:Battle Orders" {
                mv = my_vals.get("oskill").copied();
            }
            let lv = listing_val(listing, key);
            if let (Some(m), Some(l)) = (mv, lv) {
                if (m.abs() >= thresh) != (l.abs() >= thresh) {
                    let side = if l.abs() >= thresh {
                        format!("{lbl} 매물")
                    } else {
                        format!("{lbl} 미달 매물")
                    };
                    return Some(TierGap { cap, reason: side });
                }
            }
        }
    }

    // 3. Rare / Magic / Charm / Jewel slot cliff breakpoints
    if matches!(item.kind.as_str(), "rare" | "magic" | "charm" | "jewel" | "other")
        && !lopts.is_empty()
    {
        let (slot_key, _) = detect_slot(item);

        // Magic Tiara/Diadem 3os vs <=2os
        if slot_key == "circlet" && item.kind == "magic" && is_tiara_diadem(item) {
            if let Some(l_sock) = lopts.get("sockets").and_then(json_val_as_f64) {
                let my_sock = item.sockets.max(get_my("sockets") as i32);
                if (my_sock >= 3) != ((l_sock as i32) >= 3) {
                    return Some(TierGap {
                        cap: 48,
                        reason: if (l_sock as i32) >= 3 {
                            "3홈 매물".to_string()
                        } else {
                            "2홈 이하 매물".to_string()
                        },
                    });
                }
            }
        }

        // 2+ sockets vs 0~1 sockets
        if matches!(
            slot_key,
            "circlet" | "orb" | "claw" | "pelt" | "barb_helm" | "shield" | "body_armor"
        ) {
            if let Some(l_sock) = lopts.get("sockets").and_then(json_val_as_f64) {
                let my_sock = item.sockets.max(get_my("sockets") as i32);
                if (my_sock >= 2) != ((l_sock as i32) >= 2) {
                    return Some(TierGap {
                        cap: 50,
                        reason: if (l_sock as i32) >= 2 {
                            "2홈+ 매물".to_string()
                        } else {
                            "0~1홈 매물".to_string()
                        },
                    });
                }
            }
        }

        match slot_key {
            "circlet" => {
                let (_, my_sk) = max_class_skill(&my_vals);
                if let Some(l_sk) = listing_max_class_skill(lopts) {
                    if (my_sk >= 2.0) != (l_sk >= 2.0) {
                        return Some(TierGap {
                            cap: 48,
                            reason: if l_sk >= 2.0 { "2스킬+ 매물" } else { "1스킬 매물" }.to_string(),
                        });
                    }
                }
                if let Some(l_fcr) = listing_val(listing, "fcr") {
                    if (get_my("fcr") >= 20.0) != (l_fcr >= 20.0) {
                        return Some(TierGap {
                            cap: 50,
                            reason: if l_fcr >= 20.0 { "20패캐 매물" } else { "20패캐 미달" }.to_string(),
                        });
                    }
                }
            }
            "amulet" => {
                let (_, my_sk) = max_class_skill(&my_vals);
                if let Some(l_sk) = listing_max_class_skill(lopts) {
                    if (my_sk >= 2.0) != (l_sk >= 2.0) {
                        return Some(TierGap {
                            cap: 48,
                            reason: if l_sk >= 2.0 { "2스킬+ 매물" } else { "1스킬 매물" }.to_string(),
                        });
                    }
                }
                if let Some(l_fcr) = listing_val(listing, "fcr") {
                    if (get_my("fcr") >= 10.0) != (l_fcr >= 10.0) {
                        return Some(TierGap {
                            cap: 52,
                            reason: if l_fcr >= 10.0 { "패캐 매물" } else { "노패캐 매물" }.to_string(),
                        });
                    }
                }
            }
            "ring" => {
                if let Some(l_fcr) = listing_val(listing, "fcr") {
                    if (get_my("fcr") >= 10.0) != (l_fcr >= 10.0) {
                        return Some(TierGap {
                            cap: 50,
                            reason: if l_fcr >= 10.0 { "10패캐링 매물" } else { "노패캐링 매물" }.to_string(),
                        });
                    }
                }
            }
            "gloves" => {
                if let Some(l_ias) = listing_val(listing, "ias") {
                    if (get_my("ias") >= 20.0) != (l_ias >= 20.0) {
                        return Some(TierGap {
                            cap: 48,
                            reason: if l_ias >= 20.0 { "20공속 매물" } else { "20공속 미달" }.to_string(),
                        });
                    }
                }
            }
            "boots" => {
                if let Some(l_frw) = listing_val(listing, "frw") {
                    if (get_my("frw") >= 30.0) != (l_frw >= 30.0) {
                        return Some(TierGap {
                            cap: 52,
                            reason: if l_frw >= 30.0 { "30달려 매물" } else { "30달려 미달" }.to_string(),
                        });
                    }
                }
            }
            "grand_charm" => {
                let (_, my_sk) = max_class_skill(&my_vals);
                let l_sk = listing_max_class_skill(lopts);
                let l_life = listing_val(listing, "life");
                if my_sk >= 1.0 && l_sk.is_some_and(|x| x >= 1.0) {
                    if let Some(ll) = l_life {
                        if (get_my("life") >= 35.0) != (ll >= 35.0) {
                            return Some(TierGap {
                                cap: 50,
                                reason: if ll >= 35.0 { "고급 피참(35+) 매물" } else { "저피 스킬참" }.to_string(),
                            });
                        }
                    }
                }
            }
            "jewel" => {
                if let Some(l_ias) = listing_val(listing, "ias") {
                    if (get_my("ias") >= 15.0) != (l_ias >= 15.0) {
                        return Some(TierGap {
                            cap: 50,
                            reason: if l_ias >= 15.0 { "15공속 주얼" } else { "15공속 미달" }.to_string(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn slot_stat_ref(
    slot_key: &str,
    stat_key: &str,
    item: &Item,
    crafted: bool,
    raw_skill_key: &str,
) -> Option<(f64, f64, &'static str, &'static str)> {
    let base = slot_affix_base(slot_key, stat_key)?;
    let is_magic = item.kind == "magic";
    if stat_key == "class_skills" && is_magic && matches!(slot_key, "circlet" | "amulet" | "gloves") {
        if raw_skill_key.starts_with("skill_") {
            return Some((1.0, 3.0, "", "매직 스킬트리 최대 +3"));
        }
        return Some((1.0, 2.0, "", "매직 직업 전체 스킬 최대 +2 (단일 트리 최대 +3)"));
    }
    if slot_key == "amulet" {
        if stat_key == "fcr" && crafted {
            return Some((5.0, 20.0, "%", "크래프트 캐스터 목걸이 최대 20%"));
        }
        if stat_key == "mana" {
            if is_magic {
                return Some((10.0, 120.0, "", "매직 목걸이 마나 최대 +120"));
            }
            if crafted {
                return Some((10.0, 110.0, "", "크래프트 캐스터 목걸이 마나 최대 +110"));
            }
        }
        if stat_key == "mf" && is_magic {
            return Some((5.0, 50.0, "%", "매직 목걸이 매찬 접두+접미 합산 최대 50%"));
        }
        if stat_key == "life" {
            if is_magic {
                return Some((10.0, 100.0, "", "매직 목걸이 생명력 최대 +100"));
            }
            if crafted {
                return Some((10.0, 80.0, "", "크래프트 블러드 목걸이 생명력 최대 +80"));
            }
        }
        if stat_key == "lifedrainmindam" && crafted {
            return Some((1.0, 10.0, "%", "크래프트 블러드 목걸이 라흡 최대 10%"));
        }
    }
    if slot_key == "circlet" {
        if stat_key == "life" && is_magic {
            return Some((10.0, 100.0, "", "매직 써클릿 생명력 최대 +100"));
        }
        if stat_key == "sockets" {
            if is_magic {
                if is_tiara_diadem(item) {
                    return Some((1.0, 3.0, "", "매직 티아라/다이어뎀 최대 3홈 (스킬 접두사 보유 시 라주크 최대 2홈)"));
                }
                return Some((1.0, 2.0, "", "매직 써클릿/코로니트 최대 2홈"));
            }
            return Some((1.0, 2.0, "", "레어 최대 2홈 (접두사 전용 · 라주크 최대 1홈)"));
        }
    }
    if slot_key == "ring" && crafted {
        if stat_key == "str" {
            return Some((1.0, 25.0, "", "크래프트 블러드 반지 힘 최대 +25"));
        }
        if stat_key == "life" {
            return Some((10.0, 60.0, "", "크래프트 블러드 반지 생명력 최대 +60"));
        }
        if stat_key == "lifedrainmindam" {
            return Some((1.0, 11.0, "%", "크래프트 블러드 반지 라흡 최대 11%"));
        }
    }
    if slot_key == "gloves" && crafted && stat_key == "lifedrainmindam" {
        return Some((1.0, 6.0, "%", "크래프트 블러드 장갑 라흡 최대 6%"));
    }
    if slot_key == "jewel" {
        if is_magic && stat_key == "max_dmg" {
            return Some((5.0, 30.0, "", "매직 주얼 맥뎀 접두+접미 합산 최대 +30"));
        }
        if item.kind == "rare" {
            if stat_key == "ed" {
                return Some((5.0, 30.0, "%", "레어 주얼 증뎀 최대 30% (매직 최대 40%)"));
            }
            if stat_key == "@res" {
                return Some((5.0, 10.0, "", "레어 주얼 올레 최대 +10 (매직 최대 +15)"));
            }
        }
    }
    Some(base)
}

fn build_slot_stats(
    slot_key: &str,
    item: &Item,
    vals: &IndexMap<String, f64>,
    units: &IndexMap<String, String>,
    crafted: bool,
    required_missing: &[(String, String, String, String)],
) -> Vec<StatBreakdown> {
    let mut rows: Vec<StatBreakdown> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    let (sk_k, sk_v) = max_class_skill(vals);
    if let Some(ref sk_key) = sk_k {
        if sk_v > 0.0 {
            seen.insert(sk_key.clone());
            if let Some((lo, hi, _, note)) =
                slot_stat_ref(slot_key, "class_skills", item, crafted, sk_key)
            {
                let pct = 100.min(py_round_i64(100.0 * sk_v / hi.max(1.0)));
                rows.push(StatBreakdown {
                    key: sk_key.clone(),
                    label: short_label(sk_key, ""),
                    value_text: format!("+{}", fmt_g(sk_v)),
                    range_text: format!("{}~{} (최대 +{})", fmt_g(lo), fmt_g(hi), fmt_g(hi)),
                    pct: Some(pct),
                    grade: grade_for_pct(Some(pct)).to_string(),
                    impact: note.to_string(),
                    missing_required: false,
                });
            } else {
                rows.push(StatBreakdown {
                    key: sk_key.clone(),
                    label: short_label(sk_key, ""),
                    value_text: format!("+{}", fmt_g(sk_v)),
                    range_text: "최대 +2~+3".to_string(),
                    pct: None,
                    grade: "핵심".to_string(),
                    impact: "직업/트리 스킬".to_string(),
                    missing_required: false,
                });
            }
        }
    }

    // Roll-table ranges & staffmod skill labels matched from d2data (magic affixes, automods,
    // single-skill staffmods). Reuses the same raw-line key resolution as `item_key_rolls` so
    // raw compact slugs like "번개파수기3암살자전용" map cleanly to their Korean skill name.
    let mut check_by_key: IndexMap<String, &crate::game_data::OptionCheck> = IndexMap::new();
    let mut raw_key_to_check: IndexMap<String, String> = IndexMap::new();
    for (k, c) in &item.option_checks {
        if c.status != "variable" || c.min >= c.max || c.value.is_none() {
            continue;
        }
        let rk = crate::model::parse_option(&c.raw)
            .and_then(|row| option_row_key(&row[0], &item.raw))
            .map(|r| canonical_check_alias(&r).to_string());
        let ck = canonical_check_alias(k).to_string();
        let key = match rk {
            Some(ref r) if r.starts_with("oskill:") && ck.starts_with("skill:") => r.clone(),
            _ => ck,
        };
        check_by_key.entry(key.clone()).or_insert(c);
        if let Some(r) = rk {
            let is_stat =
                crate::text::OPTIONS.iter().any(|(o, _)| *o == r) || roll_weight(&r).is_some();
            if r == key || !is_stat {
                raw_key_to_check.entry(r).or_insert_with(|| key.clone());
            }
        }
    }

    let mut ordered: Vec<(f64, String, String, f64)> = Vec::new();
    let mut planned: BTreeSet<String> = seen.clone();
    for (k, &v) in vals {
        if seen.contains(k) || v == 0.0 {
            continue;
        }
        let resolved_k = raw_key_to_check.get(k).cloned().unwrap_or_else(|| k.clone());
        if !planned.insert(resolved_k.clone()) {
            continue;
        }
        let w = roll_weight(&resolved_k).unwrap_or(if resolved_k.starts_with("skill:") {
            3.0
        } else {
            1.0
        });
        ordered.push((w, k.clone(), resolved_k, v));
    }
    for (ck, c) in &check_by_key {
        let Some(v) = c.value else { continue };
        if v == 0 || !planned.insert(ck.clone()) {
            continue;
        }
        let w = roll_weight(ck).unwrap_or(if ck.starts_with("skill:") { 3.0 } else { 1.5 });
        ordered.push((w, ck.clone(), ck.clone(), f64::from(v)));
    }
    ordered.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.total_cmp(&a.3))
    });

    for (w, orig_k, k, v) in ordered {
        let unit = units
            .get(&orig_k)
            .or_else(|| units.get(&k))
            .cloned()
            .unwrap_or_default();
        if let Some((_, hi, u, note)) = slot_stat_ref(slot_key, &k, item, crafted, "") {
            let final_u = if !u.is_empty() { u } else { unit.as_str() };
            let pct = py_round_i64(100.0 * v.abs() / hi.max(1.0)).clamp(0, 100);
            rows.push(StatBreakdown {
                key: k.clone(),
                label: short_label(&k, ""),
                value_text: format!("{}{final_u}", fmt_g(v)),
                range_text: format!("최대 {}{final_u}", fmt_g(hi)),
                pct: Some(pct),
                grade: grade_for_pct(Some(pct)).to_string(),
                impact: note.to_string(),
                missing_required: false,
            });
        } else if let Some(c) = check_by_key.get(&k) {
            let lo = c.min as f64;
            let hi = c.max as f64;
            let is_single_skill = k.starts_with("skill:") || k.starts_with("oskill:");
            let final_u = if !c.unit.is_empty() {
                c.unit.as_str()
            } else {
                unit.as_str()
            };
            let pct = py_round_i64(100.0 * ((v - lo) / (hi - lo)).clamp(0.0, 1.0));
            let value_text = if is_single_skill {
                format!("+{}", fmt_g(v))
            } else {
                format!("{}{final_u}", fmt_g(v))
            };
            let range_text = if is_single_skill {
                format!("+{}~+{} (최대 +{})", fmt_g(lo), fmt_g(hi), fmt_g(hi))
            } else {
                format!(
                    "{}~{}{final_u} (최대 {}{final_u})",
                    fmt_g(lo),
                    fmt_g(hi),
                    fmt_g(hi)
                )
            };
            let impact = if is_single_skill {
                "직업 단일 기술"
            } else if item.kind == "base" {
                "베이스 자동 옵션"
            } else {
                "접사 변동 범위"
            };
            rows.push(StatBreakdown {
                key: k.clone(),
                label: short_label(&k, &c.label),
                value_text,
                range_text,
                pct: Some(pct),
                grade: grade_for_pct(Some(pct)).to_string(),
                impact: impact.to_string(),
                missing_required: false,
            });
        } else {
            let impact = if w >= 2.2 { "주요 옵션" } else { "보조 옵션" };
            rows.push(StatBreakdown {
                key: k.clone(),
                label: short_label(&k, ""),
                value_text: format!("{}{unit}", fmt_g(v)),
                range_text: "-".to_string(),
                pct: None,
                grade: "참고".to_string(),
                impact: impact.to_string(),
                missing_required: false,
            });
        }
    }

    for (m_key, m_label, m_max, m_desc) in required_missing {
        if !vals.contains_key(m_key) && !(m_key == "class_skills" && sk_k.is_some()) {
            rows.push(StatBreakdown {
                key: m_key.clone(),
                label: m_label.clone(),
                value_text: "없음 (0)".to_string(),
                range_text: m_max.clone(),
                pct: Some(0),
                grade: "미달".to_string(),
                impact: m_desc.clone(),
                missing_required: true,
            });
        }
    }
    rows
}

fn affix_capacity_summary(
    item: &Item,
    slot_key: &str,
    vals: &IndexMap<String, f64>,
    crafted: bool,
) -> (String, String) {
    let def_is_affix = matches!(
        slot_key,
        "small_charm" | "large_charm" | "grand_charm" | "jewel"
    );
    // Staff mods (+1~3 single skills on class items) are not prefix/suffix affixes.
    let staff_lines: BTreeSet<String> = item
        .option_checks
        .iter()
        .filter(|(k, _)| k.starts_with("skill:"))
        .map(|(_, c)| compact(&c.raw))
        .collect();
    let mut obs_lines = 0usize;
    if !item.options.is_empty() {
        for row in &item.options {
            let lbl = row[0].trim();
            if lbl.is_empty() {
                continue;
            }
            let c = compact(lbl);
            if HEADER_PREFIXES.iter().any(|p| c.starts_with(p)) || staff_lines.contains(&c) {
                continue;
            }
            let k = option_key(lbl);
            if HEADER_NON_AFFIX_KEYS.contains(&k.as_str()) || (k == "def" && !def_is_affix) {
                continue;
            }
            obs_lines += 1;
        }
    } else {
        obs_lines = vals
            .iter()
            .filter(|(k, v)| {
                !HEADER_NON_AFFIX_KEYS.contains(&k.as_str())
                    && (k.as_str() != "def" || def_is_affix)
                    && **v != 0.0
            })
            .count();
    }

    let useful_n = vals
        .iter()
        .filter(|(k, v)| {
            **v > 0.0
                && (USEFUL_AFFIX_KEYS.contains(&k.as_str())
                    || is_skill_key(k)
                    || (k.as_str() == "def" && def_is_affix))
        })
        .count();

    if crafted {
        let badge = format!("고정 3~4 + 랜덤 최대 4접사 · {obs_lines}줄 (유효 {useful_n})");
        let text = format!("크래프트(레시피 고정 3~4 + 랜덤 최대 4접사 · 접두 최대 3/접미 최대 3) · 현재 {obs_lines}줄 인식 · 핵심 유효옵 {useful_n}개");
        return (badge, text);
    }
    if slot_key == "jewel" {
        if item.kind == "rare" {
            let extra = if obs_lines > 4 { " (복합 접사·합산 표기 포함)" } else { "" };
            return (
                format!("최대 4접사 · {obs_lines}줄 (유효 {useful_n})"),
                format!("레어 주얼 최대 4접사(접두·접미 합산) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개"),
            );
        }
        if item.kind == "magic" {
            let extra = if obs_lines > 2 { " (복합 접사·합산 표기 포함)" } else { "" };
            return (
                format!("최대 2접사 · {obs_lines}줄 (유효 {useful_n})"),
                format!("매직 주얼 최대 2접사(접두 1 · 접미 1) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개"),
            );
        }
        return (
            format!("매직 2 / 레어 4접사 · {obs_lines}줄 (유효 {useful_n})"),
            format!("주얼(매직 최대 2접사 / 레어 최대 4접사) · 현재 {obs_lines}줄 인식 · 핵심 유효옵 {useful_n}개"),
        );
    }
    if item.kind == "rare" {
        let extra = if obs_lines > 6 { " (복합 접사·합산 표기 포함)" } else { "" };
        return (
            format!("최대 6접사 · {obs_lines}줄 (유효 {useful_n})"),
            format!("레어 장비 최대 6접사(접두 최대 3 · 접미 최대 3) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개"),
        );
    }
    if matches!(item.kind.as_str(), "magic" | "charm") {
        let kind_lbl = if item.kind == "charm" { "매직 부적" } else { "매직 장비" };
        let extra = if obs_lines > 2 { " (복합 접사 포함)" } else { "" };
        return (
            format!("최대 2접사 · {obs_lines}줄 (유효 {useful_n})"),
            format!("{kind_lbl} 최대 2접사(접두 1 · 접미 1) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개"),
        );
    }
    (String::new(), String::new())
}

/// Pick groups of a Renewed (crafted) sunder charm, keyed by lowercase English name.
/// Source: d2data propertygroups.json <Family>-Affix1..4,6 (PickMode 2, one option each).
fn renewed_sunder_groups(name_en: &str) -> Option<[&'static [&'static str]; 5]> {
    let attack: &'static [&'static str] = match name_en.strip_prefix("renewed ")? {
        "cold rupture" => &["passive_cold_mastery", "passive_cold_pierce"],
        "flame rift" => &["passive_fire_mastery", "passive_fire_pierce"],
        "crack of the heavens" => &["passive_ltng_mastery", "passive_ltng_pierce"],
        "rotting fissure" => &["passive_pois_mastery", "passive_pois_pierce"],
        "bone break" => &["ed", "passive_dmg_pierce"],
        "black cleft" => &["passive_mag_mastery", "passive_mag_pierce"],
        _ => return None,
    };
    Some([
        attack,
        &["mf", "gf"],
        &["life", "mana"],
        &["frw", "fhr", "all_stats"],
        &["magic_damage_reduction", "flat_dr"],
    ])
}

fn build_named_appraisal(item: &Item, vals: &IndexMap<String, f64>, game: &GameData) -> Appraisal {
    let key_rolls = item_key_rolls(item, game);
    let name_ko = if !item.ko.is_empty() {
        item.ko.as_str()
    } else if !item.en.is_empty() {
        item.en.as_str()
    } else {
        "아이템"
    };
    let name_en = item.en.trim().to_lowercase();
    let kind_lbl = match item.kind.as_str() {
        "unique" => "유니크",
        "runeword" => "룬워드",
        "set" => "세트",
        "rune" => "룬",
        other => other,
    };
    let slot_label = format!("{kind_lbl} · {name_ko}");

    if item.kind == "rune" {
        let (lbl, fg, bg) = verdict_meta("tradeable");
        return Appraisal {
            code: "tradeable".to_string(),
            label: lbl.to_string(),
            fg: fg.to_string(),
            bg: bg.to_string(),
            slot_label,
            summary: format!("{name_ko} — 화폐/재료 룬입니다. 시세 탭에서 현재 거래가를 확인하세요."),
            short_warning: String::new(),
            reasons: vec![("참고".to_string(), "룬은 변동 옵션이 없는 표준 화폐/재료입니다.".to_string())],
            safeguards: Vec::new(),
            stats: Vec::new(),
        };
    }

    let mut reasons: Vec<(String, String)> = Vec::new();
    let mut stats: Vec<StatBreakdown> = Vec::new();
    let safeguards = special_safeguards(item, vals, "");

    for kr in &key_rolls {
        let pct_i = kr.pct().map(|p| py_round_i64(p * 100.0));
        let grade = grade_for_pct(pct_i).to_string();
        let rng = match (kr.low, kr.high) {
            (Some(lo), Some(hi)) => {
                format!("{}~{}{} (최대 {}{})", fmt_g(lo), fmt_g(hi), kr.unit, fmt_g(hi), kr.unit)
            }
            _ => "고정/미등록".to_string(),
        };
        let impact = if kr.weight >= 2.8 {
            "핵심 가격 옵션"
        } else if kr.weight >= 2.0 {
            "주요 옵션"
        } else {
            "보조 옵션"
        };
        stats.push(StatBreakdown {
            key: kr.key.clone(),
            label: kr.label.clone(),
            value_text: kr.fmt_value(),
            range_text: rng,
            pct: pct_i,
            grade,
            impact: impact.to_string(),
            missing_required: false,
        });
    }

    let mut resolved_vals = vals.clone();
    for kr in &key_rolls {
        resolved_vals.insert(kr.key.clone(), kr.value);
    }

    let mut bp_hits: Vec<(&str, &str)> = Vec::new();
    let mut bp_misses: Vec<(&str, &str, f64)> = Vec::new();
    for &(key, thresh, lbl, _, desc) in named_breakpoints(&name_en) {
        let mut mv = resolved_vals.get(key).copied();
        if mv.is_none() && key == "oskill:Battle Orders" {
            mv = resolved_vals.get("oskill").copied();
        }
        let Some(m) = mv else { continue };
        if m.abs() >= thresh {
            bp_hits.push((lbl, desc));
            reasons.push(("충족".to_string(), format!("{lbl} 충족 ({}) — {desc}", fmt_g(m.abs()))));
        } else {
            bp_misses.push((lbl, desc, m.abs()));
            reasons.push(("미달".to_string(), format!("{lbl} 미달 (현재 {}) — {desc}", fmt_g(m.abs()))));
        }
    }

    if ETH_CRITICAL_NAMES.contains(&name_en.as_str()) {
        if item.ethereal {
            reasons.push(("충족".to_string(), "무형(에테리얼) — 용병/투척 핵심 프리미엄 조건 충족".to_string()));
        } else {
            reasons.push(("주의".to_string(), "일반(비무형) — 이 아이템은 무형(에테리얼) 매물과 가격 차이가 큽니다.".to_string()));
        }
    }

    let (overall_pct, tier) = roll_grade(&key_rolls);
    if let Some(op) = overall_pct {
        reasons.insert(0, ("수치".to_string(), format!("핵심 변동 옵션 종합 달성률 {op}% ({tier})")));
    }

    // Renewed sunder charms roll one option from each of 5 pick groups; grade only a complete read.
    if let Some(groups) = renewed_sunder_groups(&name_en) {
        let picked: Vec<usize> = groups
            .iter()
            .map(|g| g.iter().filter(|k| key_rolls.iter().any(|r| r.key == **k)).count())
            .collect();
        let found = picked.iter().filter(|&&n| n == 1).count();
        let dup = picked.iter().any(|&n| n > 1);
        reasons.push(("추가 옵션".to_string(), format!("선택 옵션 {found}/{}그룹 판독", groups.len())));
        if found < groups.len() || dup {
            let why = if dup { "같은 그룹 옵션 중복" } else { "일부 옵션 미판독" };
            let (lbl, fg, bg) = verdict_meta("check_needed");
            return Appraisal {
                code: "check_needed".to_string(),
                label: lbl.to_string(),
                fg: fg.to_string(),
                bg: bg.to_string(),
                slot_label,
                summary: format!(
                    "{name_ko} — 추가 옵션 {found}/{}그룹만 확인됨 ({why}) · 툴팁 전체가 보이게 다시 캡처하세요",
                    groups.len()
                ),
                short_warning: format!("추가 옵션 {found}/{}그룹 판독 — 등급 보류", groups.len()),
                reasons,
                safeguards,
                stats,
            };
        }
    }

    let is_high_utility = HIGH_VALUE_NAMED.contains(&name_en.as_str());
    if is_high_utility {
        reasons.push((
            "고가 품목".to_string(),
            format!("{name_ko}는 변동 수치가 낮아도 기본 거래 가치가 높은 핵심 엔드게임 품목입니다."),
        ));
    }

    let (mut code, summary, mut warn) = if !bp_hits.is_empty() && overall_pct.is_none_or(|p| p >= 70) {
        let hit_str = bp_hits.iter().map(|x| x.0).collect::<Vec<_>>().join(", ");
        let t = if !tier.is_empty() { tier } else { "상급" };
        ("jackpot", format!("{name_ko} — 핵심 컷라인({hit_str}) 충족 · {t} (거래 가치 높음)"), String::new())
    } else if overall_pct.is_some_and(|p| p >= 85) {
        let op = overall_pct.unwrap();
        ("jackpot", format!("{name_ko} — 핵심 변동 수치 {op}% ({tier}) · 상급~으뜸 구간"), String::new())
    } else if !bp_misses.is_empty() {
        let c = if is_high_utility || overall_pct.is_none_or(|p| p >= 45) { "tradeable" } else { "self_use" };
        let miss_txt = bp_misses.iter().map(|x| x.0).collect::<Vec<_>>().join(", ");
        (
            c,
            format!("{name_ko} — {miss_txt} 미달 (상급·으뜸 매물보다 시세 낮음 · 하급/일반 시세 확인)"),
            format!("핵심 컷라인 미달({miss_txt}) — 상급 매물 가격과 차이 클 수 있음"),
        )
    } else if is_high_utility {
        let sum = if let Some(op) = overall_pct {
            format!("{name_ko} — 엔드게임 핵심 품목 (수치 {op}% · {tier}) · 거래 가능")
        } else {
            format!("{name_ko} — 엔드게임 핵심 품목 · 거래소 시세 확인")
        };
        let w = if let Some(op) = overall_pct {
            if op < 35 {
                format!("변동 수치 하급({op}%) — 상급/으뜸 매물보다 실거래가 낮음")
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        ("tradeable", sum, w)
    } else if let Some(op) = overall_pct {
        if op >= 45 {
            ("tradeable", format!("{name_ko} — 핵심 변동 수치 {op}% ({tier}) · 일반 시세 구간"), String::new())
        } else {
            (
                "self_use",
                format!("{name_ko} — 핵심 변동 수치 {op}% ({tier}) · 하급 구간 (내수용 또는 저가 거래)"),
                format!("핵심 수치 하급({op}%) — 상급 매물보다 실거래가 낮을 수 있음"),
            )
        }
    } else {
        ("check_needed", format!("{name_ko} — 고정 옵션 위주이거나 변동 수치 미확인 (거래소 시세 직접 확인)"), String::new())
    };

    if !safeguards.is_empty() && matches!(code, "charsi_hint" | "self_use") {
        code = "check_needed";
        warn = "특수 고가 옵션 감지 — 직접 시세 확인 필요".to_string();
    }
    let (lbl, fg, bg) = verdict_meta(code);
    Appraisal {
        code: code.to_string(),
        label: lbl.to_string(),
        fg: fg.to_string(),
        bg: bg.to_string(),
        slot_label,
        summary,
        short_warning: warn,
        reasons,
        safeguards,
        stats,
    }
}

pub fn appraise_item(item: &Item, game: &GameData) -> Appraisal {
    if item.ko.is_empty() && item.en.is_empty() && item.options.is_empty() {
        let (lbl, fg, bg) = verdict_meta("check_needed");
        return Appraisal {
            code: "check_needed".to_string(),
            label: lbl.to_string(),
            fg: fg.to_string(),
            bg: bg.to_string(),
            slot_label: "아이템 없음".to_string(),
            summary: "스크린샷을 붙여넣거나 아이템을 입력하면 상세 판별 결과가 표시됩니다.".to_string(),
            short_warning: String::new(),
            reasons: Vec::new(),
            safeguards: Vec::new(),
            stats: Vec::new(),
        };
    }

    let (mut vals, units) = item_option_map(item);
    if item.sockets > 0 && (item.sockets as f64) > vals.get("sockets").copied().unwrap_or(0.0) {
        vals.insert("sockets".to_string(), item.sockets as f64);
    }
    if is_named_kind(&item.kind) || item.kind == "rune" {
        return build_named_appraisal(item, &vals, game);
    }

    let (slot_key, slot_ko) = detect_slot_in(item, game);
    let crafted = is_crafted(item, slot_key, &vals);
    let rarity_ko = if crafted {
        "크래프트"
    } else {
        match item.kind.as_str() {
            "rare" => "레어",
            "magic" => "매직",
            "charm" => "부적",
            "jewel" => "주얼",
            "base" => "재료",
            _ => "기타",
        }
    };
    let mut slot_label = if !slot_ko.is_empty() {
        format!("{rarity_ko} {slot_ko}")
    } else {
        format!("{rarity_ko} · {}", if !item.ko.is_empty() { &item.ko } else { &item.en })
    };
    let safeguards = special_safeguards(item, &vals, slot_key);
    let mut reasons: Vec<(String, String)> = Vec::new();
    let mut missing_req: Vec<(String, String, String, String)> = Vec::new();

    if item.kind != "base" {
        let (affix_badge, affix_text) = affix_capacity_summary(item, slot_key, &vals, crafted);
        if !affix_badge.is_empty() {
            slot_label = format!("{slot_label}  ·  {affix_badge}");
            reasons.push(("접사 수".to_string(), affix_text));
        }
    }

    let get = |k: &str| vals.get(k).copied().unwrap_or(0.0);

    if item.kind == "base" {
        let sock = item.sockets.max(get("sockets") as i32);
        if item.ethereal {
            reasons.push(("가산점".to_string(), "무형(에테리얼) 재료 — 용병용/파괴불가 룬워드 베이스 프리미엄".to_string()));
        }
        if item.superior {
            reasons.push(("가산점".to_string(), "고급(슈페리어) 베이스 — 15% 증뎀/방상 여부 확인".to_string()));
        }
        if sock > 0 {
            reasons.push(("정보".to_string(), format!("{sock}홈 보유 — 인기 룬워드 홈 수와 일치 시 거래 가치 상승")));
        }
        let mut code = if item.ethereal || item.superior || matches!(sock, 3 | 4 | 5) {
            "tradeable"
        } else {
            "check_needed"
        };
        let mut summary = format!("{slot_label} — 베이스/홈/무형/고급 조합에 따라 시세가 크게 달라집니다.");
        let mut short_warning = String::new();
        let is_claw = slot_key == "claw"
            || has_base_type(item, game, "h2h")
            || has_base_type(item, game, "h2h2");
        // Paladin shields roll an "all resistances" automod (up to +45): Spirit/Exile/Dream bases.
        if has_base_type(item, game, "ashd") {
            let res = get("@res");
            if res > 0.0 {
                reasons.push(("정보".to_string(), format!("성기사 방패 자동 옵션 모든 저항 +{} (최대 45)", fmt_g(res))));
            }
            if sock == 4 && res >= 40.0 {
                code = if item.ethereal || item.superior { "jackpot" } else { "tradeable" };
                reasons.push(("충족".to_string(), "4홈 + 모든 저항 40 이상 (스피릿·엑자일·드림 최상급 베이스)".to_string()));
                summary = format!("{slot_label} — 4홈 · 모든 저항 +{} 성기사 방패 베이스", fmt_g(res));
            } else if sock == 4 && res >= 30.0 {
                code = "tradeable";
                summary = format!("{slot_label} — 4홈 · 모든 저항 +{} 성기사 방패 베이스 (최상급은 40+)", fmt_g(res));
            } else if sock == 4 {
                reasons.push(("주의".to_string(), format!("모든 저항 +{} — 성기사 방패 베이스는 저항 수치에 따라 시세 차이가 큼", fmt_g(res))));
            }
        }
        // White class items can roll up to three +1~3 single-skill bonuses (staff mods).
        let singles = single_skills(item);
        if !singles.is_empty() {
            let n3 = singles.iter().filter(|(_, v)| *v >= 3.0).count();
            let list: Vec<String> = singles.iter().map(|(l, v)| format!("{l} +{}", fmt_g(*v))).collect();
            reasons.push(("가산점".to_string(), format!("직업 단일 기술: {} (각 최대 +3)", list.join(", "))));
            if !(is_claw && matches!(sock, 1 | 2)) && sock != 1 {
                // A +3 with a second skill is a socketing (Larzuk) or Mosaic-type base even at 0 sockets.
                if n3 >= 2 || (n3 >= 1 && (sock >= 2 || singles.len() >= 2)) {
                    if code != "jackpot" {
                        code = "tradeable";
                    }
                    summary = format!("{slot_label} — +3 단일 기술 {n3}줄{} (스킬 베이스 시세 확인)", if sock > 0 { format!(" · {sock}홈") } else { String::new() });
                } else if code == "check_needed" {
                    code = "self_use";
                    summary = format!("{slot_label} — 직업 단일 기술 보유 (내수용 · +3 2줄 또는 +3과 홈 조합부터 거래)");
                }
            }
        }
        // Already-socketed dead bases: Larzuk/Cube cannot add sockets to a socketed item.
        // Assassin claws need 3 sockets (Mosaic / Plague / Chaos), and 1-socket white bases
        // cannot hold any runeword at all.
        if is_claw && matches!(sock, 1 | 2) {
            code = "self_use";
            short_warning = format!("{sock}홈 클로 — 모자이크·역병·혼돈(3홈) 제작 불가 · 라주크 추가 홈 불가");
            reasons.push(("주의".to_string(), format!("{sock}홈 클로는 3홈 룬워드(모자이크·역병·혼돈) 제작 불가 · 이미 홈이 있어 라주크 추가 불가")));
            summary = format!("{slot_label} — {sock}홈 클로 (3홈 룬워드 제작 불가 · 내수용)");
        } else if sock == 1 {
            code = "self_use";
            short_warning = "1홈 재료 — 룬워드 제작 불가 · 라주크 추가 홈 불가".to_string();
            reasons.push(("주의".to_string(), "1홈 재료는 룬워드(최소 2홈) 제작 불가 · 이미 홈이 있어 라주크 추가 불가".to_string()));
            summary = format!("{slot_label} — 1홈 재료 (룬워드 제작 불가 · 내수용)");
        }
        let (lbl, fg, bg) = verdict_meta(code);
        let stats = build_slot_stats(slot_key, item, &vals, &units, crafted, &[]);
        return Appraisal {
            code: code.to_string(),
            label: lbl.to_string(),
            fg: fg.to_string(),
            bg: bg.to_string(),
            slot_label,
            summary,
            short_warning,
            reasons,
            safeguards,
            stats,
        };
    }

    let (_, sk) = max_class_skill(&vals);
    let sock = item.sockets.max(get("sockets") as i32);
    let fcr = get("fcr");
    let frw = get("frw");
    let ias = get("ias");
    let fhr = get("fhr");
    let all_res = get("@res");
    let min_4res = get("fire_res")
        .min(get("cold_res"))
        .min(get("light_res"))
        .min(get("poison_res"));
    // D2R splits "@res + single_res" (e.g. 20@ + 16 PR) into 4 individual resistance lines (20/20/20/36).
    let eff_all_res = all_res.max(min_4res);
    let tri_res = tri_res_sum(&vals);
    let max_single_res = get("fire_res")
        .max(get("cold_res"))
        .max(get("light_res"))
        .max(get("poison_res"));
    let life = get("life");
    let mana = get("mana");
    let str_v = get("str");
    let dex_v = get("dex");
    let ll = get("lifedrainmindam");
    let ml = get("manadrainmindam");
    let ed = get("ed");
    let mf = get("mf");
    let gf = get("gf");
    let ar = get("ar");
    let max_dmg = get("max_dmg");
    let cb = get("cb");

    let mut code: &str;
    let mut summary: String;
    let mut warn = String::new();

    match slot_key {
        "circlet" => {
            if sk >= 2.0 {
                reasons.push(("충족".to_string(), format!("스킬 컷라인 충족 (+{}스킬)", fmt_g(sk))));
            } else {
                reasons.push(("미달".to_string(), format!("스킬 컷라인 미달 (현재 +{} · 거래 기준 +2스킬)", fmt_g(sk))));
                missing_req.push((
                    "class_skills".to_string(),
                    "직업/트리 스킬".to_string(),
                    "레어 최대 +2 (매직 +3)".to_string(),
                    "써클릿 거래 필수 컷라인 (+2스킬)".to_string(),
                ));
            }
            if fcr >= 20.0 {
                reasons.push(("충족".to_string(), format!("캐스터 필수 컷라인 충족 (패캐 {}%)", fmt_g(fcr))));
            } else if frw >= 30.0 {
                reasons.push(("충족".to_string(), format!("물리/이동 핵심 컷라인 충족 (달려 {}%)", fmt_g(frw))));
            } else if item.kind == "magic" && sk >= 3.0 && life >= 75.0 {
                reasons.push(("충족".to_string(), format!("매직 3스킬 트리 + 고생명력 (+{}) 조합", fmt_g(life))));
            } else {
                reasons.push(("미달".to_string(), "속도 컷라인 미달 (20패캐 또는 30달려 없음 — 거래가 급락 요인)".to_string()));
                missing_req.push((
                    "fcr".to_string(),
                    "시전 속도(패캐)".to_string(),
                    "최대 20%".to_string(),
                    "캐스터 써클릿 필수 컷라인 (20패캐)".to_string(),
                ));
            }

            let mut bonus_n = 0.0;
            let is_td = is_tiara_diadem(item);
            let can_magic_3os = item.kind == "magic" && is_td && sk <= 0.0;
            let max_sock = if can_magic_3os { 3 } else { 2 };
            if sock >= 3 {
                bonus_n += 2.5;
                reasons.push(("가산점".to_string(), format!("{sock}홈 보유 (매직 티아라/다이어뎀 최상급 3홈 프리미엄)")));
            } else if sock == 2 {
                bonus_n += 2.0;
                if can_magic_3os {
                    reasons.push(("가산점".to_string(), "2홈 보유 (단, 매직 티아라/다이어뎀 무스킬 3홈 매물 대비 시세 차이 큼)".to_string()));
                } else if item.kind == "magic" && is_td {
                    reasons.push(("가산점".to_string(), "2홈 보유 (스킬 접두사 보유 매직 티아라/다이어뎀의 라주크 최대 2홈 으뜸)".to_string()));
                } else {
                    reasons.push(("가산점".to_string(), "2홈 보유 (써클릿 최상급 프리미엄 옵션)".to_string()));
                }
            } else {
                let sock_desc = if item.kind == "magic" {
                    if can_magic_3os {
                        if sock == 0 {
                            reasons.push(("소켓".to_string(), "0홈 (매직은 라주크 1~2홈 50% 확률 · 3홈은 접두사 전용 — 2~3홈 매물과 시세 차이 매우 큼)".to_string()));
                        } else {
                            reasons.push(("소켓".to_string(), "1홈 (2~3홈 미보유 — 2~3홈 매물 대비 시세 차이 매우 큼)".to_string()));
                        }
                        "매직 티아라/다이어뎀 최대 3홈 (라주크 최대 2홈 · 3홈은 접두사 전용)"
                    } else {
                        if sock == 0 {
                            reasons.push(("소켓".to_string(), "0홈 (매직은 라주크 1~2홈 50% 확률 — 2홈 여부에 따라 시세 차이 매우 큼)".to_string()));
                        } else {
                            reasons.push(("소켓".to_string(), "1홈 (2홈 미보유 — 2홈 매물 대비 시세 차이 매우 큼)".to_string()));
                        }
                        "매직 최대 2홈 (라주크 1~2홈 50% 확률)"
                    }
                } else {
                    if sock == 0 {
                        reasons.push(("소켓".to_string(), "0홈 (레어는 라주크로 최대 1홈만 가능 — 2홈 매물 대비 시세 차이 매우 큼)".to_string()));
                    } else {
                        reasons.push(("소켓".to_string(), "1홈 (2홈 미보유 — 2홈 매물 대비 시세 차이 매우 큼)".to_string()));
                    }
                    "레어 최대 2홈 (라주크 최대 1홈 — 2홈 유무에 따라 시세 차이 매우 큼)"
                };
                if sock == 0 {
                    missing_req.push((
                        "sockets".to_string(),
                        "홈(소켓)".to_string(),
                        format!("최대 {max_sock}홈"),
                        sock_desc.to_string(),
                    ));
                }
            }
            if frw >= 20.0 && fcr >= 20.0 {
                bonus_n += 1.5;
                reasons.push(("가산점".to_string(), format!("패캐 20% + 달려 {}% 동시 보유 (고급 조합)", fmt_g(frw))));
            }
            if all_res >= 12.0 {
                bonus_n += 1.0;
                reasons.push(("가산점".to_string(), format!("모든 저항 +{} (최대 20 중 {}%)", fmt_g(all_res), py_round_i64(all_res / 20.0 * 100.0))));
            }
            if str_v >= 15.0 || dex_v >= 15.0 {
                bonus_n += 1.0;
                reasons.push(("가산점".to_string(), format!("고스탯 보유 (힘 {} / 민첩 {})", fmt_g(str_v), fmt_g(dex_v))));
            }
            if life >= 30.0 || mana >= 50.0 {
                bonus_n += 0.8;
                reasons.push(("가산점".to_string(), format!("생명/마나 보강 (생명 {} / 마나 {})", fmt_g(life), fmt_g(mana))));
            }

            if (sk >= 2.0 && (fcr >= 20.0 || (frw >= 30.0 && (sock >= 2 || bonus_n >= 2.0))))
                || (item.kind == "magic"
                    && ((sk >= 3.0 && (fcr >= 20.0 || life >= 80.0))
                        || (is_td && sock >= 3 && (frw >= 30.0 || fcr >= 20.0))))
            {
                if bonus_n >= 2.0 || sock >= 2 || sk >= 3.0 {
                    code = "jackpot";
                    summary = format!("{slot_label} — 핵심 컷라인 충족 + 고가 유효옵 조합 (거래 가치 높음)");
                } else {
                    code = "tradeable";
                    summary = format!("{slot_label} — 2스킬 + 핵심 속도 컷라인 충족 (실거래 가능 구간)");
                }
                if sock < 2 {
                    if item.kind == "magic" {
                        warn = if can_magic_3os {
                            format!("{sock}홈 (매직 2~3홈 미보유) — 2~3홈 매물과 실거래가 차이 매우 큼")
                        } else {
                            format!("{sock}홈 (2홈 미보유) — 2홈 매물과 실거래가 차이 매우 큼")
                        };
                    } else {
                        warn = if sock == 0 {
                            "0홈 (라주크 최대 1홈) — 2홈 매물과 실거래가 차이 매우 큼".to_string()
                        } else {
                            "1홈 (2홈 미보유) — 2홈 매물과 실거래가 차이 매우 큼".to_string()
                        };
                    }
                } else if can_magic_3os && sock == 2 {
                    warn = "2홈 (티아라/다이어뎀 최대 3홈) — 3홈 매물과 시세 차이 있음".to_string();
                }
            } else if sk >= 2.0 && (frw >= 20.0 || all_res >= 15.0 || sock >= 2) {
                code = "self_use";
                summary = format!("{slot_label} — 2스킬이지만 20패캐/30달려 미달 (내수용 또는 저가 거래)");
                warn = "필수 컷라인 미달(20패캐 없음) — 2/20 매물 시세와 큰 차이 가능".to_string();
            } else {
                code = "charsi_hint";
                summary = format!("{slot_label} — 2스킬 및 20패캐/30달려 필수 컷라인 미달 (내수/환 참고)");
                warn = "필수 컷라인 미달(2스킬·20패캐 부족) — 내수용/시세 낮음 가능".to_string();
            }
        }
        "amulet" => {
            if sk >= 2.0 {
                reasons.push(("충족".to_string(), format!("스킬 컷라인 충족 (+{}스킬)", fmt_g(sk))));
            } else {
                reasons.push(("미달".to_string(), format!("스킬 컷라인 미달 (현재 +{} · 거래 기준 +2스킬)", fmt_g(sk))));
                missing_req.push((
                    "class_skills".to_string(),
                    "직업/트리 스킬".to_string(),
                    "레어/크래프트 +2 (매직 +3)".to_string(),
                    "목걸이 거래 필수 컷라인 (+2스킬)".to_string(),
                ));
            }
            if fcr >= 17.0 {
                reasons.push(("충족".to_string(), format!("크래프트 고패캐 {}% (최상급 브레이크포인트)", fmt_g(fcr))));
            } else if fcr >= 10.0 {
                reasons.push(("충족".to_string(), format!("패캐 {}% 충족", fmt_g(fcr))));
            } else if item.kind == "magic" && sk >= 3.0 && (life >= 80.0 || mf >= 25.0 || gf >= 60.0) {
                reasons.push(("충족".to_string(), "매직 3스킬 + 고생명/매찬/골찬 조합".to_string()));
            } else {
                reasons.push(("주의".to_string(), "패캐 없음 (마라의 만화경 대비 스탯·레지·쌍흡이 크게 우월해야 거래 가능)".to_string()));
                missing_req.push((
                    "fcr".to_string(),
                    "시전 속도(패캐)".to_string(),
                    "레어 10% / 크래프트 20%".to_string(),
                    "캐스터 목걸이 핵심 옵션".to_string(),
                ));
            }
            let bonus_n = (eff_all_res >= 14.0) as i32
                + (str_v >= 18.0 || dex_v >= 15.0) as i32
                + (life >= 35.0) as i32
                + (mana >= 50.0) as i32
                + (ll >= 4.0 && ml >= 4.0) as i32
                + ((ll >= 5.0 || ml >= 5.0) && !(ll >= 4.0 && ml >= 4.0)) as i32
                + (gf >= 30.0 || mf >= 15.0) as i32;
            if eff_all_res >= 14.0 && all_res < 14.0 {
                reasons.push(("가산점".to_string(), format!("실효 모든 저항 +{} (4저항 공통)", fmt_g(eff_all_res))));
            }
            if str_v >= 18.0 || dex_v >= 15.0 {
                reasons.push(("가산점".to_string(), format!("고스탯 (힘 +{} / 민첩 +{})", fmt_g(str_v), fmt_g(dex_v))));
            }
            if ll >= 5.0 || ml >= 5.0 {
                reasons.push(("가산점".to_string(), format!("흡수 (라흡 {}% / 마흡 {}%)", fmt_g(ll), fmt_g(ml))));
            }
            if (sk >= 2.0 && (fcr >= 17.0 || (fcr >= 10.0 && bonus_n >= 2)))
                || (item.kind == "magic" && sk >= 3.0 && (fcr >= 10.0 || life >= 85.0))
            {
                code = "jackpot";
                summary = format!("{slot_label} — 2~3스킬 + 고패캐/고생명/유효옵 충족 (거래 가치 높음)");
            } else if (sk >= 2.0 && (fcr >= 10.0 || bonus_n >= 2))
                || (item.kind == "magic" && sk >= 3.0 && (mf >= 25.0 || gf >= 60.0))
            {
                code = "tradeable";
                summary = format!("{slot_label} — 스킬 기반 실사용/거래 가능 구간");
            } else if sk >= 2.0 {
                code = "self_use";
                summary = format!("{slot_label} — 2스킬이지만 패캐·유효옵 부족 (마라 대비 내수용)");
                warn = "2스킬 외 패캐/스탯 부족 — 내수용 가능".to_string();
            } else {
                code = "charsi_hint";
                summary = format!("{slot_label} — 2스킬 미달 (특수 저렙듀얼/극옵 아니면 내수/환 참고)");
                warn = "2스킬 컷라인 미달 — 시세 낮음 가능".to_string();
            }
        }
        "ring" => {
            let mut pts = 0.0;
            if fcr >= 10.0 {
                pts += 1.0;
                reasons.push(("충족".to_string(), "10패캐 (1포인트 · 캐스터링 핵심)".to_string()));
            }
            if str_v >= 10.0 {
                pts += if str_v >= 16.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("힘 +{} (최대 20)", fmt_g(str_v))));
            }
            if dex_v >= 8.0 {
                pts += if dex_v >= 12.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("민첩 +{} (최대 15)", fmt_g(dex_v))));
            }
            if life >= 20.0 {
                pts += if life >= 30.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("생명력 +{} (최대 40)", fmt_g(life))));
            }
            if mana >= 40.0 {
                pts += if mana >= 65.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("마나 +{} (최대 90)", fmt_g(mana))));
            }
            let split_all_res = all_res < 6.0 && min_4res >= 6.0;
            if eff_all_res >= 6.0 {
                pts += if eff_all_res >= 9.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("모든 저항 +{} (최대 11)", fmt_g(eff_all_res))));
            }
            let base_res_deduct = if split_all_res { min_4res } else { 0.0 };
            for (rk, rlbl) in [("fire_res", "화저"), ("cold_res", "냉저"), ("light_res", "번저")] {
                let rv = (get(rk) - base_res_deduct).max(0.0);
                if rv >= 15.0 {
                    pts += if rv >= 24.0 { 1.0 } else { 0.5 };
                    reasons.push(("가산점".to_string(), format!("{rlbl} +{}% (최대 30%)", fmt_g(get(rk)))));
                }
            }
            let pr_eff = (get("poison_res") - base_res_deduct).max(0.0);
            if pr_eff >= 25.0 {
                pts += 0.5;
                reasons.push(("가산점".to_string(), format!("독저 +{}% (최대 30%)", fmt_g(get("poison_res")))));
            }
            if ar >= 60.0 {
                pts += if ar >= 95.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("명중률 +{} (최대 120)", fmt_g(ar))));
            }
            if ll >= 4.0 && ml >= 3.0 {
                pts += if ll >= 6.0 && ml >= 5.0 { 2.0 } else { 1.5 };
                reasons.push(("충족".to_string(), format!("쌍흡(라흡 {}% + 마흡 {}%) 충족", fmt_g(ll), fmt_g(ml))));
            } else if ll >= 6.0 || ml >= 4.0 {
                pts += if ll >= 8.0 || ml >= 6.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("단일 흡수 (라흡 {}% / 마흡 {}%)", fmt_g(ll), fmt_g(ml))));
            }
            if mf >= 15.0 {
                pts += if mf >= 20.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("매찬 +{}%", fmt_g(mf))));
            }
            if gf >= 30.0 {
                pts += 0.5;
                reasons.push(("가산점".to_string(), format!("골찬 +{}% (삥밥용)", fmt_g(gf))));
            }
            let hpr = get("hpregen");
            if hpr >= 7.0 {
                pts += if hpr >= 9.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("생명력 회복 +{}", fmt_g(hpr))));
            }
            reasons.insert(0, ("포인트".to_string(), format!("유효옵 환산 약 {}포인트 (3.5pt+ 거래 / 4.5pt+ 최상급)", fmt_g(pts))));
            if pts >= 4.5 {
                code = "jackpot";
                summary = format!("{slot_label} — 약 {}포인트 고효율 반지 (거래 가치 높음)", fmt_g(pts));
            } else if pts >= 3.5 {
                code = "tradeable";
                summary = format!("{slot_label} — 약 {}포인트 중상급 반지 (거래 가능)", fmt_g(pts));
            } else if pts >= 2.0 {
                code = "self_use";
                summary = format!("{slot_label} — 약 {}포인트 (내수용 추천 · 3.5포인트 이상부터 거래 형성)", fmt_g(pts));
                warn = format!("유효옵 약 {}포인트 — 4~5포인트 상급 반지와 시세 차이 큼", fmt_g(pts));
            } else {
                code = "charsi_hint";
                summary = format!("{slot_label} — 유효옵 부족 (약 {}포인트 · 내수/환 참고)", fmt_g(pts));
                warn = "유효옵 부족 — 시세 형성 어려움".to_string();
            }
        }
        "gloves" => {
            if ias >= 20.0 {
                reasons.push(("충족".to_string(), "공속 20% 필수 컷라인 충족".to_string()));
            } else {
                reasons.push(("미달".to_string(), format!("공속 20% 미달 (현재 {}% — 20공속 없으면 거래가 급락)", fmt_g(ias))));
                missing_req.push((
                    "ias".to_string(),
                    "공격 속도(공속)".to_string(),
                    "최대 20%".to_string(),
                    "레어/매직/크래프트 장갑 거래 필수 컷라인".to_string(),
                ));
            }
            if cb >= 7.0 {
                reasons.push(("충족".to_string(), format!("크래프트 강타 확률 +{}% (최대 10% · 밀리 강타장갑 핵심)", fmt_g(cb))));
                let melee_bonus = (str_v >= 10.0) as i32
                    + (dex_v >= 10.0) as i32
                    + (life >= 15.0) as i32
                    + (ll >= 3.0) as i32
                    + (tri_res >= 25.0) as i32
                    + (sk >= 2.0) as i32;
                if ias >= 20.0 && cb >= 9.0 && melee_bonus >= 2 {
                    code = "jackpot";
                    summary = format!("{slot_label} — 20공속 + 강타 {}% + 고스탯/생명력 (밀리 최상급 강타장갑)", fmt_g(cb));
                } else if ias >= 20.0 && (cb >= 8.0 || melee_bonus >= 1) {
                    code = "tradeable";
                    summary = format!("{slot_label} — 20공속 + 강타 {}% 크래프트 강타장갑 (거래 가능)", fmt_g(cb));
                } else {
                    code = "self_use";
                    summary = format!("{slot_label} — 강타 {}% 보유이나 20공속 미달 (내수용)", fmt_g(cb));
                    warn = "강타 장갑 20공속 미달".to_string();
                }
            } else {
                if sk >= 2.0 {
                    reasons.push(("충족".to_string(), format!("스킬 +{} 충족", fmt_g(sk))));
                } else {
                    reasons.push(("미달".to_string(), format!("2스킬 미달 (현재 +{} · 투창/활/무술 2스킬 기준)", fmt_g(sk))));
                    missing_req.push((
                        "class_skills".to_string(),
                        "장갑 스킬(투창/활/무술)".to_string(),
                        "레어 +2 (매직 +3)".to_string(),
                        "스킬 장갑 필수 컷라인".to_string(),
                    ));
                }
                let bonus_n = (str_v >= 10.0) as i32
                    + (dex_v >= 10.0) as i32
                    + (ll >= 3.0 || ml >= 3.0) as i32
                    + (tri_res >= 25.0) as i32
                    + (mf >= 18.0) as i32;
                if sk >= 2.0 && ias >= 20.0 {
                    if sk >= 3.0 || bonus_n >= 2 {
                        code = "jackpot";
                        summary = format!("{slot_label} — {}스킬 + 20공속 + 유효 스탯/저항 (거래 가치 높음)", fmt_g(sk));
                    } else {
                        code = "tradeable";
                        summary = format!("{slot_label} — 2스킬 + 20공속 필수 컷라인 충족 (거래 가능)");
                    }
                } else if ias >= 20.0 && bonus_n >= 2 {
                    code = "self_use";
                    summary = format!("{slot_label} — 20공속은 있으나 2스킬/강타 미달 (내수용/안수 대용)");
                    warn = "2스킬·강타 미달 — 2/20 장갑 시세와 차이 큼".to_string();
                } else {
                    code = "charsi_hint";
                    summary = format!("{slot_label} — 2스킬·20공속 컷라인 미달 (내수/환 참고)");
                    warn = "2스킬·20공속 필수 컷라인 미달".to_string();
                }
            }
        }
        "boots" => {
            if frw >= 30.0 {
                reasons.push(("충족".to_string(), "달려 30% 핵심 컷라인 충족".to_string()));
            } else {
                reasons.push(("미달".to_string(), format!("달려 30% 미달 (현재 {}%)", fmt_g(frw))));
                missing_req.push((
                    "frw".to_string(),
                    "달리기/걷기 속도".to_string(),
                    "최대 30%".to_string(),
                    "레어 부츠 핵심 컷라인 (30달려)".to_string(),
                ));
            }
            let res_cnt = ["fire_res", "cold_res", "light_res"]
                .iter()
                .filter(|k| get(k) >= 20.0)
                .count();
            if tri_res >= 90.0 && res_cnt >= 3 {
                reasons.push(("충족".to_string(), format!("삼중 저항 합계 {}% (3줄 모두 20%+ · 최상급)", fmt_g(tri_res))));
            } else if tri_res >= 70.0 && res_cnt >= 2 {
                reasons.push(("충족".to_string(), format!("이중/삼중 저항 합계 {}% ({res_cnt}줄)", fmt_g(tri_res))));
            } else {
                reasons.push(("미달".to_string(), format!("화/냉/번 저항 합계 {}% (거래 기준 보통 80~100%+ 삼중 저항)", fmt_g(tri_res))));
            }
            if fhr >= 10.0 {
                reasons.push(("가산점".to_string(), "패힛 10% 보유 (부츠 최상급 보조옵)".to_string()));
            }
            if mf >= 20.0 || gf >= 60.0 {
                reasons.push(("가산점".to_string(), format!("매찬/골찬 보강 (매찬 {}% / 골찬 {}%)", fmt_g(mf), fmt_g(gf))));
            }
            if dex_v >= 7.0 {
                reasons.push(("가산점".to_string(), format!("민첩 +{} (부츠 최대 9)", fmt_g(dex_v))));
            }
            let extra_good = (fhr >= 10.0) as i32 + (mf >= 20.0 || gf >= 60.0) as i32 + (dex_v >= 7.0) as i32;
            if frw >= 30.0 && res_cnt >= 3 && tri_res >= 90.0 {
                code = "jackpot";
                summary = format!("{slot_label} — 30달려 + 삼중 저항 합 {}% (거래 가치 높음)", fmt_g(tri_res));
            } else if (frw >= 30.0 && tri_res >= 70.0)
                || (res_cnt >= 3 && tri_res >= 95.0 && (frw >= 20.0 || extra_good >= 2))
            {
                code = "tradeable";
                summary = format!("{slot_label} — 초고 삼중 저항({}%) + 유효옵 조합 (거래 가능 · 달려 유무 시세 확인)", fmt_g(tri_res));
                if frw < 30.0 {
                    warn = format!("30달려 미달(현재 {}%) — 30달려 삼중저항 부츠 대비 시세 차이 있음", fmt_g(frw));
                }
            } else if res_cnt >= 3 && tri_res >= 80.0 {
                code = "self_use";
                summary = format!("{slot_label} — 삼중 저항({}%) 우수하나 달려 미달 (내수용/저가 거래)", fmt_g(tri_res));
                warn = "30달려 미달 — 30달려 삼중저항 부츠와 시세 차이 큼".to_string();
            } else if frw >= 20.0 && tri_res >= 45.0 {
                code = "self_use";
                summary = format!("{slot_label} — 저항 합계/달려 컷라인 다소 부족 (내수용 추천)");
                warn = "30달려·삼중저항 컷라인 미달 — 상급 부츠와 시세 차이 큼".to_string();
            } else {
                code = "charsi_hint";
                summary = format!("{slot_label} — 30달려 및 다중 저항 미달 (내수/환 참고)");
                warn = "30달려·삼중저항 미달".to_string();
            }
        }
        "grand_charm" => {
            if sk >= 1.0 {
                reasons.push(("충족".to_string(), "직업/트리 스킬 +1 (스킬참)".to_string()));
                if life >= 35.0 {
                    code = "jackpot";
                    reasons.push(("가산점".to_string(), format!("고급 피참 생명력 +{} (최대 45 중 {}%)", fmt_g(life), py_round_i64(life / 45.0 * 100.0))));
                    summary = format!("{slot_label} — 스킬 +1 / 생명력 +{} 고급 피참 (거래 가치 높음)", fmt_g(life));
                } else if life >= 20.0 || fhr >= 12.0 || frw >= 7.0 {
                    code = "tradeable";
                    reasons.push(("가산점".to_string(), format!("유효 접미사 보유 (생명 {} / 패힛 {}% / 달려 {}%)", fmt_g(life), fmt_g(fhr), fmt_g(frw))));
                    summary = format!("{slot_label} — 스킬 +1 + 유효 접미사 (거래 가능)");
                } else {
                    code = "tradeable";
                    summary = format!("{slot_label} — 무옵/저옵 스킬참 (기본 스킬참 시세 · 피참 대비 저가)");
                    warn = "무옵/저피 스킬참 — 35+ 피참 시세와 차이 큼".to_string();
                }
            } else if max_dmg >= 9.0
                && ar >= 45.0
                && (life >= 25.0 || frw >= 7.0 || fhr >= 12.0 || gf >= 30.0)
            {
                code = if max_dmg >= 10.0 && (life >= 35.0 || frw >= 7.0 || fhr >= 12.0) {
                    "jackpot"
                } else {
                    "tradeable"
                };
                reasons.push(("충족".to_string(), format!(
                    "맥어레 복합 그랜드참 (최대 피해 {} / 명중 {} / 생명 {} · 달려 {}% · 패힛 {}%)",
                    fmt_g(max_dmg), fmt_g(ar), fmt_g(life), fmt_g(frw), fmt_g(fhr)
                )));
                summary = format!("{slot_label} — {}맥/{}어레 핵심 전투 그랜드참 (거래 가치 높음)", fmt_g(max_dmg), fmt_g(ar));
            } else if all_res >= 13.0
                || (max_dmg >= 10.0 && ar >= 50.0)
                || (ar >= 50.0 && life >= 30.0)
                || gf >= 35.0
            {
                code = "tradeable";
                reasons.push(("충족".to_string(), "비-스킬참 고옵션 (올레/맥어레/골찬)".to_string()));
                summary = format!("{slot_label} — 유효 고옵션 거대 부적 (거래소 시세 확인)");
            } else {
                code = "self_use";
                reasons.push(("주의".to_string(), "스킬 +1 또는 핵심 맥어레/올레/골찬 옵션 미확인".to_string()));
                summary = format!("{slot_label} — 핵심 접사 부족 (내수용/시세 확인 필요)");
            }
        }
        "small_charm" => {
            let max_ar_top = max_dmg >= 3.0
                && ar >= 12.0
                && (life >= 14.0
                    || frw >= 3.0
                    || fhr >= 5.0
                    || mf >= 5.0
                    || gf >= 8.0
                    || str_v >= 2.0
                    || dex_v >= 2.0);
            let max_ar_mid = max_dmg >= 3.0 && ar >= 10.0;
            let hit_top = max_ar_top
                || (life >= 18.0 && (mana >= 14.0 || all_res >= 4.0 || max_single_res >= 10.0))
                || (all_res >= 5.0
                    && (mf >= 5.0 || frw >= 3.0 || fhr >= 5.0 || life >= 15.0 || gf >= 8.0))
                || (mf >= 7.0 && (all_res >= 4.0 || mana >= 12.0 || max_single_res >= 10.0))
                || ((frw >= 3.0 || fhr >= 5.0)
                    && (all_res >= 4.0 || max_single_res >= 10.0 || mana >= 15.0));
            let hit_mid = max_ar_mid
                || life >= 18.0
                || all_res >= 4.0
                || mf >= 7.0
                || max_single_res >= 10.0
                || (gf >= 10.0 && (all_res >= 3.0 || max_single_res >= 8.0 || ar >= 20.0));
            if hit_top {
                code = "jackpot";
                reasons.push(("충족".to_string(), "스몰참 최상급 복합 유효옵 조합 (맥어레+속도/피 · 피마나 · 올레복합 · 달려/패힛레지)".to_string()));
                summary = format!("{slot_label} — 최상급 복합 옵션 스몰참 (거래 가치 높음)");
            } else if hit_mid {
                code = "tradeable";
                reasons.push(("충족".to_string(), "거래 가능 스몰참 기준 충족 (3맥어레/20피/5올레/7매찬/11단일레지)".to_string()));
                summary = format!("{slot_label} — 기본 거래 가능 스몰참");
            } else {
                code = "self_use";
                reasons.push(("미달".to_string(), "스몰참 주요 기준(3맥어레/20피/5올레/7매찬/11단일레지) 미달".to_string()));
                summary = format!("{slot_label} — 주요 최대치 미달 (내수용 참고)");
                warn = "스몰참 상급 기준 미달".to_string();
            }
        }
        "jewel" => {
            if ias >= 15.0
                && (ed >= 30.0 || max_dmg >= 12.0 || all_res >= 12.0 || max_single_res >= 25.0)
            {
                code = "jackpot";
                reasons.push(("충족".to_string(), format!(
                    "15공속 + 핵심 접두사 (증뎀 {}% / 맥뎀 {} / 올레 {} / 단일레지 {}%)",
                    fmt_g(ed), fmt_g(max_dmg), fmt_g(all_res), fmt_g(max_single_res)
                )));
                summary = format!("{slot_label} — 15공속 복합 최상급 주얼 (거래 가치 높음)");
            } else if ed >= 35.0
                || all_res >= 14.0
                || max_dmg >= 20.0
                || (ias >= 15.0
                    && (ed >= 15.0 || max_dmg >= 8.0 || all_res >= 8.0 || max_single_res >= 15.0))
                || (fhr >= 7.0
                    && (str_v >= 7.0
                        || dex_v >= 7.0
                        || all_res >= 8.0
                        || max_single_res >= 24.0
                        || ed >= 25.0))
                || (ed >= 25.0
                    && (str_v >= 7.0 || dex_v >= 7.0 || max_dmg >= 10.0 || get("min_dmg") >= 8.0))
            {
                code = "tradeable";
                reasons.push(("충족".to_string(), "주얼 주요 유효 옵션 충족 (15공속·고증뎀·고맥뎀·올레·7패힛 PVP)".to_string()));
                summary = format!("{slot_label} — 거래 가능 주얼 구간");
            } else {
                code = "self_use";
                reasons.push(("미달".to_string(), "15공속 복합 / 35+증뎀 / 14+올레 / 7패힛 복합 기준 미달".to_string()));
                summary = format!("{slot_label} — 핵심 주얼 컷라인 미달 (크래프트 재료/내수용)");
                warn = "주얼 핵심 컷라인 미달".to_string();
            }
        }
        "claw" | "orb" | "pelt" | "barb_helm" | "necro_head" => {
            // Class items: skill tree (+1~3) + up to three single skills (+1~3) + the slot's
            // key suffix (claw IAS, orb FCR) + sockets.
            let mut pts = 0.0;
            if sk >= 3.0 {
                pts += 2.0;
                reasons.push(("충족".to_string(), format!("직업 기술 트리 +{} (최대 +3)", fmt_g(sk))));
            } else if sk >= 1.0 {
                pts += if sk >= 2.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("직업 기술 트리 +{} (최대 +3)", fmt_g(sk))));
            }
            let singles = single_skills(item);
            if !singles.is_empty() {
                for (_, v) in &singles {
                    pts += if *v >= 3.0 { 1.0 } else if *v >= 2.0 { 0.5 } else { 0.0 };
                }
                let list: Vec<String> = singles.iter().map(|(l, v)| format!("{l} +{}", fmt_g(*v))).collect();
                reasons.push(("가산점".to_string(), format!("직업 단일 기술: {} (각 최대 +3)", list.join(", "))));
            }
            match slot_key {
                "claw" if ias >= 20.0 => {
                    pts += if ias >= 40.0 { 1.5 } else { 1.0 };
                    reasons.push(("가산점".to_string(), format!("공격 속도 +{}%", fmt_g(ias))));
                }
                "orb" if fcr >= 10.0 => {
                    pts += if fcr >= 20.0 { 1.5 } else { 0.5 };
                    reasons.push(("가산점".to_string(), format!("시전 속도 +{}%", fmt_g(fcr))));
                }
                _ => {}
            }
            if slot_key != "orb" && sock >= 2 {
                pts += if sock >= 3 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("{sock}홈")));
            }
            if life >= 60.0 {
                pts += 0.5;
                reasons.push(("가산점".to_string(), format!("생명력 +{}", fmt_g(life))));
            }
            reasons.insert(0, ("포인트".to_string(), format!("유효옵 환산 약 {}포인트 (3pt+ 거래 / 4.5pt+ 최상급)", fmt_g(pts))));
            if pts >= 4.5 {
                code = "jackpot";
                summary = format!("{slot_label} — 약 {}포인트 고스킬 직업 아이템 (거래 가치 높음)", fmt_g(pts));
            } else if pts >= 3.0 {
                code = "tradeable";
                summary = format!("{slot_label} — 약 {}포인트 (거래 가능 · 시세 확인)", fmt_g(pts));
            } else if pts >= 1.5 {
                code = "self_use";
                summary = format!("{slot_label} — 약 {}포인트 (내수용 · +3 트리와 핵심 옵션 조합부터 거래 형성)", fmt_g(pts));
            } else {
                code = "charsi_hint";
                summary = format!("{slot_label} — 핵심 스킬 옵션 부족 (약 {}포인트)", fmt_g(pts));
                warn = "직업 아이템 핵심 스킬 부족".to_string();
            }
        }
        "shield" | "body_armor" => {
            let pala = slot_key == "shield" && has_base_type(item, game, "ashd");
            let mut pts = 0.0;
            if pala && sk >= 1.0 {
                pts += if sk >= 3.0 { 2.0 } else if sk >= 2.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("성기사 기술 트리 +{} (최대 +3)", fmt_g(sk))));
            }
            if eff_all_res >= 15.0 {
                pts += if eff_all_res >= 40.0 { 1.5 } else if eff_all_res >= 25.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("모든 저항 +{}", fmt_g(eff_all_res))));
            }
            if sock >= 3 {
                pts += if sock >= 4 { 1.5 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("{sock}홈")));
            }
            if life >= 61.0 {
                pts += if life >= 81.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("생명력 +{}", fmt_g(life))));
            }
            if fhr >= 17.0 {
                pts += if fhr >= 24.0 { 1.0 } else { 0.5 };
                reasons.push(("가산점".to_string(), format!("타격 회복 속도 +{}%", fmt_g(fhr))));
            }
            let fbr = get("item_fasterblockrate");
            if slot_key == "shield" && fbr >= 30.0 {
                pts += 0.5;
                reasons.push(("가산점".to_string(), format!("막기 속도 +{}%", fmt_g(fbr))));
            }
            if str_v >= 10.0 || dex_v >= 10.0 {
                pts += 0.5;
                reasons.push(("가산점".to_string(), format!("힘 +{} / 민첩 +{}", fmt_g(str_v), fmt_g(dex_v))));
            }
            reasons.insert(0, ("포인트".to_string(), format!("유효옵 환산 약 {}포인트 (2.5pt+ 거래 / 4pt+ 최상급)", fmt_g(pts))));
            let what = if pala { "성기사 방패" } else if slot_key == "shield" { "방패" } else { "갑옷" };
            if pts >= 4.0 {
                code = "jackpot";
                summary = format!("{slot_label} — 약 {}포인트 고옵션 {what} (거래 가치 높음)", fmt_g(pts));
            } else if pts >= 2.5 {
                code = "tradeable";
                summary = format!("{slot_label} — 약 {}포인트 {what} (거래 가능 · 시세 확인)", fmt_g(pts));
            } else if pts >= 1.0 {
                code = "self_use";
                summary = format!("{slot_label} — 약 {}포인트 (내수용 참고)", fmt_g(pts));
            } else {
                code = "charsi_hint";
                summary = format!("{slot_label} — 유효옵 부족 (약 {}포인트 · 상점 참고)", fmt_g(pts));
                warn = format!("{what} 유효옵 부족");
            }
        }
        _ => {
            code = "check_needed";
            reasons.push(("정보".to_string(), "전용 컷라인 규칙이 없는 부위/종류입니다. 옵션별 수치와 거래소 매물을 직접 비교해 주세요.".to_string()));
            summary = format!("{slot_label} — 세부 기준 미등록 부위 (판별 보류 · 거래소 직접 확인)");
        }
    }

    if !safeguards.is_empty() && matches!(code, "charsi_hint" | "self_use") {
        code = "check_needed";
        reasons.push(("고가 보호".to_string(), "특수 고가 조건이 감지되어 저가/환 판정을 보류했습니다. 반드시 시세를 확인하세요!".to_string()));
        summary = format!("{slot_label} — 특수 고가 옵션 감지 (직접 시세 확인 필수)");
        warn = "특수 고가 옵션 감지 — 직접 시세 확인 필요".to_string();
    }

    let stats = build_slot_stats(slot_key, item, &vals, &units, crafted, &missing_req);
    let (lbl, fg, bg) = verdict_meta(code);
    Appraisal {
        code: code.to_string(),
        label: lbl.to_string(),
        fg: fg.to_string(),
        bg: bg.to_string(),
        slot_label,
        summary,
        short_warning: warn,
        reasons,
        safeguards,
        stats,
    }
}
