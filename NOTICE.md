# Third-party notices — D2R Trade Scan v2.0 (Rust Native Edition)

OCR engine: PaddleOCR PP-OCRv5 Korean running on ONNX Runtime (CPU). No Windows OCR component is used or distributed.

- **PP-OCRv5 Mobile Detection & Korean Mobile Recognition ONNX**: Apache-2.0 — [PP-OCRv5_mobile_det_onnx](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx), [korean_PP-OCRv5_mobile_rec_onnx](https://huggingface.co/PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx).
- **ONNX Runtime** (`onnxruntime.dll`): MIT License — Microsoft Corporation.
- **Tauri v2 & Rust Crates** (`tauri`, `ort`, `image`, `fast_image_resize`, `serde`, `chrono`, `regex`, `fancy-regex`, `indexmap`, `url`, `sha2`, `libloading`): MIT / Apache-2.0 dual-licensed open-source dependencies (see `Cargo.toml` and `Cargo.lock`).
- **Windows Native System Components** (dynamically loaded from Windows OS, not bundled): `WebView2` runtime (with `WebView2Loader.dll`), `winhttp.dll` (TLS 1.3 HTTPS), and `winsqlite3.dll` (SQLite storage).
- **Game Data Attributions and Terms**: see [licenses/GAME-DATA-NOTICE.md](licenses/GAME-DATA-NOTICE.md) and [licenses/LICENSE-d2data.txt](licenses/LICENSE-d2data.txt).
- **Ported Third-Party Code (MIT)**: see [licenses/THIRD-PARTY-CODE.md](licenses/THIRD-PARTY-CODE.md).
