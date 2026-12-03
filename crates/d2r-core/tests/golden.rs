//! 100% Parity test suite comparing Rust `d2r-core` against frozen Python V15 golden fixtures.

use d2r_core::appraisal::{Appraisal, TierGap, appraise_item, detect_slot, listing_tier_gap};
use d2r_core::model::{Dictionary, Item, Listing};
use d2r_core::pricing::{
    KeyRoll, MatchScore, class_skill_key, item_key_rolls, item_option_map, roll_grade,
    score_listing,
};
use d2r_core::text::{compact, normalize_d2r_stat, normalized, number_str, option_key};
use d2r_data::DataBundle;
use indexmap::IndexMap;
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn load_jsonl<T: for<'de> Deserialize<'de>>(name: &str) -> Vec<T> {
    let p = workspace_root().join("golden").join(name);
    let txt = fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
    txt.lines()
        .filter(|l| !l.trim().is_empty())
        .enumerate()
        .map(|(i, line)| {
            serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("{name} line {}: {e}", i + 1))
        })
        .collect()
}

fn load_dict() -> Dictionary {
    let bundle = DataBundle::load_from_dir(workspace_root().join("data")).expect("load bundle");
    Dictionary::from_bundle(&bundle)
}

#[derive(Deserialize)]
struct TextHelperCase {
    input: String,
    normalize_d2r_stat: String,
    normalized: String,
    compact: String,
    number: Option<f64>,
    option_key: String,
    class_skill_key: String,
}

#[test]
fn parity_text_helpers() {
    let cases: Vec<TextHelperCase> = load_jsonl("text_helpers.jsonl");
    assert!(!cases.is_empty());
    for c in cases {
        assert_eq!(normalize_d2r_stat(&c.input), c.normalize_d2r_stat, "normalize_d2r_stat: {}", c.input);
        assert_eq!(normalized(&c.input), c.normalized, "normalized: {}", c.input);
        assert_eq!(compact(&c.input), c.compact, "compact: {}", c.input);
        assert_eq!(number_str(&c.input), c.number, "number: {}", c.input);
        assert_eq!(option_key(&c.input), c.option_key, "option_key: {}", c.input);
        assert_eq!(class_skill_key(&c.input, ""), c.class_skill_key, "class_skill_key: {}", c.input);
    }
}

#[derive(Deserialize)]
struct DictFindCase {
    query: String,
    hits: Vec<Vec<serde_json::Value>>,
    exact: String,
}

