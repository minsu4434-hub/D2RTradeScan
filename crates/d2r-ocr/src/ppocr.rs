//! PaddleOCR PP-OCRv5 Korean mobile det + rec ONNX engine using `ort` (`load-dynamic` + `commit_from_memory`).
//! Explicitly loads `onnxruntime.dll` from an absolute path to prevent Windows 11 System32 DLL collisions,
//! and loads `.onnx` models from memory so Korean / space folder paths always work cleanly.

use crate::preprocess::{crop_rgb, resize_rgb};
use image::RgbImage;
use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum OcrError {
    #[error("I/O error reading {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("ONNX Runtime error: {0}")]
    Ort(String),
    #[error("Charset parse error: {0}")]
    Charset(String),
}

pub type Result<T> = std::result::Result<T, OcrError>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub box_rect: BoxRect,
    pub confidence: f32,
}

static ORT_ENV: OnceLock<std::result::Result<Environment, String>> = OnceLock::new();

/// File name of the dynamically loaded ONNX Runtime library for the current platform.
#[cfg(windows)]
pub const ORT_LIB_NAME: &str = "onnxruntime.dll";
/// File name of the dynamically loaded ONNX Runtime library for the current platform.
/// On Android it ships in the APK's `lib/arm64-v8a/` and is resolved by soname via `dlopen`.
#[cfg(not(windows))]
pub const ORT_LIB_NAME: &str = "libonnxruntime.so";

/// Loads ONNX Runtime from `dll_path`. Absolute/relative paths are canonicalized; a bare file name
/// that does not exist on disk (Android: `libonnxruntime.so`) is passed to the loader as-is.
pub fn init_ort_from_dll(dll_path: impl AsRef<Path>) -> Result<Environment> {
    let p = dll_path.as_ref().to_path_buf();
    let res = ORT_ENV.get_or_init(|| {
        let abs = std::fs::canonicalize(&p).unwrap_or(p);
        ort::init_from(&abs)
            .map_err(|e| format!("failed to load ORT DLL {}: {e}", abs.display()))?
            .build()
            .map_err(|e| format!("failed to build ORT Environment: {e}"))
    });
    match res {
        Ok(env) => Ok(env.clone()),
        Err(msg) => Err(OcrError::Ort(msg.clone())),
    }
}

pub struct PaddleOcrV5 {
    pub label: &'static str,
    _env: Environment,
    det: Mutex<Session>,
    rec: Mutex<Session>,
    det_input_name: String,
    rec_input_name: String,
    charset: Vec<String>,
}

impl PaddleOcrV5 {
    /// Load PP-OCRv5 det/rec models from `models_root/ppocr` using `dll_path` (`onnxruntime.dll`).
    pub fn load(models_dir: impl AsRef<Path>, ort_dll_path: impl AsRef<Path>) -> Result<Self> {
        let env = init_ort_from_dll(ort_dll_path)?;
        let dir = models_dir.as_ref();
        let det_bytes = std::fs::read(dir.join("det.onnx")).map_err(|source| OcrError::Io {
            path: dir.join("det.onnx").display().to_string(),
            source,
        })?;
        let rec_bytes = std::fs::read(dir.join("rec.onnx")).map_err(|source| OcrError::Io {
            path: dir.join("rec.onnx").display().to_string(),
            source,
        })?;

        let det = Session::builder(&env)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_intra_threads(6)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_inter_threads(1)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_intra_op_spinning(false)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .commit_from_memory(&det_bytes)
            .map_err(|e| OcrError::Ort(format!("det.onnx load failed: {e}")))?;

        let rec = Session::builder(&env)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_intra_threads(6)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_inter_threads(1)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .with_intra_op_spinning(false)
            .map_err(|e| OcrError::Ort(e.to_string()))?
            .commit_from_memory(&rec_bytes)
            .map_err(|e| OcrError::Ort(format!("rec.onnx load failed: {e}")))?;

        let det_input_name = det
            .inputs()
            .first()
            .map(|i| i.name().to_string())
            .unwrap_or_else(|| "x".to_string());
        let rec_input_name = rec
            .inputs()
            .first()
            .map(|i| i.name().to_string())
            .unwrap_or_else(|| "x".to_string());

        let charset_path = dir.join("rec_charset.json");
        let charset: Vec<String> = if charset_path.is_file() {
            let txt = std::fs::read_to_string(&charset_path).map_err(|source| OcrError::Io {
                path: charset_path.display().to_string(),
                source,
            })?;
            serde_json::from_str(&txt).map_err(|e| OcrError::Charset(e.to_string()))?
        } else {
            return Err(OcrError::Charset(format!(
                "rec_charset.json not found in {}",
                dir.display()
            )));
        };

        Ok(Self {
            label: "PaddleOCR PP-OCRv5 Korean / ONNX CPU (Rust)",
            _env: env,
            det: Mutex::new(det),
            rec: Mutex::new(rec),
            det_input_name,
            rec_input_name,
            charset,
        })
    }

