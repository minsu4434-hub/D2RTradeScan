//! Pure-Rust offline PP-OCRv5 Korean ONNX OCR pipeline for D2R Trade Scan.

pub mod ppocr;
pub mod preprocess;
pub mod rows;

pub use ppocr::{BoxRect, ORT_LIB_NAME, OcrError, OcrLine, PaddleOcrV5};
pub use preprocess::{ImageErr, decode_rgb_bytes, load_rgb_image};
pub use rows::{Reading, recognize_image};
