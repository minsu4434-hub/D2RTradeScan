//! Real RotW tooltip screenshots (Inven diablo2 board post 11601): Renewed sunder charms and
//! the six uber jewels, read end-to-end through OCR + appraisal. Each tooltip is cropped out of
//! the posted collage, then also read at half size, since PP-OCRv5 drops different D2R-font
//! digits at different scales.

use d2r_core::appraisal::appraise_item;
use d2r_core::model::Dictionary;
use d2r_core::pricing::item_key_rolls;
use d2r_data::DataBundle;
use d2r_ocr::preprocess::{crop_rgb, resize_rgb};
use d2r_ocr::{PaddleOcrV5, load_rgb_image, recognize_image};
use std::path::PathBuf;

struct Case {
    file: &'static str,
    rect: (u32, u32, u32, u32),
    en: &'static str,
    code: &'static str,
    rolls: &'static [(&'static str, f64)],
}

const SUNDERS: &str = "renewed_sunders.png";
const PAIR: &str = "renewed_heavens_pair.png";
const JEWELS: &str = "uber_jewels.jpg";

const CASES: &[Case] = &[
    Case {
        file: SUNDERS,
        rect: (0, 0, 715, 660),
        en: "Renewed Flame Rift",
        code: "self_use",
        rolls: &[("passive_fire_pierce", -7.0), ("all_stats", 4.0), ("mana", 66.0), ("magic_damage_reduction", 6.0), ("gf", 22.0)],
    },
    Case {
        file: SUNDERS,
        rect: (715, 0, 1420, 660),
        en: "Renewed Cold Rupture",
        code: "tradeable",
        rolls: &[("fhr", 20.0), ("passive_cold_pierce", -6.0), ("mana", 74.0), ("flat_dr", 5.0), ("mf", 19.0)],
    },
    Case {
        file: SUNDERS,
        rect: (1420, 0, 2103, 660),
        en: "Renewed Crack of the Heavens",
        code: "tradeable",
        rolls: &[("fhr", 24.0), ("passive_ltng_pierce", -9.0), ("mana", 72.0), ("flat_dr", 5.0), ("gf", 51.0)],
    },
    Case {
        file: SUNDERS,
        rect: (0, 665, 715, 1312),
        en: "Renewed Rotting Fissure",
        code: "self_use",
        rolls: &[("passive_pois_pierce", -6.0), ("all_stats", 5.0), ("mana", 45.0), ("magic_damage_reduction", 7.0), ("gf", 34.0)],
    },
    Case {
        file: SUNDERS,
        rect: (715, 665, 1415, 1312),
        en: "Renewed Bone Break",
        code: "self_use",
        rolls: &[("ed", 87.0), ("all_stats", 8.0), ("life", 17.0), ("flat_dr", 6.0), ("gf", 25.0)],
    },
    Case {
        file: SUNDERS,
        rect: (1415, 665, 2103, 1312),
        en: "Renewed Black Cleft",
        code: "tradeable",
        rolls: &[("frw", 7.0), ("passive_mag_pierce", -6.0), ("mana", 58.0), ("flat_dr", 9.0), ("mf", 19.0)],
    },
    Case {
        file: PAIR,
        rect: (690, 0, 1382, 686),
        en: "Renewed Crack of the Heavens",
        code: "tradeable",
        rolls: &[("passive_ltng_pierce", -8.0), ("all_stats", 4.0), ("life", 32.0), ("flat_dr", 7.0), ("gf", 51.0)],
    },
    Case {
        file: JEWELS,
        rect: (0, 0, 803, 648),
        en: "Defender's Fire",
        code: "tradeable",
        rolls: &[("passive_fire_mastery", 7.0), ("passive_fire_pierce", -9.0), ("item_addexperience", 4.0), ("gf", 39.0), ("mf", 34.0)],
    },
    Case {
        file: JEWELS,
        rect: (803, 0, 1809, 648),
        en: "Protector's Frost",
        code: "self_use",
        rolls: &[("passive_cold_pierce", -7.0), ("passive_cold_mastery", 5.0), ("item_addexperience", 3.0), ("gf", 30.0), ("mf", 31.0)],
    },
    Case {
        file: JEWELS,
        rect: (1809, 0, 2758, 648),
        en: "Guardian's Thunder",
        code: "self_use",
        rolls: &[("passive_ltng_mastery", 6.0), ("passive_ltng_pierce", -7.0), ("item_addexperience", 3.0), ("gf", 36.0), ("mf", 17.0)],
    },
    Case {
        file: JEWELS,
        rect: (0, 650, 862, 1300),
        en: "Defender's Bile",
        code: "tradeable",
        rolls: &[("passive_pois_mastery", 7.0), ("passive_pois_pierce", -7.0), ("item_addexperience", 3.0), ("gf", 48.0), ("mf", 32.0)],
    },
    Case {
        file: JEWELS,
        rect: (862, 650, 1697, 1300),
        en: "Protector's Stone",
        code: "tradeable",
        rolls: &[("ed", 46.0), ("passive_dmg_pierce", -5.0), ("item_addexperience", 3.0), ("gf", 36.0), ("mf", 28.0)],
    },
    Case {
        file: JEWELS,
        rect: (1697, 650, 2612, 1300),
        en: "Guardian's Light",
        code: "tradeable",
        rolls: &[("passive_mag_pierce", -7.0), ("passive_mag_mastery", 9.0), ("item_addexperience", 4.0), ("gf", 48.0), ("mf", 34.0)],
    },
];

#[test]
fn rotw_sunder_and_uber_jewel_screenshots() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let shots = root.join("golden").join("screenshots").join("inven_11601");
    let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
    let dict = Dictionary::from_bundle(&bundle);
    let ocr = PaddleOcrV5::load(root.join("models").join("ppocr"), root.join("models").join("onnxruntime.dll"))
        .expect("load PP-OCRv5");

    let mut failures: Vec<String> = Vec::new();
    for case in CASES {
        let sheet = load_rgb_image(shots.join(case.file)).expect("load screenshot");
        let (x0, y0, x1, y1) = case.rect;
        let full = crop_rgb(&sheet, x0, y0, x1, y1);
        let half = resize_rgb(&full, full.width() / 2, full.height() / 2, true);
        for (scale, img) in [("full", &full), ("half", &half)] {
            let (item, _) = recognize_image(img, &["ko", "en"], &dict, &ocr).expect("ocr");
            let ap = appraise_item(&item, &dict.game);
            let rolls = item_key_rolls(&item, &dict.game);
            let tag = format!("{} [{scale}]", case.en);
            if item.en != case.en {
                failures.push(format!("{tag}: identified as '{}'\nraw:\n{}", item.en, item.raw));
                continue;
            }
            if ap.code != case.code {
                failures.push(format!("{tag}: code {} ({}) want {}", ap.code, ap.summary, case.code));
            }
            for &(key, want) in case.rolls {
                match rolls.iter().find(|r| r.key == key) {
                    Some(r) if (r.value - want).abs() < 1e-9 => {}
                    Some(r) => failures.push(format!("{tag}: {key} = {} want {want}", r.value)),
                    None => failures.push(format!("{tag}: {key} missing\nraw:\n{}", item.raw)),
                }
            }
            if rolls.len() != case.rolls.len() {
                let keys: Vec<&str> = rolls.iter().map(|r| r.key.as_str()).collect();
                failures.push(format!("{tag}: rolls {keys:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}