    pub fn detect(&self, rgb: &RgbImage) -> Result<Vec<(f64, f64, f64, f64)>> {
        let raw_boxes = self.detect_raw_boxes(rgb)?;
        Ok(merge_row_boxes(raw_boxes, rgb.width(), rgb.height()))
    }

    pub fn detect_with_splits(
        &self,
        rgb: &RgbImage,
    ) -> Result<(Vec<(f64, f64, f64, f64)>, Vec<(f64, f64, f64, f64)>)> {
        let raw_boxes = self.detect_raw_boxes(rgb)?;
        Ok(merge_row_boxes_with_splits(raw_boxes, rgb.width(), rgb.height()))
    }

    fn detect_raw_boxes(&self, rgb: &RgbImage) -> Result<Vec<(f64, f64, f64, f64)>> {
        let (w, h) = (rgb.width(), rgb.height());
        let scale = 1.0f64.min(1280.0 / (h.max(w) as f64));
        let dh = (((h as f64) * scale / 32.0).round_ties_even() as i32 * 32).max(32) as u32;
        let dw = (((w as f64) * scale / 32.0).round_ties_even() as i32 * 32).max(32) as u32;
        let resized = resize_rgb(rgb, dw, dh, false);

        // BGR channel order + ImageNet normalization -> NCHW [1, 3, dh, dw]
        let hw = (dh as usize) * (dw as usize);
        let mut input = vec![0.0f32; 3 * hw];
        let raw = resized.as_raw();
        let mean = [0.485f32, 0.456f32, 0.406f32];
        let std = [0.229f32, 0.224f32, 0.225f32];
        for i in 0..hw {
            let r = raw[i * 3] as f32 / 255.0;
            let g = raw[i * 3 + 1] as f32 / 255.0;
            let b = raw[i * 3 + 2] as f32 / 255.0;
            // Python `bgr = rgb[:, :, ::-1]`; channel 0 = B, 1 = G, 2 = R
            input[i] = (b - mean[0]) / std[0];
            input[hw + i] = (g - mean[1]) / std[1];
            input[2 * hw + i] = (r - mean[2]) / std[2];
        }

        let tensor = Tensor::from_array(([1usize, 3, dh as usize, dw as usize], input))
            .map_err(|e| OcrError::Ort(e.to_string()))?;
        let (ph, pw, prob_vec): (usize, usize, Vec<f32>) = {
            let mut det = self.det.lock().unwrap();
            let outputs = det
                .run(ort::inputs![self.det_input_name.as_str() => tensor])
                .map_err(|e| OcrError::Ort(format!("det run failed: {e}")))?;
            let (shape, slice) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| OcrError::Ort(e.to_string()))?;
            let ph = shape[shape.len() - 2] as usize;
            let pw = shape[shape.len() - 1] as usize;
            (ph, pw, slice[..ph * pw].to_vec())
        };

