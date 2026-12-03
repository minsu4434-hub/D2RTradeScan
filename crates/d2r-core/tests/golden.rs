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
