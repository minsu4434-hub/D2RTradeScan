//! Optional integration tests for `d2r-ocr` (runs when local PP-OCRv5 models & ONNX Runtime DLL are present).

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
fn m2_korean_space_path_loading() {
    let root = workspace_root();
    let ppocr_src = root.join("models").join("ppocr");
    let dll_src = root.join("models").join("onnxruntime.dll");
    if !ppocr_src.join("det.onnx").is_file() || !dll_src.is_file() {
        eprintln!("[skip] models/ppocr or models/onnxruntime.dll not present");
        return;
    }

    let tmp = std::env::temp_dir().join("D2R 한글 경로 테스트 (OCR)");
    let _ = std::fs::remove_dir_all(&tmp);
    let model_dir = tmp.join("모델 폴더");
    std::fs::create_dir_all(&model_dir).unwrap();
    for f in ["det.onnx", "rec.onnx", "rec_charset.json"] {
        std::fs::copy(ppocr_src.join(f), model_dir.join(f)).unwrap();
    }
    let dll_dst = tmp.join("onnxruntime.dll");
    std::fs::copy(&dll_src, &dll_dst).unwrap();

    let ocr = PaddleOcrV5::load(&model_dir, &dll_dst).expect("Korean+space path load must succeed");
    assert!(!ocr.label.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn m2_optional_sample_screenshots_smoke() {
    let root = workspace_root();
    let ppocr_src = root.join("models").join("ppocr");
    let dll_src = root.join("models").join("onnxruntime.dll");
    let Ok(samples_dir) = std::env::var("D2R_OCR_SAMPLES_DIR") else {
        eprintln!("[skip] set D2R_OCR_SAMPLES_DIR to run local D2R screenshot OCR verification");
        return;
    };
    if !ppocr_src.join("det.onnx").is_file() || !dll_src.is_file() {
        eprintln!("[skip] models/ppocr or models/onnxruntime.dll not present");
        return;
    }

    let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
    let dict = Dictionary::from_bundle(&bundle);
    let ocr = PaddleOcrV5::load(&ppocr_src, &dll_src).expect("load PP-OCRv5");

    for entry in std::fs::read_dir(&samples_dir).expect("read D2R_OCR_SAMPLES_DIR") {
        let p = entry.expect("dir entry").path();
        if !p.is_file() {
            continue;
        }
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "webp") {
            continue;
        }
        let img = load_rgb_image(&p).expect("load rgb");
        let t0 = Instant::now();
        let (item, info) = recognize_image(&img, &["ko", "en"], &dict, &ocr).expect("ocr ok");
        eprintln!(
            "[OCR] {} ({:?}) -> kind={} ko='{}' en='{}' opts={} info='{}'",
            p.file_name().unwrap().to_string_lossy(),
            t0.elapsed(),
            item.kind,
            item.ko,
            item.en,
            item.options.len(),
            info
        );
    }
}