        // Connected components on (prob > 0.3), matching DBNet box filter + unclip(1.5)
        let mut visited = vec![false; ph * pw];
        let mut raw_boxes: Vec<(f64, f64, f64, f64)> = Vec::new();
        let mut queue: VecDeque<(usize, usize)> = VecDeque::new();

        for y in 0..ph {
            for x in 0..pw {
                let idx = y * pw + x;
                if visited[idx] || prob_vec[idx] <= 0.3 {
                    continue;
                }
                visited[idx] = true;
                queue.clear();
                queue.push_back((x, y));
                let (mut min_x, mut max_x, mut min_y, mut max_y) = (x, x, y, y);
                let mut sum_prob = 0.0f64;
                let mut count = 0usize;

                while let Some((cx, cy)) = queue.pop_front() {
                    min_x = min_x.min(cx);
                    max_x = max_x.max(cx);
                    min_y = min_y.min(cy);
                    max_y = max_y.max(cy);
                    sum_prob += prob_vec[cy * pw + cx] as f64;
                    count += 1;

                    let y_lo = cy.saturating_sub(1);
                    let y_hi = (cy + 1).min(ph - 1);
                    let x_lo = cx.saturating_sub(1);
                    let x_hi = (cx + 1).min(pw - 1);
                    for ny in y_lo..=y_hi {
                        for nx in x_lo..=x_hi {
                            let nidx = ny * pw + nx;
                            if !visited[nidx] && prob_vec[nidx] > 0.3 {
                                visited[nidx] = true;
                                queue.push_back((nx, ny));
                            }
                        }
                    }
                }

                let bw = (max_x - min_x + 1) as f64;
                let bh = (max_y - min_y + 1) as f64;
                if bw.min(bh) < 2.0 {
                    continue;
                }
                // Mean probability inside bounding box (matching cv2.mean(prob[top:bottom, left:right]))
                let mut box_sum = 0.0f64;
                for yy in min_y..=max_y {
                    for xx in min_x..=max_x {
                        box_sum += prob_vec[yy * pw + xx] as f64;
                    }
                }
                let box_mean = box_sum / (bw * bh);
                let comp_mean = sum_prob / (count.max(1) as f64);
                if box_mean.max(comp_mean) < 0.45 {
                    continue;
                }

                // Unclip rectangle outward by d = 1.5 * area / perimeter
                let area = bw * bh;
                let perim = 2.0 * (bw + bh);
                if perim <= 0.0 {
                    continue;
                }
                let d = 1.5 * area / perim;
                let d_y = d.min(0.32 * bh);
                let ux0 = (min_x as f64 - d) * (w as f64 / pw as f64);
                let uy0 = (min_y as f64 - d_y) * (h as f64 / ph as f64);
                let ux1 = (max_x as f64 + 1.0 + d) * (w as f64 / pw as f64);
                let uy1 = (max_y as f64 + 1.0 + d_y) * (h as f64 / ph as f64);
                let x0 = ux0.clamp(0.0, (w - 1) as f64);
                let y0 = uy0.clamp(0.0, (h - 1) as f64);
                let x1 = ux1.clamp(0.0, (w - 1) as f64);
                let y1 = uy1.clamp(0.0, (h - 1) as f64);
                if (x1 - x0).min(y1 - y0) < 5.0 {
                    continue;
                }
                raw_boxes.push((x0, y0, x1, y1));
                if raw_boxes.len() >= 1000 {
                    break;
                }
            }
        }