#[test]
fn parity_dictionary_find() {
    let d = load_dict();
    let cases: Vec<DictFindCase> = load_jsonl("dictionary_find.jsonl");
    assert_eq!(cases.len(), 47);
    for c in cases {
        let (rows, quality) = d.find(&c.query, false, None, true);
        assert_eq!(quality, c.exact, "quality mismatch for query={}", c.query);
        let got: Vec<(String, String, String)> = rows
            .iter()
            .map(|r| (r.kind.clone(), r.ko.clone(), r.en.clone()))
            .collect();
        let exp: Vec<(String, String, String)> = c
            .hits
            .iter()
            .map(|h| {
                (
                    h[0].as_str().unwrap().to_string(),
                    h[1].as_str().unwrap().to_string(),
                    h[2].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(got, exp, "hits mismatch for query={}", c.query);
    }
}

#[derive(Deserialize)]
struct ParseItemCase {
    raw: String,
    item: Item,
}

#[test]
fn parity_parse_item() {
    let d = load_dict();
    let cases: Vec<ParseItemCase> = load_jsonl("parse_item.jsonl");
    assert_eq!(cases.len(), 10);
    for c in cases {
        let got = d.parse(&c.raw, None, None);
        assert_eq!(got.kind, c.item.kind, "kind mismatch for raw={}", c.raw);
        assert_eq!(got.ko, c.item.ko, "ko mismatch for raw={}", c.raw);
        assert_eq!(got.en, c.item.en, "en mismatch for raw={}", c.raw);
        assert_eq!(got.base, c.item.base, "base mismatch for raw={}", c.raw);
        assert_eq!(got.sockets, c.item.sockets, "sockets mismatch for raw={}", c.raw);
        assert_eq!(got.ethereal, c.item.ethereal, "ethereal mismatch for raw={}", c.raw);
        assert_eq!(got.superior, c.item.superior, "superior mismatch for raw={}", c.raw);
        assert_eq!(got.level, c.item.level, "level mismatch for raw={}", c.raw);
        assert_eq!(got.options, c.item.options, "options mismatch for raw={}", c.raw);
        assert_eq!(got.confidence, c.item.confidence, "confidence mismatch for raw={}", c.raw);
    }
}

#[derive(Deserialize)]
struct GameBaseCase {
    line: String,
    fuzzy: bool,
    code: Option<String>,
}

#[test]
fn parity_game_data_base_code() {
    let d = load_dict();
    let cases: Vec<GameBaseCase> = load_jsonl("game_data_base.jsonl");
    assert_eq!(cases.len(), 13);
    for c in cases {
        let got = d.game.base_code(&c.line, c.fuzzy);
        assert_eq!(got, c.code, "base_code mismatch for line={} fuzzy={}", c.line, c.fuzzy);
    }
}

#[derive(Deserialize)]
struct AppraisalCase {
    item: Item,
    slot: [String; 2],
    option_map: IndexMap<String, f64>,
    key_rolls: Vec<KeyRoll>,
    roll_grade: (Option<i64>, String),
    appraisal: Appraisal,
}

#[test]
fn parity_appraisal_and_pricing() {
    let d = load_dict();
    let cases: Vec<AppraisalCase> = load_jsonl("appraisal_and_pricing.jsonl");
    assert_eq!(cases.len(), 28);
    for (idx, c) in cases.iter().enumerate() {
        let (sk, sl) = detect_slot(&c.item);
        assert_eq!([sk.to_string(), sl.to_string()], c.slot, "case #{idx} slot");

        let (vals, _) = item_option_map(&c.item);
        assert_eq!(vals, c.option_map, "case #{idx} option_map ({})", c.item.ko);

        let krs = item_key_rolls(&c.item, &d.game);
        assert_eq!(krs, c.key_rolls, "case #{idx} key_rolls ({})", c.item.ko);

        let (pct, tier) = roll_grade(&krs);
        assert_eq!((pct, tier.to_string()), c.roll_grade, "case #{idx} roll_grade ({})", c.item.ko);

        let ap = appraise_item(&c.item, &d.game);
        assert_eq!(ap, c.appraisal, "case #{idx} appraisal ({} / {})", c.item.ko, c.item.kind);
    }
}

#[derive(Deserialize)]
struct TierGapCase {
    item: Item,
    listing: Listing,
    tier_gap: Option<TierGap>,
    score: MatchScore,
}

#[test]
fn parity_tier_gap_and_score_listing() {
    let d = load_dict();
    let cases: Vec<TierGapCase> = load_jsonl("tier_gap_and_score.jsonl");
    assert_eq!(cases.len(), 10);
    for (idx, c) in cases.iter().enumerate() {
        let tg = listing_tier_gap(&c.listing, &c.item);
        assert_eq!(tg, c.tier_gap, "case #{idx} tier_gap");

        let krs = item_key_rolls(&c.item, &d.game);
        let sc = score_listing(&c.listing, &c.item, &krs);
        assert_eq!(sc, c.score, "case #{idx} score_listing");
    }
}

#[test]
fn grief_duplicate_damage_disambiguates_breakpoints_and_similarity() {
    let d = load_dict();
    let grief = Item {
        ko: "슬픔".into(),
        en: "Grief".into(),
        kind: "runeword".into(),
        base: "버서커 액스 / Berserker Axe".into(),
        sockets: 5,
        options: vec![
            ["피해".into(), "24".into(), "".into()],
            ["공격 속도".into(), "36".into(), "%".into()],
            ["피해".into(), "395".into(), "".into()],
            ["적의 독 저항".into(), "-23".into(), "%".into()],
        ],
        ..Item::default()
    };
    let krs = item_key_rolls(&grief, &d.game);
    let dmg_kr = krs.iter().find(|k| k.key == "dmg").expect("dmg roll");
    assert_eq!(dmg_kr.value, 395.0);

    // Appraisal breakpoint reason must see 395 (hit), NOT 24 (miss)
    let ap = appraise_item(&grief, &d.game);
    assert!(
        ap.reasons.iter().any(|(tag, txt)| tag == "충족" && txt.contains("피해 390+ 충족 (395)")),
        "expected 피해 390+ 충족 (395), got {:?}",
        ap.reasons
    );
    assert!(
        !ap.reasons.iter().any(|(_, txt)| txt.contains("현재 24")),
        "must not report base damage 24 in reasons: {:?}",
        ap.reasons
    );

    // Matching listing with dmg=395 & ias=36 must NOT get capped at 60% due to base damage 24
    let mut listing = Listing {
        id: "grief-395".into(),
        title: "슬픔 36공속 395추뎀".into(),
        site: "chaoscube".into(),
        kind: "runeword".into(),
        base: "버서커 액스".into(),
        ..Listing::default()
    };
    listing.options.insert("dmg".into(), serde_json::json!(395));
    listing.options.insert("ias".into(), serde_json::json!(36));
    let sc = score_listing(&listing, &grief, &krs);
    assert_eq!(sc.tier_note, "", "should have no tier gap for identical +395 roll");
    assert!(sc.similarity.unwrap_or(0) >= 95, "expected >=95% similarity, got {:?}", sc);
}

#[test]
fn damage_reduction_and_elemental_damage_never_become_flat_dmg() {
    use d2r_core::model::parse_option;

    // Flat DR: "피해 3 감소" -> flat_dr ("물리 피해 감소 (수치)"), NOT "dmg" ("피해")
    assert_eq!(option_key("피해 3 감소"), "flat_dr");
    assert_eq!(option_key("Damage Reduced by 3"), "flat_dr");
    assert_eq!(
        parse_option("피해 3 감소"),
        Some(["물리 피해 감소 (수치)".into(), "3".into(), "".into()])
    );

    // Magic DR: "마법 피해 3 감소" -> magic_damage_reduction ("마법 피해 감소"), NOT "dmg"
    assert_eq!(option_key("마법 피해 3 감소"), "magic_damage_reduction");
    assert_eq!(option_key("Magic Damage Reduced by 3"), "magic_damage_reduction");
    assert_eq!(
        parse_option("마법 피해 3 감소"),
        Some(["마법 피해 감소".into(), "3".into(), "".into()])
    );

    // Percent DR: "피해 10% 감소" -> dr ("피해 감소")
    assert_eq!(option_key("피해 10% 감소"), "dr");
    assert_eq!(option_key("Damage Reduced by 10%"), "dr");
    assert_eq!(
        parse_option("피해 10% 감소"),
        Some(["피해 감소".into(), "10".into(), "%".into()])
    );

    // Non-flat-damage lines must NOT collapse to "dmg"
    assert_ne!(option_key("공격자가 받는 피해 5"), "dmg");
    assert_ne!(option_key("피해의 5%가 마나로 전환됨"), "dmg");
    assert_ne!(option_key("화염 피해 10-20 추가"), "dmg");
    assert_ne!(option_key("마법 피해 1-10 추가"), "dmg");
    assert_ne!(option_key("투척 피해: 30~60"), "dmg");

    // Genuine Grief flat damage still maps to "dmg"
    assert_eq!(option_key("피해 +375"), "dmg");
    assert_eq!(parse_option("피해 +375"), Some(["피해".into(), "375".into(), "".into()]));
}
