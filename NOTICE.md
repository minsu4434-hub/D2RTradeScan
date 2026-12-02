# Third-party notices — D2R Trade Scan PaddleOCR Offline

OCR engine: PaddleOCR PP-OCRv5 Korean, ONNX Runtime CPU. No Windows OCR component is used or distributed.

- [PP-OCRv5 mobile detection](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx) and [PP-OCRv5 Korean mobile recognition](https://huggingface.co/PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx): Apache-2.0; the original model files, metadata, model cards and license are in `app/models/ppocr`.
- ONNX Runtime: MIT; see `onnxruntime/LICENSE` and `onnxruntime/ThirdPartyNotices.txt` in its original wheel. OpenCV: Apache-2.0 and other bundled notices in its wheel. FlatBuffers: Apache-2.0, `licenses/FlatBuffers-LICENSE.txt`. Remaining dependencies retain the notices in their original wheels.
- PySide6-Essentials and shiboken6 6.12.1: LGPL-3.0, dynamically loaded and replaceable; see `licenses/Qt-LGPL-3.0.txt` and `licenses/Qt-GPL-3.0.txt`. The app is distributed as Python source and imposes no restriction on replacing or debugging the LGPL libraries. Version-matched [PySide/shiboken source](https://download.qt.io/official_releases/QtForPython/pyside6/PySide6-6.12.1-src/) and [Qt source archives](https://download.qt.io/archive/qt/6.12/6.12.1/submodules/) include build materials and third-party notices.
- Pillow (HPND) and typing-extensions (PSF-2.0) ship as unmodified wheels with original copyright and license terms under `*.dist-info/licenses`.
- Game data attributions and terms: `app/GAME-DATA-NOTICE.md` and `app/LICENSE-d2data.txt`.