        Ok(raw_boxes)
    }

    pub fn read_crops(&self, crops: &[RgbImage]) -> Result<Vec<(String, f32)>> {
        if crops.is_empty() {
            return Ok(Vec::new());
        }
        let mut results = vec![(String::new(), 0.0f32); crops.len()];
        let widths: Vec<usize> = crops
            .iter()
            .map(|im| {
                let ratio = (48.0 * im.width() as f64 / im.height().max(1) as f64).ceil() as usize;
                ratio.clamp(8, 3200)
            })
            .collect();
        let mut order: Vec<usize> = (0..crops.len()).collect();
        order.sort_by_key(|&i| widths[i]);

        for chunk in order.chunks(6) {
            let max_w = widths[*chunk.last().unwrap()];
            let batch_w = (((max_w + 7) / 8) * 8).max(320);
            let bs = chunk.len();
            let hw = 48 * batch_w;
            let mut x = vec![0.0f32; bs * 3 * hw];

            for (n, &i) in chunk.iter().enumerate() {
                let w_i = widths[i];
                let resized = resize_rgb(&crops[i], w_i as u32, 48, false);
                let raw = resized.as_raw();
                let base = n * 3 * hw;
                for yy in 0..48usize {
                    for xx in 0..w_i {
                        let s_idx = (yy * w_i + xx) * 3;
                        let r = raw[s_idx] as f32;
                        let g = raw[s_idx + 1] as f32;
                        let b = raw[s_idx + 2] as f32;
                        let dst = yy * batch_w + xx;
                        // BGR channel order matching Python adapter
                        x[base + dst] = (b / 255.0 - 0.5) * 2.0;
                        x[base + hw + dst] = (g / 255.0 - 0.5) * 2.0;
                        x[base + 2 * hw + dst] = (r / 255.0 - 0.5) * 2.0;
                    }
                }
            }

            let tensor = Tensor::from_array(([bs, 3, 48, batch_w], x))
                .map_err(|e| OcrError::Ort(e.to_string()))?;
            let (seq_len, num_classes, logits_vec): (usize, usize, Vec<f32>) = {
                let mut rec = self.rec.lock().unwrap();
                let outputs = rec
                    .run(ort::inputs![self.rec_input_name.as_str() => tensor])
                    .map_err(|e| OcrError::Ort(format!("rec run failed: {e}")))?;
                let (shape, slice) = outputs[0]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| OcrError::Ort(e.to_string()))?;
                (shape[1] as usize, shape[2] as usize, slice.to_vec())
            };

            for (n, &i) in chunk.iter().enumerate() {
                let row_base = n * seq_len * num_classes;
                let mut text = String::new();
                let mut conf_sum = 0.0f32;
                let mut conf_cnt = 0usize;
                let mut prev_id = 0usize;
                for t in 0..seq_len {
                    let step = &logits_vec[row_base + t * num_classes..row_base + (t + 1) * num_classes];
                    let mut best_id = 0usize;
                    let mut best_val = f32::NEG_INFINITY;
                    for (c, &v) in step.iter().enumerate() {
                        if v > best_val {
                            best_val = v;
                            best_id = c;
                        }
                    }
                    if best_id != 0 && best_id != prev_id {
                        if let Some(ch) = self.charset.get(best_id) {
                            text.push_str(ch);
                        }
                        conf_sum += best_val;
                        conf_cnt += 1;
                    }
                    prev_id = best_id;
                }
                if conf_cnt > 0 {
                    results[i] = (text.trim().to_string(), conf_sum / conf_cnt as f32);
                }
            }
        }
        Ok(results)
    }

    pub fn scan(&self, rgb: &RgbImage, single: bool) -> Result<Vec<OcrLine>> {
        if single {
            let res = self.read_crops(std::slice::from_ref(rgb))?;
            if let Some((text, conf)) = res.into_iter().next() {
                if !text.is_empty() && conf >= 0.45 {
                    return Ok(vec![OcrLine {
                        text,
                        box_rect: BoxRect {
                            x: 0.0,
                            y: 0.0,
                            width: rgb.width() as f64,
                            height: rgb.height() as f64,
                        },
                        confidence: conf,
                    }]);
                }
            }
            return Ok(Vec::new());
        }

        let boxes = self.detect(rgb)?;
        self.scan_boxes(rgb, boxes)
    }

    pub fn scan_with_top_splits(
        &self,
        rgb: &RgbImage,
    ) -> Result<(Vec<OcrLine>, Vec<(f64, f64, f64, f64)>)> {
        let (boxes, top_splits) = self.detect_with_splits(rgb)?;
        let lines = self.scan_boxes(rgb, boxes)?;
        Ok((lines, top_splits))
    }

    pub fn scan_boxes(
        &self,
        rgb: &RgbImage,
        boxes: Vec<(f64, f64, f64, f64)>,
    ) -> Result<Vec<OcrLine>> {
        if boxes.is_empty() {
            return Ok(Vec::new());
        }
        let crops: Vec<RgbImage> = boxes
            .iter()
            .map(|&(x0, y0, x1, y1)| {
                crop_rgb(
                    rgb,
                    x0.floor().max(0.0) as u32,
                    y0.floor().max(0.0) as u32,
                    x1.ceil().max(1.0) as u32,
                    y1.ceil().max(1.0) as u32,
                )
            })
            .collect();
        let reads = self.read_crops(&crops)?;
        let mut out = Vec::new();
        for ((x0, y0, x1, y1), (text, conf)) in boxes.into_iter().zip(reads.into_iter()) {
            if !text.is_empty() && conf >= 0.45 {
                out.push(OcrLine {
                    text,
                    box_rect: BoxRect {
                        x: x0,
                        y: y0,
                        width: (x1 - x0).max(1.0),
                        height: (y1 - y0).max(1.0),
                    },
                    confidence: conf,
                });
            }
        }
        Ok(out)
    }
}

