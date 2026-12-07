//! 100% Parity test suite comparing Rust `d2r-core` against frozen Python V15 golden fixtures.

use d2r_core::appraisal::{Appraisal, TierGap, appraise_item, detect_slot, listing_tier_gap};
use d2r_core::model::{Dictionary, Item, Listing};
use d2r_core::pricing::{
    KeyRoll, MatchScore, class_skill_key, item_key_rolls, item_option_map, roll_grade,
    score_listing, summarize_prices,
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

#[test]
fn dcinside_rings_and_amulets_regression() {
    let d = load_dict();

    // #1: 10 FCR / 78 AR / 3% ML / 7% LL / 49 Mana / 8@ Dual-leech FCR Ring -> tradeable (~4pt), NOT charsi
    let r1 = d.parse(
        "피의 장인\n반지\n요구 레벨: 65\n시전 속도 +10%\n명중률 +78\n적중당 마나 3% 훔침\n적중당 생명력 7% 훔침\n마나 +49\n모든 저항 +8",
        None,
        None,
    );
    let (m1, _) = item_option_map(&r1);
    assert_eq!(m1.get("manadrainmindam").copied(), Some(3.0));
    assert_eq!(m1.get("lifedrainmindam").copied(), Some(7.0));
    assert_eq!(m1.get("mana").copied(), Some(49.0), "mana +49 must NOT be overwritten by 3% mana leech");
    let ap1 = appraise_item(&r1, &d.game);
    assert_eq!(ap1.code, "tradeable", "Item #1 dual-leech FCR ring must be tradeable: {:?}", ap1);

    // #2: 10 FCR / 12 Str / 12 Dex / 15 CR / 28 LR / 8 MF -> tradeable (~4pt)
    let r2 = d.parse(
        "타락의 고리\n반지\n구레벨:48\n시전 속도 +10%\n힘 +12\n민첩 +12\n냉기 저항 +15%\n번개 저항 +28%\n마법 아이템 발견 확률 8% 증가",
        None,
        None,
    );
    assert_eq!(r2.level, Some(48), "clipped 구레벨:48 must still parse level=48");
    let ap2 = appraise_item(&r2, &d.game);
    assert_eq!(ap2.code, "tradeable", "Item #2 24-stat FCR dual-res ring must be tradeable: {:?}", ap2);

    // #3: Crafted +2 Ama / 18 FCR / 19 Mana / 5% Regen / 10@ / 33 GF -> jackpot
    let r3 = d.parse(
        "구울 목가리개\n목걸이\n구레벨:89\n아마존 기술 레벨 +2\n시전 속도 +18%\n마나 +19\n마나 재생 5%\n모든 저항 +10\n괴물에게서 얻는 금화 33% 증가",
        None,
        None,
    );
    let ap3 = appraise_item(&r3, &d.game);
    assert_eq!(ap3.code, "jackpot", "Item #3 +2 Ama 18 FCR crafted amulet must be jackpot: {:?}", ap3);

    // #4: 10 FCR / 6% ML (even if OCR clips 훔침) / 29 CR -> self_use (3pt), NOT charsi
    let r4 = d.parse(
        "큰까마귀의 고리\n반지\n구레벨:74\n시전 속도 +10%\n적중당 마나6%\n냉기 저항 +29%\n독 지속시간 25% 감소",
        None,
        None,
    );
    let (m4, _) = item_option_map(&r4);
    assert_eq!(m4.get("manadrainmindam").copied(), Some(6.0));
    let ap4 = appraise_item(&r4, &d.game);
    assert_eq!(ap4.code, "self_use", "Item #4 10 FCR 6 ML 29 CR ring must be self_use: {:?}", ap4);

    // #9: +2 Barb / 7% ML / 24 Str / 20/20/20/36 split All Res / MDR 3 (even if OCR clips 목걸이 -> 목걸) -> tradeable
    let r9 = d.parse(
        "피의 표적\n목걸\n구레벨:67\n야만용사 기술 레벨 +2\n적중당 마나 7% 훔침\n힘 +24\n냉기 저항 +20%\n번개 저항 +20%\n화염 저항 +20%\n독 저항 +36%\n마법 피해 3 감소",
        None,
        None,
    );
    assert!(r9.base.contains("목걸이"), "clipped 목걸 must resolve base to 목걸이 / Amulet, got '{}'", r9.base);
    let ap9 = appraise_item(&r9, &d.game);
    assert_eq!(ap9.code, "tradeable", "Item #9 +2 Barb 24 Str 20@ 7ML amulet must be tradeable: {:?}", ap9);
}

#[test]
fn bench278_p1_skin_and_validation_regressions() {
    use d2r_core::pricing::item_key_rolls;

    let d = load_dict();

    // 1. holdout/goongdam-888-027: match_stat must apply normalize_d2r_stat (|70% -> 170%) before NFKC
    let halaberd = d.parse(
        "할라버드의통치\n'컨커러크라운'\n방어력:432\n내구도:50/50\n필힘:174\n구레벨:77\n야만용사기술레벨+2\n타격회복속도+20%\n\"방어력+|70%증가\n생명력회복+23",
        None,
        None,
    );
    assert_eq!(halaberd.ko, "할라버드의 통치");
    assert!(
        halaberd.options.iter().any(|[l, v, u]| l == "방어력 증가" && v == "170" && u == "%"),
        "Halaberd edef 170% lost: {:?}",
        halaberd.options
    );

    // 2. user2/user-1 & user-2: literal-minus enemy poison res & no range-annotation price pollution
    let grief_u2 = d.parse(
        "[슬픔]\n공속30~40%\n피해340~400/적처생10~15\n콜로서스 블레이드[⑥]©RU\n'에드티르로말랄'\n한손피해:25-65\n요구레벨: 63\n공격 속도 +38%\n피해+379\n적의 독 저항-24%\n'적처치시생명력 ±12\n홈있음(5)",
        None,
        None,
    );
    assert_eq!(grief_u2.ko, "슬픔");
    assert!(
        grief_u2.options.iter().any(|[l, v, u]| l == "적의 독 저항" && v == "-24" && u == "%"),
        "Grief -24% poison res missing: {:?}",
        grief_u2.options
    );
    let grief_rolls = item_key_rolls(&grief_u2, &d.game);
    assert!(
        grief_rolls.iter().any(|r| r.key == "dmg" && (r.value - 379.0).abs() < 1e-6),
        "Grief dmg must be 379 (not range note 340): {:?}",
        grief_rolls
    );

    // 3. skin/web-005 & web-012 & blind/spirit-crystal: range annotations must NOT cause ambiguous drop or pricing pollution
    let phoenix = d.parse(
        "장착 시 [10~15] 레벨 속죄 오라 효과 적용\n피해 +[350~400]%증가\n원거리 공격방어력 +[350~400]\n화염 흡수+[15~21]\n불사조\n모너크 [EL.4]4\n방어력:148\n요구레벨:65\n장착 시15레벨 속죄 오라 효과 적용\n피해+400%증가\n적의 화염 저항-28%\n생명력+100\n홈있음(4)",
        None,
        None,
    );
    assert_eq!(phoenix.ko, "불사조");
    assert!(
        phoenix.options.iter().any(|[l, v, u]| l == "증가 피해" && v == "400" && u == "%"),
        "Phoenix ED 400% lost: {:?}",
        phoenix.options
    );
    assert!(
        phoenix.options.iter().any(|[l, v, u]| l == "적의 화염 저항" && v == "-28" && u == "%"),
        "Phoenix -28% fire res missing: {:?}",
        phoenix.options
    );

    let spirit = d.parse(
        "'[영혼]\n시전속도 25~35%\n마나 89~112/마흡 +3~8\n모너크*\n방어력:106\n요구 레벨: 54\n모든 기술 +2\n시전 속도 +34%\n마나 +103\n홈있음(4)",
        None,
        None,
    );
    assert_eq!(spirit.ko, "영혼");
    assert!(
        spirit.options.iter().any(|[l, v, u]| l == "시전 속도" && v == "34" && u == "%"),
        "Spirit FCR 34% lost: {:?}",
        spirit.options
    );
    let spirit_rolls = item_key_rolls(&spirit, &d.game);
    assert!(
        spirit_rolls.iter().any(|r| r.key == "mana" && (r.value - 103.0).abs() < 1e-6),
        "Spirit mana must be 103 (not range note 89): {:?}",
        spirit_rolls
    );

    // 4. Decorated titles: thresher:5*, volcanic-staff③, rare-leather②, web-009, web-011, watcher
    let thresher = d.parse("쓰레셔:5*\n양손피해:12-141\n내구도:34/65\n요구레벨:53\n홈있음(4)", None, None);
    assert_eq!(thresher.ko, "쓰레셔");
    assert_eq!(thresher.kind, "base");

    let staff = d.parse("화산의롱스태프③\n양손피해:2-8\n내구도:30/30\n요구레벨: 45\n화염 기술 +3(원소술사 전용)", None, None);
    assert_eq!(staff.ko, "화산의 롱스태프");
    assert_eq!(staff.kind, "magic");

    let rare_leather = d.parse("질품의 껍질\n\"하드레더아머②\n방어력:28\n요구레벨:3\n방어력+12%증가\n생명력+1", None, None);
    assert_eq!(rare_leather.ko, "질풍의 껍질");
    assert_eq!(rare_leather.kind, "rare");

    let crescent = d.parse("피해 +[180~22]%증가\n마범흡수+[9~]]]\n초승달\n[밀리터리픽[NO.6]\n'샤엘우움티르'\n한손피해:28-45\n피해+185%증가\n홈있음(3)", None, None);
    assert_eq!(crescent.ko, "초승달");
    assert!(crescent.options.iter().any(|[l, v, u]| l == "증가 피해" && v == "185" && u == "%"));

    let protector = d.parse("냉피5-10%(or)냉깍5-10%\n경험치3-5%\n(금화25-50%|매찬15-35%)\n'보호자의 서리*{냉기»\n주얼\n요구레벨:75", None, None);
    assert_eq!(protector.ko, "보호자의 서리");

    // 5. Compat MF & All-Res labels: web-019, iv-5744-1492-001#c, iv-5744-1685-001
    let mf1 = d.parse("'혼돈의 목 장식\n'목걸이\n요구레벨30\n힘+1\n모든저항+9\n·법 아이템 발견 확률 24% 증", None, None);
    assert!(mf1.options.iter().any(|[l, v, u]| l == "매직 아이템 발견" && v == "24" && u == "%"), "{:?}", mf1.options);

    let mf2 = d.parse("폭풍의짓밟기\n라트플레트부츠[N1I]\n요구레벨:37\n마법아템발견 확률17%증가", None, None);
    assert!(mf2.options.iter().any(|[l, v, u]| l == "매직 아이템 발견" && v == "17" && u == "%"), "{:?}", mf2.options);

    let res_jwl = d.parse("씁쓸한눈\n주얼*\n구레벨:42\n명중률+20\n고든저항+9", None, None);
    assert!(res_jwl.options.iter().any(|[l, v, _]| l == "모든 저항" && v == "9"), "{:?}", res_jwl.options);
}

/// RotW Colossal Ancients unique jewels (base cjw, level req 75). They are `spawnable`-less in
/// uniqueitems.json and were missing from the dictionary, so tooltips fell back to an unknown jewel.
#[test]
fn recognizes_rotw_uber_jewels() {
    let d = load_dict();
    // (tooltip, en, expected key rolls (key, value, low, high), expected grade)
    type Case<'a> = (&'a str, &'a str, &'a [(&'a str, f64, f64, f64)], i64);
    let cases: [Case; 8] = [
        ("수호자의 불\n주얼\n요구 레벨: 75\n피격 시 1% 확률로 25 레벨 불길 시전\n화염 기술 피해 +8%\n적의 화염 저항 -7%\n경험치 획득량 +4%\n마법 아이템 발견 확률 30% 증가\n괴물에게서 얻는 금화 40% 증가",
         "Defender's Fire",
         &[("passive_fire_mastery", 8.0, 5.0, 10.0), ("passive_fire_pierce", -7.0, 5.0, 10.0), ("item_addexperience", 4.0, 3.0, 5.0), ("mf", 30.0, 15.0, 35.0), ("gf", 40.0, 25.0, 50.0)], 57),
        ("수호자의 역정\n주얼\n요구 레벨: 75\n피격 시 1% 확률로 25 레벨 뼈 갑옷 시전\n독 기술 피해 +6%\n적의 독 저항 -10%\n경험치 획득량 +3%\n마법 아이템 발견 확률 15% 증가\n괴물에게서 얻는 금화 25% 증가",
         "Defender's Bile",
         &[("passive_pois_mastery", 6.0, 5.0, 10.0), ("passive_pois_pierce", -10.0, 5.0, 10.0), ("item_addexperience", 3.0, 3.0, 5.0), ("mf", 15.0, 15.0, 35.0), ("gf", 25.0, 25.0, 50.0)], 15),
        ("보호자의 서리\n주얼\n요구 레벨: 75\n피격 시 1% 확률로 25 레벨 얼어붙은 갑옷 시전\n냉기 기술 피해 +10%\n적의 냉기 저항 -10%\n경험치 획득량 +5%\n마법 아이템 발견 확률 35% 증가\n괴물에게서 얻는 금화 50% 증가",
         "Protector's Frost",
         &[("passive_cold_mastery", 10.0, 5.0, 10.0), ("passive_cold_pierce", -10.0, 5.0, 10.0), ("item_addexperience", 5.0, 3.0, 5.0), ("mf", 35.0, 15.0, 35.0), ("gf", 50.0, 25.0, 50.0)], 100),
        ("보호자의 돌\n주얼\n요구 레벨: 75\n피격 시 1% 확률로 15 레벨 흐리기 시전\n피해 +40% 증가\n적 물리 피해 저항 -9%\n경험치 획득량 +4%\n마법 아이템 발견 확률 25% 증가\n괴물에게서 얻는 금화 30% 증가",
         "Protector's Stone",
         &[("ed", 40.0, 30.0, 50.0), ("passive_dmg_pierce", -9.0, 5.0, 10.0), ("item_addexperience", 4.0, 3.0, 5.0), ("mf", 25.0, 15.0, 35.0), ("gf", 30.0, 25.0, 50.0)], 49),
        ("감시자의 천둥\n주얼\n요구 레벨: 75\n피격 시 1% 확률로 25 레벨 회오리 갑옷 시전\n번개 기술 피해 +5%\n적의 번개 저항 -5%\n경험치 획득량 +3%\n마법 아이템 발견 확률 15% 증가\n괴물에게서 얻는 금화 25% 증가",
         "Guardian's Thunder",
         &[("passive_ltng_mastery", 5.0, 5.0, 10.0), ("passive_ltng_pierce", -5.0, 5.0, 10.0), ("item_addexperience", 3.0, 3.0, 5.0), ("mf", 15.0, 15.0, 35.0), ("gf", 25.0, 25.0, 50.0)], 0),
        ("감시자의 빛\n주얼\n요구 레벨: 75\n피격 시 1% 확률로 25 레벨 정신 결계 시전\n마법 기술 피해 +7%\n적 마법 저항 -8%\n경험치 획득량 +5%\n마법 아이템 발견 확률 35% 증가\n괴물에게서 얻는 금화 50% 증가",
         "Guardian's Light",
         &[("passive_mag_mastery", 7.0, 5.0, 10.0), ("passive_mag_pierce", -8.0, 5.0, 10.0), ("item_addexperience", 5.0, 3.0, 5.0), ("mf", 35.0, 15.0, 35.0), ("gf", 50.0, 25.0, 50.0)], 84),
        ("Guardian's Light\nJewel\nRequired Level: 75\n+7% to Magic Skill Damage\n-8% to Enemy Magic Resistance",
         "Guardian's Light",
         &[("passive_mag_mastery", 7.0, 5.0, 10.0), ("passive_mag_pierce", -8.0, 5.0, 10.0)], 50),
        ("Protector's Stone\nJewel\nRequired Level: 75\n+40% Enhanced Damage\n-10% to Enemy Physical Damage Resistance",
         "Protector's Stone",
         &[("ed", 40.0, 30.0, 50.0), ("passive_dmg_pierce", -10.0, 5.0, 10.0)], 67),
    ];
    for (raw, en, want, grade) in cases {
        let item = d.parse(raw, None, None);
        assert_eq!(item.kind, "unique", "{en}: {item:?}");
        assert_eq!(item.en, en);
        assert_eq!(item.confidence, "높음", "{en}");
        assert_eq!(item.level, Some(75), "{en}");
        let rolls = item_key_rolls(&item, &d.game);
        let mut got: Vec<_> = rolls.iter().map(|r| (r.key.as_str(), r.value, r.low, r.high)).collect();
        let mut exp: Vec<_> = want.iter().map(|&(k, v, lo, hi)| (k, v, Some(lo), Some(hi))).collect();
        got.sort_by(|a, b| a.0.cmp(b.0));
        exp.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(got, exp, "{en}: key rolls");
        assert_eq!(roll_grade(&rolls).0, Some(grade), "{en}: grade from {rolls:?}");
        // signed pierce rolls display as negatives
        for r in rolls.iter().filter(|r| r.key.ends_with("_pierce")) {
            assert!(r.fmt_value().starts_with('-'), "{en}: {} -> {}", r.key, r.fmt_value());
        }
    }

    // On-hit skills live only in roll_templates (literal mods): chance 1%, level 25 (Stone: 15).
    let bundle = DataBundle::load_from_dir(workspace_root().join("data")).expect("load bundle");
    let rotw = &bundle.roll_templates.layers["rotw"];
    for (en, lvl, skill) in [
        ("Defender's Fire", 25, "Blaze"), ("Defender's Bile", 25, "Bone Armor"),
        ("Protector's Frost", 25, "Frozen Armor"), ("Protector's Stone", 15, "Fade"),
        ("Guardian's Thunder", 25, "Cyclone Armor"), ("Guardian's Light", 25, "Psychic Ward"),
    ] {
        let rec = &rotw[en]["unique"];
        assert_eq!((rec.base.as_str(), rec.level), ("cjw", 75), "{en}");
        let m = &rec.mods[0];
        assert_eq!((m.0.as_str(), m.1.as_str(), m.2, m.3), ("item_skillongethit", "literal", 1, lvl), "{en}");
        assert!(m.5.ends_with(&format!("{skill} when struck")), "{en}: {}", m.5);
        assert_eq!(rec.mods.len(), 6, "{en}");
    }
}

/// Sunder charms: original (season), Latent (PreCrafted) and Renewed (Crafted, base cs2 shown as
/// "거대 부적"). Renewed = fixed penalty + one option from each of 5 pick groups (propertygroups.json).
#[test]
fn normalizes_d2r_font_b_as_eight() {
    assert_eq!(normalize_d2r_stat("피해 +B7% 증가"), "피해 +87% 증가");
    assert_eq!(normalize_d2r_stat("모든 능력치 +B"), "모든 능력치 +8");
    assert_eq!(normalize_d2r_stat("적의 번개 저항-B%"), "적의 번개 저항-8%");
    assert_eq!(normalize_d2r_stat("마나 +1B"), "마나 +18");
    // Letters elsewhere stay untouched.
    assert_eq!(normalize_d2r_stat("+2 to Barbarian Skills"), "+2 to Barbarian Skills");
    assert_eq!(normalize_d2r_stat("+B Bonus"), "+B Bonus");
}

#[test]
fn appraises_sunder_charms() {
    let d = load_dict();
    let grade_of = |raw: &str| {
        let it = d.parse(raw, None, None);
        let rolls = item_key_rolls(&it, &d.game);
        let code = appraise_item(&it, &d.game).code;
        (it, roll_grade(&rolls).0, code)
    };
    // (tooltip, en, grade, appraisal code)
    let cases: [(&str, &str, Option<i64>, &str); 9] = [
        ("추위의 파열\n거대 부적\n요구 레벨: 75\n괴물의 냉기 면역이 파괴됨\n냉기 저항 -72%", "Cold Rupture", Some(90), "jackpot"),
        ("뼈의 분쇄\n거대 부적\n요구 레벨: 75\n괴물의 물리 면역이 파괴됨\n받는 물리 피해 12% 증가", "Bone Break", Some(80), "tradeable"),
        ("잠복하는 뼈의 분쇄\n거대 부적\n요구 레벨: 75\n괴물의 물리 면역이 파괴됨\n받는 물리 피해 15% 증가", "Latent Bone Break", Some(50), "tradeable"),
        ("잠복하는 칠흑의 천공\n거대 부적\n요구 레벨: 75\n괴물의 마법 면역이 파괴됨\n마법 저항 -50%", "Latent Black Cleft", Some(75), "tradeable"),
        ("새로워진 추위의 파열\n거대 부적\n요구 레벨: 75\n괴물의 냉기 면역이 파괴됨\n냉기 저항 -70%\n냉기 기술 피해 +12%\n마법 아이템 발견 확률 20% 증가\n생명력 +50\n타격 회복 속도 +20%\n마법 피해 8 감소",
         "Renewed Cold Rupture", Some(65), "tradeable"),
        ("새로워진 뼈의 분쇄\n거대 부적\n요구 레벨: 75\n괴물의 물리 면역이 파괴됨\n받는 물리 피해 10% 증가\n피해 +90% 증가\n괴물에게서 얻는 금화 40% 증가\n마나 +30\n모든 능력치 +6\n피해 7 감소",
         "Renewed Bone Break", Some(53), "tradeable"),
        ("새로워진 칠흑의 천공\n거대 부적\n요구 레벨: 75\n괴물의 마법 면역이 파괴됨\n마법 저항 -45%\n적 마법 저항 -9%\n마법 아이템 발견 확률 25% 증가\n생명력 +65\n달리기/걷기 속도 +10%\n마법 피해 10 감소",
         "Renewed Black Cleft", Some(97), "jackpot"),
        // Truncated read: only 2 of 5 pick groups visible -> no grade verdict.
        ("새로워진 추위의 파열\n거대 부적\n요구 레벨: 75\n괴물의 냉기 면역이 파괴됨\n냉기 저항 -70%\n냉기 기술 피해 +12%\n생명력 +50",
         "Renewed Cold Rupture", Some(71), "check_needed"),
        ("Renewed Cold Rupture\nGrand Charm\nRequired Level: 75\nMonster Cold Immunity is Sundered\nCold Resist -70%\n+12% to Cold Skill Damage\n20% Better Chance of Getting Magic Items\n+50 to Life\n+20% Faster Hit Recovery\nMagic Damage Reduced by 8",
         "Renewed Cold Rupture", Some(65), "tradeable"),
    ];
    for (raw, en, grade, code) in cases {
        let (it, g, c) = grade_of(raw);
        assert_eq!((it.kind.as_str(), it.en.as_str(), it.confidence.as_str()), ("unique", en, "높음"), "{raw}");
        assert_eq!(g, grade, "{en}: grade");
        assert_eq!(c, code, "{en}: appraisal");
    }

    // Two picks from the same group (mf + gf) is not a valid Renewed roll.
    let (_, _, c) = grade_of("새로워진 추위의 파열\n거대 부적\n요구 레벨: 75\n냉기 저항 -70%\n냉기 기술 피해 +12%\n마법 아이템 발견 확률 20% 증가\n괴물에게서 얻는 금화 40% 증가\n생명력 +50\n타격 회복 속도 +20%\n마법 피해 8 감소");
    assert_eq!(c, "check_needed");

    // A title wrapped after the prefix must keep the Renewed identity (not the plain season charm).
    let wrapped = d.parse("새로워진\n추위의 파열\n거대 부적\n요구 레벨: 75\n냉기 저항 -70%\n냉기 기술 피해 +12%", None, None);
    assert_eq!((wrapped.en.as_str(), wrapped.ko.as_str()), ("Renewed Cold Rupture", "새로워진 추위의 파열"));
    assert!(wrapped.options.iter().any(|[l, v, _]| l == "냉기 기술 피해" && v == "12"), "{:?}", wrapped.options);
    let mut tones = IndexMap::new();
    tones.insert("새로워진".to_string(), "unique".to_string());
    tones.insert("추위의 파열".to_string(), "unique".to_string());
    let wrapped_ocr = d.parse("새로워진\n추위의 파열\n거대 부적\n요구 레벨: 75\n냉기 저항 -70%", Some(&tones), Some(3));
    assert_eq!(wrapped_ocr.en, "Renewed Cold Rupture");
    // Same, after two range-annotation lines (prefix on the third line).
    let wrapped_late = d.parse(
        "냉피5-15%(or)냉깍5-10%\n생명10-65(or)마나10-75\n새로워진\n추위의 파열\n거대 부적\n요구 레벨: 75\n냉기 저항 -70%",
        None,
        None,
    );
    assert_eq!(wrapped_late.en, "Renewed Cold Rupture", "{:?}", wrapped_late);
}

/// Skill-tree bonuses on uniques ("+1-2 to Poison and Bone Skills (Necromancer Only)") come from
/// d2data `skilltab` props (`d2data_audit --enrich`); the class restriction suffix must not block
/// the match.
#[test]
fn grades_skill_tree_rolls_on_uniques() {
    let d = load_dict();
    let cases: [(&str, &str, &[(&str, f64, f64, f64)]); 5] = [
        ("죽음의 거미줄\n언어스드 원드\n요구 레벨: 66\n모든 기술 +2\n독과 뼈 기술 +2 (강령술사 전용)\n적의 독 저항 -45%\n적 처치 시 생명력 +10\n적 처치 시 마나 +12",
         "Death's Web",
         &[("skill_nec_pb", 2.0, 1.0, 2.0)]),
        ("Death's Web\nUnearthed Wand\nRequired Level: 66\n+2 to All Skills\n+1 to Poison and Bone Skills (Necromancer Only)\n-45% to Enemy Poison Resistance",
         "Death's Web",
         &[("skill_nec_pb", 1.0, 1.0, 2.0)]),
        ("악마뿔의 날\n디스트로이어 헬름\n요구 레벨: 61\n공격 속도 +10%\n적중당 생명력 5% 훔침\n함성 +3 (야만용사 전용)\n숙련 +2 (야만용사 전용)\n전투 기술 +1 (야만용사 전용)\n공격자가 피해를 60 받음\n방어력 +140% 증가",
         "Demonhorn's Edge",
         &[("skill_bar_warcries", 3.0, 1.0, 3.0), ("skill_bar_mastery", 2.0, 1.0, 3.0), ("skill_bar_combat", 1.0, 1.0, 3.0)]),
        ("돌까마귀
메이트리어컬 스피어
요구 레벨: 64
피해 +250% 증가
방어력 +500
모든 저항 +40
투창과 창 기술 +3 (아마존 전용)
마법 피해 13 감소",
         "Stoneraven",
         &[("skill_ama_jav", 3.0, 1.0, 3.0), ("bonus_def", 500.0, 400.0, 600.0)]),
        // Three necromancer trees: "소환 기술" must not borrow "저주" from elsewhere in the tooltip.
        ("어둠의 종자
블러드로드 스컬
요구 레벨: 65
저주 +1 (강령술사 전용)
독과 뼈 기술 +2 (강령술사 전용)
소환 기술 +3 (강령술사 전용)
시전 속도 +30%
최대 마나 10% 증가
방어력 +150% 증가",
         "Darkforce Spawn",
         &[("skill_nec_curse", 1.0, 1.0, 3.0), ("skill_nec_pb", 2.0, 1.0, 3.0), ("skill_nec_sum", 3.0, 1.0, 3.0)]),
    ];
    for (raw, en, want) in cases {
        let item = d.parse(raw, None, None);
        assert_eq!((item.kind.as_str(), item.en.as_str()), ("unique", en), "{raw}");
        for &(key, value, lo, hi) in want {
            let check = item.option_checks.get(key).unwrap_or_else(|| panic!("{en}: no {key} in {:?}", item.option_checks));
            assert_eq!((check.status.as_str(), check.value), ("variable", Some(value as i32)), "{en}: {key}");
            let rolls = item_key_rolls(&item, &d.game);
            let r = rolls.iter().find(|r| r.key == key).unwrap_or_else(|| panic!("{en}: {key} not a key roll: {rolls:?}"));
            assert_eq!((r.value, r.low, r.high), (value, Some(lo), Some(hi)), "{en}: {key}");
        }
    }
}

/// Price summary: CP buckets of 4+ prices show the middle half and a confidence; Traderie barter
/// quotes are converted into their most common payment (anchor solver over OR alternatives).
#[test]
fn summarizes_prices_with_robust_ranges_and_barter_values() {
    let d = load_dict();
    let item = d.parse("할리퀸 관모\n샤코\n요구 레벨: 62\n모든 기술 +2\n받는 물리 피해 10% 감소", None, None);
    let listing = |site: &str, id: &str, price: Option<f64>, raw: &str| Listing {
        season: "ladder".into(),
        mode: "sc".into(),
        side: "sell".into(),
        id: id.into(),
        site: site.into(),
        price,
        currency: if price.is_some() { "CP".into() } else { "unknown".into() },
        price_raw: raw.into(),
        ..Listing::default()
    };
    let mut rows: Vec<Listing> = [100.0, 110.0, 120.0, 130.0, 9000.0]
        .iter()
        .enumerate()
        .map(|(i, p)| listing("chaoscube", &format!("c{i}"), Some(*p), ""))
        .collect();
    for (i, q) in ["Ist Rune", "2× Ist Rune", "Ist Rune OR 2× Mal Rune", "4× Mal Rune"].iter().enumerate() {
        rows.push(listing("traderie", &format!("t{i}"), None, q));
    }
    // Other segment (non-ladder) and a 10-stack priced as a whole: neither may move the ladder value.
    for (i, q) in ["20× Ist Rune", "30× Ist Rune"].iter().enumerate() {
        rows.push(Listing { season: "nonladder".into(), ..listing("traderie", &format!("n{i}"), None, q) });
    }
    rows.push(Listing { quantity: Some(10), ..listing("traderie", "bundle", None, "Mal Rune") });
    let (_, summary) = summarize_prices(&rows, &item, &[], &IndexMap::new(), &d.game);
    assert!(summary.contains("래더 소프트코어 판매 중앙값 120 CP (중간 50% 110~130, 5건, 신뢰도 낮음)"), "{summary}");
    assert!(summary.contains("트레더리 래더 소프트코어 판매 환산 중앙값 1.5 이스트 룬 (1~2, 4건, 신뢰도 낮음)"), "{summary}");
    assert!(summary.contains("트레더리 비래더 소프트코어 판매 환산 중앙값 25 이스트 룬 (20~30, 2건, 신뢰도 낮음)"), "{summary}");
}

/// Single-skill bonuses: the generator doubled the skill name in the template ("%+d 전투 지시
/// 전투 지시"), so "+2 흉포한 격노 (드루이드 전용)" never matched; fixed by `d2data_audit --enrich`.
#[test]
fn grades_single_skill_rolls() {
    let d = load_dict();
    let item = d.parse(
        "세레부스의 이빨\n블러드 스피리트\n요구 레벨: 63\n변신 기술 +3 (드루이드 전용)\n명중률 보너스 90%\n적중당 생명력 8% 훔침\n상처 악화 확률 33%\n+1 흉포한 격노 (드루이드 전용)\n방어력 +135% 증가",
        None,
        None,
    );
    assert_eq!(item.en, "Cerebus' Bite");
    let check = &item.option_checks["skill:Feral Rage"];
    assert_eq!((check.status.as_str(), check.value), ("variable", Some(1)));
    let rolls = item_key_rolls(&item, &d.game);
    let r = rolls.iter().find(|r| r.key == "skill:Feral Rage").expect("feral rage roll");
    assert_eq!((r.value, r.low, r.high), (1.0, Some(1.0), Some(2.0)));
    let english = d.parse("Cerebus' Bite\nBlood Spirit\nRequired Level: 63\n+2 to Feral Rage (Druid Only)", None, None);
    assert_eq!(english.option_checks.get("skill:Feral Rage").and_then(|c| c.value), Some(2));
}

#[test]
fn requirement_line_with_dropped_yo_is_not_strength() {
    // OCR often drops the D2R-font "요" of "필요 힘: 80".
    for line in ["필힘:80", "필 힘: 80", "필ㅛ 힘: 80", "필민첩:45"] {
        let row = d2r_core::model::parse_option(line).expect(line);
        assert!(row[0].starts_with("필요 "), "{line} -> {row:?}");
        assert_ne!(option_key(&row[0]), "str", "{line}");
        assert_ne!(option_key(&row[0]), "dex", "{line}");
    }
    assert_eq!(option_key(&d2r_core::model::parse_option("힘 +80").unwrap()[0]), "str");
}

/// A tooltip as the OCR path hands it over: title colour + one title line.
fn parse_tooltip(d: &Dictionary, tone: &str, text: &str) -> Item {
    let mut tones = IndexMap::new();
    tones.insert(text.lines().next().unwrap().to_string(), tone.to_string());
    d.parse(text, Some(&tones), Some(1))
}

fn ranged(rolls: &[d2r_core::pricing::KeyRoll]) -> Vec<(String, f64, f64, f64)> {
    let mut v: Vec<_> = rolls
        .iter()
        .filter_map(|r| Some((r.key.clone(), r.value, r.low?, r.high?)))
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

#[test]
fn grades_magic_and_base_items_from_the_roll_table() {
    let d = load_dict();
    let k = |s: &str| s.to_string();

    // Magic suffix "of the Whale" (+81~100 life); 3 sockets of "Artisan's" are fixed.
    let whale = parse_tooltip(
        &d,
        "blue",
        "고래의 장인의 풀 플레이트 메일\n방어력: 152\n내구도: 59/70\n필요 힘: 80\n요구 레벨: 37\n생명력 +93\n홈 있음 (3)",
    );
    assert_eq!(ranged(&item_key_rolls(&whale, &d.game)), vec![(k("life"), 93.0, 81.0, 100.0)]);
    let ap = appraise_item(&whale, &d.game);
    assert_eq!(ap.code, "self_use", "{}", ap.summary);
    assert!(ap.slot_label.starts_with("매직 갑옷") && ap.slot_label.contains("2줄"), "{}", ap.slot_label);

    // White paladin shield: the "all resistances" automod (+5~45) on a 4-socket base.
    let targe = parse_tooltip(
        &d,
        "",
        "세이크리드 타아지\n방어력: 210\n막기 확률: 70%\n요구 레벨: 50\n모든 저항 +45\n홈 있음 (4)",
    );
    assert_eq!(ranged(&item_key_rolls(&targe, &d.game)), vec![(k("@res"), 45.0, 0.0, 45.0)]);
    assert!(item_key_rolls(&targe, &d.game).iter().all(|r| !r.key.contains("막기")));
    let ap = appraise_item(&targe, &d.game);
    assert_eq!(ap.code, "tradeable", "{}", ap.summary);
    assert!(ap.summary.contains("성기사 방패"), "{}", ap.summary);

    // White staff: staff mods (+1~3 single sorceress skills).
    let staff = parse_tooltip(
        &d,
        "",
        "아콘 스태프\n양손 피해: 83 - 99\n요구 레벨: 34\n+3 화염구 (원소술사 전용)\n+3 순간이동 (원소술사 전용)\n+1 냉기 숙련 (원소술사 전용)\n홈 있음 (5)",
    );
    assert_eq!(
        ranged(&item_key_rolls(&staff, &d.game)),
        vec![
            (k("skill:Cold Mastery"), 1.0, 1.0, 3.0),
            (k("skill:Fire Ball"), 3.0, 1.0, 3.0),
            (k("skill:Teleport"), 3.0, 1.0, 3.0),
        ]
    );
    assert_eq!(appraise_item(&staff, &d.game).code, "tradeable");

    // Magic claw: +3 Traps prefix, 40% IAS suffix and a +3 Lightning Sentry staff mod.
    let claw = parse_tooltip(
        &d,
        "blue",
        "기민의 약삭빠른 그레이터 탤런\n한손 피해: 50 - 60\n요구 레벨: 50\n덫 기술 +3 (암살자 전용)\n+3 번개 파수기 (암살자 전용)\n공격 속도 +40%",
    );
    assert_eq!(ranged(&item_key_rolls(&claw, &d.game)), vec![(k("skill:Lightning Sentry"), 3.0, 1.0, 3.0)]);
    let ap = appraise_item(&claw, &d.game);
    assert_eq!(ap.code, "jackpot", "{}", ap.summary);
    assert!(ap.slot_label.contains("2줄"), "staff mods are not affixes: {}", ap.slot_label);
}

#[test]
fn roll_table_keeps_real_stats_and_listing_keys() {
    let d = load_dict();
    let rare = |text: &str| {
        let mut tones = IndexMap::new();
        for l in text.lines().take(2) {
            tones.insert(l.to_string(), "yellow".to_string());
        }
        d.parse(text, Some(&tones), Some(2))
    };

    // "생명력 추출" (Life Tap) is a staff mod, not life: the real +20 life must stay a roll.
    let head = rare("고통의 껍질\n하이어러팬트 트로피\n방어력: 100\n요구 레벨: 50\n+3 생명력 추출 (강령술사 전용)\n생명력 +20");
    assert_eq!(head.kind, "rare", "{head:?}");
    let rolls = item_key_rolls(&head, &d.game);
    let get = |k: &str| rolls.iter().find(|r| r.key == k).map(|r| (r.value, r.low, r.high));
    assert_eq!(get("skill:Life Tap"), Some((3.0, Some(1.0), Some(3.0))), "{rolls:?}");
    assert_eq!(get("life"), Some((20.0, None, None)), "{rolls:?}");

    // A rare paladin shield's own resist affix stacks on the automod: no automod range for it.
    let shield = rare("고통의 껍질\n세이크리드 타아지\n방어력: 300\n요구 레벨: 60\n모든 저항 +65");
    assert!(item_key_rolls(&shield, &d.game).iter().all(|r| r.key != "@res" || r.low.is_none()));

    // Battle Orders keeps the key listings use.
    let visor = parse_tooltip(&d, "", "퓨리 바이저\n방어력: 200\n요구 레벨: 50\n+3 전투 지시 (야만용사 전용)\n홈 있음 (3)");
    let rolls = item_key_rolls(&visor, &d.game);
    assert!(rolls.iter().any(|r| r.key == "oskill:Battle Orders" && r.low == Some(1.0) && r.high == Some(3.0)), "{rolls:?}");

    // A 0-socket claw with +3/+2 skills is still a trade base (Larzuk socketing).
    let claw = parse_tooltip(
        &d,
        "",
        "그레이터 탤런\n한손 피해: 21 - 59\n요구 레벨: 45\n+3 불사조 일격 (암살자 전용)\n+2 천둥의 손톱 (암살자 전용)",
    );
    let ap = appraise_item(&claw, &d.game);
    assert_eq!(ap.code, "tradeable", "{} {:?}", ap.summary, item_key_rolls(&claw, &d.game));
}

#[test]
fn single_skill_is_not_its_tree_and_split_resists_count_as_all_res() {
    let d = load_dict();

    // "+3 전장의 함성" is War Cry, not the Warcries tree ("함성"): one line, one roll.
    let visor = parse_tooltip(&d, "", "퓨리 바이저\n방어력: 200\n요구 레벨: 50\n+3 전장의 함성 (야만용사 전용)");
    let rolls = item_key_rolls(&visor, &d.game);
    assert!(rolls.iter().all(|r| r.key != "skill_bar_warcries"), "{rolls:?}");
    assert!(rolls.iter().any(|r| r.key == "skill:War Cry"), "{rolls:?}");
    let ap = appraise_item(&visor, &d.game);
    assert!(!matches!(ap.code.as_str(), "tradeable" | "jackpot"), "{} {:?}", ap.summary, ap.reasons);

    // A bare tree name in single-skill shape stays the tree.
    for line in ["+2 함성 (야만용사 전용)", "+2 to Warcries (Barbarian Only)"] {
        let tree = d.parse(&format!("퓨리 바이저\n방어력: 200\n{line}"), None, None);
        let (values, _) = d2r_core::pricing::item_option_map(&tree);
        assert_eq!(values.get("skill_bar_warcries"), Some(&2.0), "{line}: {values:?}");
        assert!(item_key_rolls(&tree, &d.game).iter().all(|r| !r.key.starts_with("skill:")));
    }

    // Paladin shield: all-res 45 written as four split resists grades like "모든 저항 +45".
    let shield = |res: &str| {
        let text = format!("매 낙인의 세이크리드 타아지\n방어력: 210\n막기 확률: 70%\n요구 레벨: 50\n전투 기술 +2 (성기사 전용)\n{res}");
        appraise_item(&parse_tooltip(&d, "blue", &text), &d.game)
    };
    let split = shield("화염 저항 +45%\n냉기 저항 +45%\n번개 저항 +45%\n독 저항 +65%");
    let merged = shield("모든 저항 +45\n독 저항 +20%");
    assert_eq!(split.code, merged.code, "{} / {}", split.summary, merged.summary);
    assert!(split.reasons.iter().any(|(_, r)| r.contains("모든 저항 +45")), "{} | {} | {} | {:?}", split.code, split.slot_label, split.summary, split.reasons);
}

#[test]
fn phoenix_missile_def_and_substring_stat_collisions() {
    let d = load_dict();

    // Phoenix shield: "원거리 공격 방어력 +400" must NOT read base shield "방어력: 148",
    // and "최대 번개/화염 저항" must NOT collapse to normal light_res/fire_res.
    let phoenix = d.parse(
        "불사조\n모너크\n'벡스벡스로자'\n방어력: 148\n막기 확률: 42%\n내구도: 68/82\n필요 힘: 156\n요구 레벨: 65\n장착 시 15 레벨 속죄 오라 효과 적용\n피해 +400% 증가\n적의 화염 저항 -28%\n원거리 공격 방어력 +400\n생명력 +100\n최대 번개 저항 +10%\n최대 화염 저항 +15%\n화염 흡수 +21\n홈 있음 (4)",
        None,
        None,
    );
    let rolls = item_key_rolls(&phoenix, &d.game);
    let mdef = rolls
        .iter()
        .find(|r| r.key == "armorclass_vs_missile")
        .expect("Phoenix must have armorclass_vs_missile roll");
    assert_eq!(mdef.value, 400.0, "Phoenix missile defense must be 400, not base def 148: {rolls:?}");
    let (vals, _) = d2r_core::pricing::item_option_map(&phoenix);
    assert!(!vals.contains_key("light_res"), "max light res must not become light_res: {vals:?}");
    assert!(!vals.contains_key("fire_res"), "max fire res must not become fire_res: {vals:?}");

    // Substring collision guards across D2R stat templates
    assert_ne!(option_key("원거리 공격 방어력 +400"), "def");
    assert_ne!(option_key("근접 공격 방어력 +100"), "def");
    assert_ne!(option_key("적중당 괴물 방어력 50 감소"), "def");
    assert_eq!(option_key("최대 화염 저항 +15%"), "max_res");
    assert_eq!(option_key("최대 번개 저항 +10%"), "max_res");
    assert_ne!(option_key("공격자가 피해를 14 받음"), "dmg");
    assert_ne!(option_key("받는 피해의 12%만큼 마나 회복"), "mana");
    assert_ne!(option_key("받는 피해의 12%만큼 마나 회복"), "dmg");
    assert_ne!(option_key("악마에 대한 명중률 +200"), "ar");
    assert_ne!(option_key("언데드에 대한 명중률 +150"), "ar");
    assert_ne!(option_key("악마 처치 시 생명력 +14"), "life");
    assert_ne!(option_key("최대 생명력 5% 증가"), "life");
    assert_ne!(option_key("최대 마나 10% 증가"), "mana");
    assert_ne!(option_key("최대 내구도 13% 증가"), "durability");
}

#[test]
fn appraisal_slot_stats_use_roll_table_and_guard_dead_claw_sockets() {
    let d = load_dict();

    // 1. Magic body armor ("of the Whale" +93 life): appraisal stats must show d2data roll range
    //    81~100 and pct (63%), not "- / 참고".
    let whale = parse_tooltip(
        &d,
        "blue",
        "고래의 장인의 풀 플레이트 메일\n방어력: 152\n내구도: 59/70\n필요 힘: 80\n요구 레벨: 37\n생명력 +93\n홈 있음 (3)",
    );
    let ap_whale = appraise_item(&whale, &d.game);
    let life_row = ap_whale
        .stats
        .iter()
        .find(|s| s.key == "life")
        .expect("life stat breakdown");
    assert_eq!(life_row.pct, Some(63), "{life_row:?}");
    assert!(life_row.range_text.contains("81~100"), "{life_row:?}");

    // 2. Magic claw with +3 Lightning Sentry staffmod: appraisal stats must show clean Korean
    //    skill label "번개 파수기" (+1~+3, 100%) and must NEVER leak raw compact slug.
    let magic_claw = parse_tooltip(
        &d,
        "blue",
        "기민의 약삭빠른 그레이터 탤런\n한손 피해: 50 - 60\n요구 레벨: 50\n덫 기술 +3 (암살자 전용)\n+3 번개 파수기 (암살자 전용)\n공격 속도 +40%",
    );
    let ap_mclaw = appraise_item(&magic_claw, &d.game);
    let ls_row = ap_mclaw
        .stats
        .iter()
        .find(|s| s.key == "skill:Lightning Sentry")
        .expect("Lightning Sentry stat row");
    assert_eq!(ls_row.label, "번개 파수기", "{ls_row:?}");
    assert_eq!(ls_row.pct, Some(100), "{ls_row:?}");
    assert!(ls_row.range_text.contains("+1~+3"), "{ls_row:?}");
    assert!(
        ap_mclaw.stats.iter().all(|s| !s.label.contains("암살자전용")),
        "raw compact skill slug must not leak into stats: {:?}",
        ap_mclaw.stats
    );

    // 3. White Assassin Claws: 1os and 2os cannot make 3os Mosaic/Plague/Chaos and cannot be
    //    Larzuk-socketed, so they must NOT be marked tradeable even with +3/+3 or Superior.
    for (sockets, title) in [(1, "그레이터 탤런"), (2, "고급 그레이터 탤런")] {
        let dead_claw = parse_tooltip(
            &d,
            "",
            &format!(
                "{title}\n한손 피해: 21 - 59\n요구 레벨: 45\n+3 불사조 일격 (암살자 전용)\n+3 천둥의 손톱 (암살자 전용)\n홈 있음 ({sockets})"
            ),
        );
        let ap = appraise_item(&dead_claw, &d.game);
        assert_eq!(ap.code, "self_use", "{sockets}os claw must not be tradeable: {} | {:?}", ap.summary, ap.reasons);
        assert!(ap.short_warning.contains("모자이크") && ap.short_warning.contains("라주크"), "{ap:?}");
    }

    // 3os Assassin Claw stays tradeable.
    let good_3os_claw = parse_tooltip(
        &d,
        "",
        "그레이터 탤런\n한손 피해: 21 - 59\n요구 레벨: 45\n+3 불사조 일격 (암살자 전용)\n+2 천둥의 손톱 (암살자 전용)\n홈 있음 (3)",
    );
    let ap_3os = appraise_item(&good_3os_claw, &d.game);
    assert_eq!(ap_3os.code, "tradeable", "{}", ap_3os.summary);
    assert!(ap_3os.short_warning.is_empty(), "{ap_3os:?}");

    // 2os Necro Wand ("White" runeword base) stays tradeable!
    let white_wand = parse_tooltip(
        &d,
        "",
        "본 원드\n한손 피해: 3 - 7\n요구 레벨: 18\n+3 뼈 창 (강령술사 전용)\n홈 있음 (2)",
    );
    let ap_wand = appraise_item(&white_wand, &d.game);
    assert_eq!(ap_wand.code, "tradeable", "2os White wand must remain tradeable: {}", ap_wand.summary);

    // 4. Frequency-0 pre-expansion affixes must be excluded: "Ruby" boots fire resist is 31~40, not 31~50.
    let ruby_boots = parse_tooltip(
        &d,
        "blue",
        "루비색 헤비 부츠\n방어력: 6\n요구 레벨: 13\n화염 저항 +36%",
    );
    assert_eq!(
        ranged(&item_key_rolls(&ruby_boots, &d.game)),
        vec![("fire_res".to_string(), 36.0, 31.0, 40.0)]
    );
}

#[test]
fn all_stats_items_annihilus_torch_and_void_parse_and_appraise() {
    let d = load_dict();

    // Exact user Annihilus OCR (no space in "모든능력치+15"):
    // label must normalize to "모든 능력치", and appraisal must show all 3 variable stats!
    let anni = d.parse(
        "어나이얼러스\n작은 부적\n소지품에 보관 시 보너스 획득\n요구 레벨: 70\n모든 기술 +1\n모든능력치+15\n모든 저항 +16\n경험치 획득량 +8%",
        None,
        None,
    );
    assert_eq!(anni.en, "Annihilus");
    assert!(
        anni.options.iter().any(|[l, v, u]| l == "모든 능력치" && v == "15" && u.is_empty()),
        "모든능력치+15 must normalize to ['모든 능력치', '15', '']: {:?}",
        anni.options
    );
    let rolls = item_key_rolls(&anni, &d.game);
    assert_eq!(
        ranged(&rolls),
        vec![
            ("@res".to_string(), 16.0, 10.0, 20.0),
            ("all_stats".to_string(), 15.0, 10.0, 20.0),
            ("item_addexperience".to_string(), 8.0, 5.0, 10.0),
        ]
    );
    let ap = appraise_item(&anni, &d.game);
    let stat_row = ap
        .stats
        .iter()
        .find(|s| s.key == "all_stats")
        .expect("Annihilus appraisal must include all_stats");
    assert_eq!(stat_row.label, "모든 능력치");
    assert_eq!(stat_row.pct, Some(50), "{stat_row:?}");
    assert_eq!(stat_row.impact, "핵심 가격 옵션", "{stat_row:?}");

    // Hellfire Torch: both all_stats (10~20) and @res (10~20) must be graded.
    let torch = d.parse(
        "지옥불 횃불\n큰 부적\n요구 레벨: 75\n원소술사 기술 레벨 +3\n모든 능력치 +18\n모든 저항 +19",
        None,
        None,
    );
    assert_eq!(torch.en, "Hellfire Torch");
    let t_rolls = ranged(&item_key_rolls(&torch, &d.game));
    assert!(t_rolls.contains(&("all_stats".to_string(), 18.0, 10.0, 20.0)), "{t_rolls:?}");
    assert!(t_rolls.contains(&("@res".to_string(), 19.0, 10.0, 20.0)), "{t_rolls:?}");

    // Azurewrath (+5~10 all attributes) & Void (+8~12 all attributes)
    let azure = d.parse("푸른 서슬\n페이즈 블레이드\n요구 레벨: 85\n모든 능력치 +9", None, None);
    assert!(ranged(&item_key_rolls(&azure, &d.game)).contains(&("all_stats".to_string(), 9.0, 5.0, 10.0)));
    let void_rw = d.parse("공허\n크리스탈 소드\n'주울암풀이스트'\n모든 능력치 +11", None, None);
    assert!(ranged(&item_key_rolls(&void_rw, &d.game)).contains(&("all_stats".to_string(), 11.0, 8.0, 12.0)));

    // English Traderie / tooltip key
    assert_eq!(option_key("+15 to All Attributes"), "all_stats");
}

#[test]
fn v212_runeword_aliases_affix_names_and_high_value_names() {
    let d = load_dict();
    let k = |s: &str| s.to_string();

    // Dream: d2data's `item_fastergethitrate` is FHR, graded and labelled like every other FHR roll.
    let dream = d.parse(
        "꿈\n본 비저\n방어력: 400\n요구 레벨: 65\n모든 저항 +15\n타격 회복 속도 +25%\n마법 아이템 발견 확률 20% 증가",
        None,
        None,
    );
    assert_eq!(dream.en, "Dream", "{dream:?}");
    let rolls = item_key_rolls(&dream, &d.game);
    let fhr = rolls.iter().find(|r| r.key == "fhr").unwrap_or_else(|| panic!("{rolls:?}"));
    assert_eq!((fhr.value, fhr.low, fhr.high, fhr.label.as_str()), (25.0, Some(20.0), Some(30.0), "패힛"));
    assert!(rolls.iter().all(|r| r.key != "item_fastergethitrate"), "{rolls:?}");

    // Obsession: `manarecoverybonus` is "마나 재생" (mana_regen).
    let obsession = d.parse(
        "집착\n엘더 스태프\n양손 피해: 80 - 93\n요구 레벨: 69\n모든 기술 +4\n시전 속도 +65%\n타격 회복 속도 +60%\n최대 생명력 20% 증가\n모든 저항 +65\n마나 재생 25%",
        None,
        None,
    );
    assert_eq!(obsession.en, "Obsession", "{obsession:?}");
    let rolls = item_key_rolls(&obsession, &d.game);
    let regen = rolls.iter().find(|r| r.key == "mana_regen").unwrap_or_else(|| panic!("{rolls:?}"));
    assert_eq!((regen.value, regen.low, regen.high, regen.label.as_str()), (25.0, Some(15.0), Some(30.0), "마나 재생"));
    assert!(rolls.iter().all(|r| r.key != "manarecoverybonus"), "{rolls:?}");

    // Gheed's Fortune: vendor-price roll keyed and labelled cleanly.
    let gheed = d.parse(
        "기드의 행운\n거대 부적\n요구 레벨: 62\n괴물에게서 얻는 금화 120% 증가\n상점 물품 가격 12% 하락\n마법 아이템 발견 확률 30% 증가",
        None,
        None,
    );
    assert_eq!(gheed.en, "Gheed's Fortune", "{gheed:?}");
    let rolls = item_key_rolls(&gheed, &d.game);
    let vp = rolls.iter().find(|r| r.key == "item_reducedprices").unwrap_or_else(|| panic!("{rolls:?}"));
    assert_eq!((vp.value, vp.low, vp.high, vp.label.as_str()), (12.0, Some(10.0), Some(15.0), "상점 할인"));
    assert_eq!(option_key("경험치 획득량"), "item_addexperience");
    assert_eq!(option_key("+5% to Experience Gained"), "item_addexperience");
    assert_eq!(option_key("Reduces all Vendor Prices 12%"), "item_reducedprices");

    // Magic suffix "of the Colossus" (d2data key "of the Colosuss"): +41~60 life on a belt.
    let belt = parse_tooltip(&d, "blue", "거수의 배틀 벨트\n방어력: 50\n요구 레벨: 50\n생명력 +55");
    assert_eq!(ranged(&item_key_rolls(&belt, &d.game)), vec![(k("life"), 55.0, 41.0, 60.0)]);
    // Every magic prefix/suffix in the roll table pairs with a dictionary affix name.
    let names: std::collections::BTreeSet<(String, String)> = d
        .game
        .raw
        .layers
        .values()
        .flat_map(|l| l.affixes.iter())
        .flat_map(|(t, es)| es.iter().map(move |e| (t.trim_start_matches("magic").to_string(), e.1.clone())))
        .collect();
    let orphans: Vec<_> = d
        .game
        .raw
        .rolls
        .affixes
        .iter()
        .filter(|a| a.0 != "auto" && !names.contains(&(a.0.clone(), a.1.clone())))
        .map(|a| a.1.clone())
        .collect();
    assert!(orphans.is_empty(), "roll-table affixes without a dictionary name: {orphans:?}");

    // Astreon's Iron Ward is matched by its real (apostrophe) name.
    let ward = Item {
        ko: "아스트레온의 무쇠 호신부".into(),
        en: "Astreon's Iron Ward".into(),
        kind: "unique".into(),
        confidence: "높음".into(),
        ..Item::default()
    };
    let ap = appraise_item(&ward, &d.game);
    assert!(ap.reasons.iter().any(|(t, _)| t == "고가 품목"), "{} {:?}", ap.summary, ap.reasons);
}
