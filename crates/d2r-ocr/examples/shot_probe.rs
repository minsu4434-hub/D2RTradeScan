//! Run the app's OCR + appraisal on screenshot files and print what it saw.
//! Usage: cargo run -p d2r-ocr --example shot_probe -- <image>...

use d2r_core::appraisal::appraise_item;
use d2r_core::model::Dictionary;
use d2r_core::pricing::item_key_rolls;
use d2r_data::DataBundle;
use d2r_ocr::{PaddleOcrV5, load_rgb_image, recognize_image};
use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let bundle = DataBundle::load_from_dir(root.join("data")).expect("load data");
    let dict = Dictionary::from_bundle(&bundle);
    let ocr = PaddleOcrV5::load(
        root.join("models").join("ppocr"),
        root.join("models").join("onnxruntime.dll"),
    )
    .expect("load ocr");
    for path in std::env::args().skip(1) {
        let p = PathBuf::from(&path);
        let img = load_rgb_image(&p).expect("load image");
        let (item, info) = recognize_image(&img, &["ko", "en"], &dict, &ocr).expect("ocr");
        println!(
            "################ {} | kind={} ko='{}' en='{}' base='{}' conf={} info='{}'",
            p.file_name().unwrap().to_string_lossy(),
            item.kind,
            item.ko,
            item.en,
            item.base,
            item.confidence,
            info
        );
        println!("raw: {:?}", item.raw);
        for o in &item.options {
            println!("  opt {:?}", o);
        }
        for r in item_key_rolls(&item, &dict.game) {
            println!("  roll {} '{}' = {} [{:?}~{:?}]", r.key, r.label, r.value, r.low, r.high);
        }
        let ap = appraise_item(&item, &dict.game);
        println!("  => code={} label='{}' summary='{}'", ap.code, ap.label, ap.summary);
        if !ap.short_warning.is_empty() {
            println!("  warn: {}", ap.short_warning);
        }
        for (t, r) in &ap.reasons {
            println!("  [{t}] {r}");
        }
    }
}