fn cluster_row_boxes(
    row: &[(f64, f64, f64, f64)],
    rh: f64,
    gap_mult: f64,
    pad_x_mult: f64,
    pad_x_min: f64,
    img_w: u32,
    img_h: u32,
) -> Vec<(f64, f64, f64, f64)> {
    let mut clusters: Vec<Vec<(f64, f64, f64, f64)>> = vec![vec![row[0]]];
    for &b in row.iter().skip(1) {
        let prev = *clusters.last().unwrap().last().unwrap();
        if b.0 - prev.2 <= gap_mult * rh {
            clusters.last_mut().unwrap().push(b);
        } else {
            clusters.push(vec![b]);
        }
    }
    let mut out = Vec::with_capacity(clusters.len());
    for (idx, cl) in clusters.iter().enumerate() {
        let pad_x = pad_x_min.max(pad_x_mult * rh);
        let pad_y = 1.0f64.max(0.08 * rh);
        let left_lim = if idx > 0 {
            (clusters[idx - 1].last().unwrap().2 + cl[0].0) / 2.0
        } else {
            0.0
        };
        let right_lim = if idx + 1 < clusters.len() {
            (cl.last().unwrap().2 + clusters[idx + 1][0].0) / 2.0
        } else {
            (img_w.saturating_sub(1)) as f64
        };
        let x0 = left_lim.max(cl.iter().map(|b| b.0).fold(f64::INFINITY, f64::min) - pad_x);
        let y0 = 0.0f64.max(cl.iter().map(|b| b.1).fold(f64::INFINITY, f64::min) - pad_y);
        let x1 = right_lim.min(cl.iter().map(|b| b.2).fold(f64::NEG_INFINITY, f64::max) + pad_x);
        let y1 = ((img_h.saturating_sub(1)) as f64)
            .min(cl.iter().map(|b| b.3).fold(f64::NEG_INFINITY, f64::max) + pad_y);
        out.push((x0, y0, x1, y1));
    }
    out
}

/// Exact port of `PaddleOCRv5.merge_row_quads`.
pub fn merge_row_boxes(
    boxes: Vec<(f64, f64, f64, f64)>,
    img_w: u32,
    img_h: u32,
) -> Vec<(f64, f64, f64, f64)> {
    merge_row_boxes_with_splits(boxes, img_w, img_h).0
}

