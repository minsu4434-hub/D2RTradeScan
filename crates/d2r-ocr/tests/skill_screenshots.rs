//! Real tooltip with class skill lines (user screenshot, Cerebus' Bite): a skill-tree bonus
//! ("변신 기술 +2 (드루이드 전용)", OCR reads the bracket as "[") and a single-skill bonus
//! ("+2 흉포한 격노 (드루이드 전용)") must both be graded against their d2data ranges.

use d2r_core::model::Dictionary;
use d2r_core::pricing::item_key_rolls;
use d2r_data::DataBundle;
use d2r_ocr::{PaddleOcrV5, load_rgb_image, recognize_image};
use std::path::PathBuf;

#[test]
fn cerebus_bite_skill_lines_are_graded() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
    let dict = Dictionary::from_bundle(&bundle);
    let ocr = PaddleOcrV5::load(root.join("models").join("ppocr"), root.join("models").join("onnxruntime.dll"))
        .expect("load PP-OCRv5");
    let img = load_rgb_image(root.join("golden").join("screenshots").join("user").join("cerebus_bite.png"))
        .expect("load screenshot");
    let (item, _) = recognize_image(&img, &["ko", "en"], &dict, &ocr).expect("ocr");
    assert_eq!((item.kind.as_str(), item.en.as_str()), ("unique", "Cerebus' Bite"), "{}", item.raw);
    let mut got: Vec<(String, f64, Option<f64>, Option<f64>)> =
        item_key_rolls(&item, &dict.game).into_iter().map(|r| (r.key, r.value, r.low, r.high)).collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    let want = [
        ("edef", 135.0, 130.0, 140.0),
        ("item_tohit_percent", 117.0, 60.0, 120.0),
        ("lifedrainmindam", 7.0, 7.0, 10.0),
        ("skill:Feral Rage", 2.0, 1.0, 2.0),
        ("skill_dru_shape", 2.0, 2.0, 4.0),
    ];
    let want: Vec<(String, f64, Option<f64>, Option<f64>)> =
        want.iter().map(|&(k, v, lo, hi)| (k.to_string(), v, Some(lo), Some(hi))).collect();
    assert_eq!(got, want, "raw:\n{}", item.raw);
}

/// Magic "고래의 장인의 풀 플레이트 메일" (user screenshot): OCR drops the "요" of "필요 힘: 80"
/// ("필힘:80"), which must stay a requirement, not a +80 Strength roll; and a normal-tier
/// body armor base must still be appraised as body armor.
#[test]
fn magic_full_plate_requirement_is_not_a_roll() {
    use d2r_core::appraisal::appraise_item;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
    let dict = Dictionary::from_bundle(&bundle);
    let ocr = PaddleOcrV5::load(root.join("models").join("ppocr"), root.join("models").join("onnxruntime.dll"))
        .expect("load PP-OCRv5");
    let img = load_rgb_image(root.join("golden").join("screenshots").join("user").join("whale_artisan_fpm.png"))
        .expect("load screenshot");
    let (item, _) = recognize_image(&img, &["ko", "en"], &dict, &ocr).expect("ocr");
    assert_eq!(item.kind, "magic", "{}", item.raw);
    let mut keys: Vec<(String, f64)> =
        item_key_rolls(&item, &dict.game).into_iter().map(|r| (r.key, r.value)).collect();
    keys.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(keys, vec![("life".to_string(), 93.0), ("sockets".to_string(), 3.0)], "raw:\n{}", item.raw);
    let ap = appraise_item(&item, &dict.game);
    assert!(ap.slot_label.starts_with("매직 갑옷"), "{}", ap.slot_label);
    assert!(ap.slot_label.contains("2줄"), "{}", ap.slot_label);
}
