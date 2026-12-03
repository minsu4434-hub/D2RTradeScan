//! M2 Go/No-Go Parity Gate: Rust `d2r-ocr` vs Python V15 OCR on real D2R item screenshots!

use d2r_core::appraisal::appraise_item;
use d2r_core::model::Dictionary;
use d2r_data::DataBundle;
use d2r_ocr::{PaddleOcrV5, load_rgb_image, recognize_image};
use std::path::PathBuf;
use std::time::Instant;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn m2_real_d2r_screenshots_parity_gate() {
    let root = workspace_root();
    let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
    let dict = Dictionary::from_bundle(&bundle);
    let t0 = Instant::now();
    let ocr = PaddleOcrV5::load(
        root.join("models").join("ppocr"),
        root.join("models").join("onnxruntime.dll"),
    )
    .expect("load PP-OCRv5 ONNX from memory with explicit DLL");
    eprintln!("[M2] PaddleOcrV5 loaded in {:?}", t0.elapsed());

    let cases: &[(&str, &str, &str, &str, &str, usize)] = &[
        // (path, expected_kind, expected_ko_contains, expected_en_contains, expected_base_contains, min_options)
        (
            r"C:\Users\minsu\.gemini\antigravity\brain\002e6e11-c45b-47d7-9321-8a9274e1b7a7\.user_uploaded\media_1796167844661_7a206fad.jpg",
            "runeword",
            "슬픔",
            "Grief",
            "버서커 액스",
            12,
        ),
        (
            r"C:\Users\minsu\.gemini\antigravity\brain\002e6e11-c45b-47d7-9321-8a9274e1b7a7\.user_uploaded\media_1796173985355_bf98e01c.png",
            "rare",
            "관모",
            "",
            "써클릿",
            7,
        ),
        (
            r"C:\Users\minsu\Documents\HermesTech\jobs\1577305039276478636\_user2p-s7sog1ze\evidence\samples\01-ko-enigma.png",
            "runeword",
            "수수께끼",
            "Enigma",
            "",
            5,
        ),
        (
            r"C:\Users\minsu\Documents\HermesTech\jobs\1577305039276478636\_user2p-s7sog1ze\evidence\samples\02-en-shako.png",
            "unique",
            "할리퀸 관모",
            "Harlequin Crest",
            "",
            4,
        ),
        (
            r"C:\Users\minsu\Documents\HermesTech\jobs\1577305039276478636\_user2p-s7sog1ze\evidence\samples\03-en-rune.png",
            "rune",
            "룬",
            "Rune",
            "",
            0,
        ),
    ];

    let mut tested = 0usize;
    for &(path, exp_kind, exp_ko, exp_en, exp_base, min_opts) in cases {
        let p = PathBuf::from(path);
        if !p.is_file() {
            continue;
        }
        tested += 1;
        let img = load_rgb_image(&p).expect("load rgb");
        let ts = Instant::now();
        let (item, info) = recognize_image(&img, &["ko", "en"], &dict, &ocr).expect("ocr ok");
        eprintln!(
            "[M2] {} ({:?}) -> kind={} ko='{}' en='{}' base='{}' opts={} conf={} info='{}'",
            p.file_name().unwrap().to_string_lossy(),
            ts.elapsed(),
            item.kind,
            item.ko,
            item.en,
            item.base,
            item.options.len(),
            item.confidence,
            info,
        );
        assert_eq!(item.kind, exp_kind, "kind mismatch on {path}\nraw:\n{}", item.raw);
        if !exp_ko.is_empty() {
            assert!(item.ko.contains(exp_ko), "ko '{}' missing '{}' on {path}", item.ko, exp_ko);
        }
        if !exp_en.is_empty() {
            assert!(item.en.contains(exp_en), "en '{}' missing '{}' on {path}", item.en, exp_en);
        }
        if !exp_base.is_empty() {
            assert!(item.base.contains(exp_base), "base '{}' missing '{}' on {path}", item.base, exp_base);
        }
        assert!(
            item.options.len() >= min_opts,
            "opts {} < {} on {path}\nopts={:?}",
            item.options.len(),
            min_opts,
            item.options
        );
        // Deep stat-value parity checks on key user D2R screenshots
        if path.ends_with("media_1796167844661_7a206fad.jpg") {
            assert_eq!(item.sockets, 5, "Grief must have 5 sockets");
            let has_opt = |label: &str, val: &str| {
                item.options.iter().any(|[l, v, _]| l.contains(label) && v == val)
            };
            assert!(has_opt("공격 속도", "34"), "Grief IAS 34 missing: {:?}", item.options);
            assert!(has_opt("피해", "375"), "Grief +375 damage missing: {:?}", item.options);
            assert!(has_opt("적의 독 저항", "-23"), "Grief -23% poison res missing: {:?}", item.options);
            let ap = appraise_item(&item, &dict.game);
            eprintln!("  -> Grief appraisal: code={} label='{}' summary='{}'", ap.code, ap.label, ap.summary);
        } else if path.ends_with("media_1796173985355_bf98e01c.png") {
            let has_opt = |label: &str, val: &str| {
                item.options.iter().any(|[l, v, _]| l.contains(label) && v == val)
            };
            assert!(has_opt("달리기", "20"), "Circlet 20 FRW missing: {:?}", item.options);
            assert!(has_opt("시전 속도", "20"), "Circlet 20 FCR missing: {:?}", item.options);
            assert!(has_opt("힘", "20"), "Circlet 20 Str missing: {:?}", item.options);
            assert!(has_opt("마나", "72"), "Circlet 72 Mana missing: {:?}", item.options);
            assert!(has_opt("모든 저항", "18"), "Circlet 18 All Res missing: {:?}", item.options);
            let ap = appraise_item(&item, &dict.game);
            eprintln!("  -> Circlet appraisal: code={} label='{}' summary='{}'", ap.code, ap.label, ap.summary);
            assert!(
                ap.reasons.iter().any(|(tag, t)| tag == "소켓" || t.contains("0홈")) && ap.short_warning.contains("0홈"),
                "Circlet socket note missing: {:?}", ap
            );
        }
    }
    assert!(tested >= 4, "expected at least 4 real D2R screenshots on host");
}

#[test]
fn m2_korean_space_path_loading() {
    let root = workspace_root();
    let tmp = std::env::temp_dir().join("D2R 한글 경로 테스트 (OCR)");
    let _ = std::fs::remove_dir_all(&tmp);
    let model_dir = tmp.join("모델 폴더");
    std::fs::create_dir_all(&model_dir).unwrap();
    for f in ["det.onnx", "rec.onnx", "rec_charset.json"] {
        std::fs::copy(root.join("models").join("ppocr").join(f), model_dir.join(f)).unwrap();
    }
    let dll_dst = tmp.join("onnxruntime.dll");
    std::fs::copy(root.join("models").join("onnxruntime.dll"), &dll_dst).unwrap();

    let ocr = PaddleOcrV5::load(&model_dir, &dll_dst).expect("Korean+space path load must succeed");
    assert!(!ocr.label.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}