/// Same as `merge_row_boxes`, plus optional tighter (`1.55×rh`) split sub-boxes for the top 4
/// rows whenever a `2.1×rh` merge absorbed a wider horizontal gap (e.g. adjacent stash header).
pub fn merge_row_boxes_with_splits(
    mut boxes: Vec<(f64, f64, f64, f64)>,
    img_w: u32,
    img_h: u32,
) -> (Vec<(f64, f64, f64, f64)>, Vec<(f64, f64, f64, f64)>) {
    if boxes.is_empty() {
        return (Vec::new(), Vec::new());
    }
    boxes.sort_by(|a, b| ((a.1 + a.3) / 2.0).total_cmp(&((b.1 + b.3) / 2.0)));
    let mut rows: Vec<Vec<(f64, f64, f64, f64)>> = Vec::new();

    for b in boxes {
        let cy = (b.1 + b.3) / 2.0;
        let bh = (b.3 - b.1).max(1.0);
        let bw = (b.2 - b.0).max(1.0);
        let mut best_idx: Option<usize> = None;
        let mut best_dist = f64::INFINITY;

        for (ridx, row) in rows.iter().enumerate() {
            let mut ys0: Vec<f64> = row.iter().map(|x| x.1).collect();
            let mut ys1: Vec<f64> = row.iter().map(|x| x.3).collect();
            ys0.sort_by(f64::total_cmp);
            ys1.sort_by(f64::total_cmp);
            let ry0 = ys0[ys0.len() / 2];
            let ry1 = ys1[ys1.len() / 2];
            let rcy = (ry0 + ry1) / 2.0;
            let rh = (ry1 - ry0).max(1.0);
            let min_h = bh.min(rh);
            let max_h = bh.max(rh);
            let overlap_y = b.3.min(ry1) - b.1.max(ry0);
            let stacked = row.iter().any(|x| {
                let ox = b.2.min(x.2) - b.0.max(x.0);
                ox >= 0.35 * bw.min((x.2 - x.0).max(1.0))
            });
            if stacked {
                continue;
            }
            let dist = (cy - rcy).abs();
            if dist <= 0.45 * max_h && overlap_y >= 0.25 * min_h && dist < best_dist {
                best_dist = dist;
                best_idx = Some(ridx);
            }
        }
        if let Some(idx) = best_idx {
            rows[idx].push(b);
        } else {
            rows.push(vec![b]);
        }
    }

    rows.sort_by(|a, b| {
        let ya = a.iter().map(|x| (x.1 + x.3) / 2.0).sum::<f64>() / a.len().max(1) as f64;
        let yb = b.iter().map(|x| (x.1 + x.3) / 2.0).sum::<f64>() / b.len().max(1) as f64;
        ya.total_cmp(&yb)
    });

    let mut merged: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut top_splits: Vec<(f64, f64, f64, f64)> = Vec::new();
    for (row_idx, mut row) in rows.into_iter().enumerate() {
        row.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut hs: Vec<f64> = row.iter().map(|b| (b.3 - b.1).max(1.0)).collect();
        hs.sort_by(f64::total_cmp);
        let rh = hs[hs.len() / 2];
        // Generous horizontal padding so D2R cross-circle glyphs (요/이) and trailing +2/+3
        // are never clipped at line boundaries, safely clamped by left_lim/right_lim.
        let wide = cluster_row_boxes(&row, rh, 2.1, 0.55, 4.0, img_w, img_h);
        if row_idx < 4 && row.len() >= 2 {
            for &gm in &[1.55, 0.25] {
                let tight = cluster_row_boxes(&row, rh, gm, 0.22, 2.0, img_w, img_h);
                if tight.len() > wide.len() {
                    for b in tight {
                        let dup = top_splits.iter().any(|&e| {
                            (e.0 - b.0).abs() < 2.0
                                && (e.1 - b.1).abs() < 2.0
                                && (e.2 - b.2).abs() < 2.0
                                && (e.3 - b.3).abs() < 2.0
                        });
                        if !dup {
                            top_splits.push(b);
                        }
                    }
                }
            }
        }
        merged.extend(wide);
    }

    merged.sort_by(|a, b| {
        ((a.1 + a.3) / 2.0)
            .total_cmp(&((b.1 + b.3) / 2.0))
            .then_with(|| ((a.0 + a.2) / 2.0).total_cmp(&((b.0 + b.2) / 2.0)))
    });
    (merged, top_splits)
}
