# 가져온 코드 고지 (Third-party code)

`crates/d2r-core/src/market.rs`는 아래 두 MIT 프로젝트의 Python 코드를 Rust로 옮겨 고친 것입니다.

- **가격 통계** (`percentile`, `price_stats`의 상한·신뢰도): [nickell-andrew/diabloItemEvaluator-codex @ eea39527](https://github.com/nickell-andrew/diabloItemEvaluator-codex/tree/eea3952786341fe3bb2928d18d2657143b248cbc) `src/d2r_companion/stats.py`, `valuation.py`.
- **물물교환 시세 계산** (`AnchorSolver`): [sun2002lsw/D2R-Traderie-Tracker-Appraiser @ ce5d7fe3](https://github.com/sun2002lsw/D2R-Traderie-Tracker-Appraiser/tree/ce5d7fe3ef458568c51a7d8b5fecbbaab272c3a1) `appraiser/anchor_layered.py`.

`crates/d2r-data/src/d2data_audit.rs`는 코드를 가져오지 않고 [blizzhackers/d2data](https://github.com/blizzhackers/d2data) (MIT, `LICENSE-d2data.txt`)의 JSON 표를 읽기만 합니다.

---

## diabloItemEvaluator-codex

MIT License

Copyright (c) 2026 Andrew Nickell

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

---

## D2R-Traderie-Tracker-Appraiser

MIT License

Copyright (c) 2025 sungwook Lee

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
