"""Purely local PP-OCRv5 mobile det + Korean rec ONNX adapter (CPU)."""
from math import ceil

import cv2
import numpy as np
import onnxruntime as ort
import pyclipper
import yaml

from recognition import Box, Line, Word


class PaddleOCRv5:
    label = 'PaddleOCR PP-OCRv5 Korean / ONNX CPU'

    def __init__(self, root):
        data = root / 'models/ppocr'
        opts = ort.SessionOptions()
        opts.intra_op_num_threads = 6
        opts.inter_op_num_threads = 1
        opts.add_session_config_entry('session.intra_op.allow_spinning', '0')
        opts.log_severity_level = 3
        providers = ['CPUExecutionProvider']
        self.det = ort.InferenceSession((data / 'det.onnx').read_bytes(), opts, providers=providers)
        self.rec = ort.InferenceSession((data / 'rec.onnx').read_bytes(), opts, providers=providers)
        self.det_key = self.det.get_inputs()[0].name
        self.rec_key = self.rec.get_inputs()[0].name
        metadata = yaml.safe_load((data / 'rec.yml').read_bytes())
        self.charset = ('', *map(str, metadata['PostProcess']['character_dict']), ' ')
        if self.rec.get_outputs()[0].shape[-1] != len(self.charset):
            raise ValueError('PP-OCRv5 class count and charset differ')
        cv2.setNumThreads(1)

    def detect(self, bgr):
        h, w = bgr.shape[:2]
        scale = min(1., 1280 / max(h, w))
        dh, dw = (max(32, round(v * scale / 32) * 32) for v in (h, w))
        im = cv2.resize(bgr, (dw, dh)).astype(np.float32) / 255
        im -= np.array([.485,.456,.406], dtype=np.float32)
        im /= np.array([.229,.224,.225], dtype=np.float32)
        prob = self.det.run(None, {self.det_key: im.transpose(2,0,1)[None]})[0][0,0]
        contours, _ = cv2.findContours((prob > .3).astype(np.uint8), cv2.RETR_LIST, cv2.CHAIN_APPROX_SIMPLE)
        found = []
        ph, pw = prob.shape
        for contour in contours[:1000]:
            rect = cv2.minAreaRect(contour)
            if min(rect[1]) < 3:
                continue
            core = cv2.boxPoints(rect).round().astype(np.int32)
            x,y,bw,bh = cv2.boundingRect(core)
            left, top, right, bottom = max(0,x), max(0,y), min(pw,x+bw), min(ph,y+bh)
            if left >= right or top >= bottom:
                continue
            mask = np.zeros((bottom-top,right-left), np.uint8)
            cv2.fillPoly(mask, [core - np.array([left,top], np.int32)], 1)
            if cv2.mean(prob[top:bottom,left:right], mask=mask)[0] < .6:
                continue
            perimeter = cv2.arcLength(core, True)
            if not perimeter:
                continue
            clip = pyclipper.PyclipperOffset()
            clip.AddPath(core.tolist(), pyclipper.JT_ROUND, pyclipper.ET_CLOSEDPOLYGON)
            polygons = clip.Execute(1.5 * cv2.contourArea(core) / perimeter)
            if len(polygons) != 1:
                continue
            rect = cv2.minAreaRect(np.array(polygons[0], dtype=np.int32))
            if min(rect[1]) < 5:
                continue
            q = cv2.boxPoints(rect)
            q[:,0] = np.clip(q[:,0] * (w / pw), 0, w-1)
            q[:,1] = np.clip(q[:,1] * (h / ph), 0, h-1)
            xs = sorted(q, key=lambda point: point[0])
            tl, bl = sorted(xs[:2], key=lambda point: point[1])
            tr, br = sorted(xs[2:], key=lambda point: point[1])
            found.append(np.array([tl,tr,br,bl], dtype=np.float32))
        return self.merge_row_quads(found, w, h)

    @staticmethod
    def merge_row_quads(quads, img_w, img_h):
        """Merge horizontally split boxes on the same visual line before recognition."""
        if not quads:
            return []
        boxes = []
        for q in quads:
            x0, y0 = float(q[:,0].min()), float(q[:,1].min())
            x1, y1 = float(q[:,0].max()), float(q[:,1].max())
            boxes.append((x0, y0, x1, y1))
        boxes.sort(key=lambda b: (b[1] + b[3]) / 2)
        rows = []
        for b in boxes:
            cy = (b[1] + b[3]) / 2
            bh = max(1.0, b[3] - b[1])
            bw = max(1.0, b[2] - b[0])
            best_row = None
            best_dist = float('inf')
            for row in rows:
                ys0 = sorted(x[1] for x in row)
                ys1 = sorted(x[3] for x in row)
                ry0 = ys0[len(ys0) // 2]
                ry1 = ys1[len(ys1) // 2]
                rcy = (ry0 + ry1) / 2
                rh = max(1.0, ry1 - ry0)
                min_h = min(bh, rh)
                max_h = max(bh, rh)
                overlap_y = min(b[3], ry1) - max(b[1], ry0)
                # Never merge boxes stacked vertically above/below each other.
                stacked = any(
                    (min(b[2], x[2]) - max(b[0], x[0])) >= 0.35 * min(bw, max(1.0, x[2] - x[0]))
                    for x in row
                )
                if stacked:
                    continue
                dist = abs(cy - rcy)
                if dist <= 0.45 * max_h and overlap_y >= 0.25 * min_h and dist < best_dist:
                    best_dist = dist
                    best_row = row
            if best_row is not None:
                best_row.append(b)
            else:
                rows.append([b])
        merged = []
        for row in rows:
            row.sort(key=lambda b: b[0])
            hs = sorted(max(1.0, b[3] - b[1]) for b in row)
            rh = hs[len(hs) // 2]
            clusters = [[row[0]]]
            for b in row[1:]:
                prev = clusters[-1][-1]
                if b[0] - prev[2] <= 1.55 * rh:
                    clusters[-1].append(b)
                else:
                    clusters.append([b])
            for idx, cl in enumerate(clusters):
                pad_x = max(2.0, 0.22 * rh)
                pad_y = max(1.0, 0.06 * rh)
                left_lim = (clusters[idx - 1][-1][2] + cl[0][0]) / 2 if idx > 0 else 0.0
                right_lim = (cl[-1][2] + clusters[idx + 1][0][0]) / 2 if idx + 1 < len(clusters) else float(img_w - 1)
                x0 = max(left_lim, min(b[0] for b in cl) - pad_x)
                y0 = max(0.0, min(b[1] for b in cl) - pad_y)
                x1 = min(right_lim, max(b[2] for b in cl) + pad_x)
                y1 = min(float(img_h - 1), max(b[3] for b in cl) + pad_y)
                merged.append(np.array([[x0, y0], [x1, y0], [x1, y1], [x0, y1]], dtype=np.float32))
        return sorted(merged, key=lambda q: (float(q[:,1].mean()), float(q[:,0].mean())))

    @staticmethod
    def crop(bgr, q):
        tl,tr,br,bl = q
        w = max(2, round(max(np.linalg.norm(tr-tl), np.linalg.norm(br-bl))))
        h = max(2, round(max(np.linalg.norm(bl-tl), np.linalg.norm(br-tr))))
        transform = cv2.getPerspectiveTransform(q, np.array([[0,0],[w-1,0],[w-1,h-1],[0,h-1]],np.float32))
        return cv2.warpPerspective(bgr, transform, (w,h), flags=cv2.INTER_CUBIC, borderMode=cv2.BORDER_REPLICATE)

    def read(self, crops):
        results = [('', 0.)] * len(crops)
        widths = [min(3200, max(8,ceil(48 * im.shape[1] / im.shape[0]))) for im in crops]
        order = sorted(range(len(crops)), key=widths.__getitem__)
        for offset in range(0, len(order), 6):
            indices = order[offset:offset+6]
            width = max(320, ceil(widths[indices[-1]] / 8)*8)
            x = np.zeros((len(indices),3,48,width), dtype=np.float32)
            for n,i in enumerate(indices):
                im = cv2.resize(crops[i],(widths[i],48), interpolation=cv2.INTER_LINEAR)
                x[n,:,:,:widths[i]] = (im.transpose(2,0,1).astype(np.float32) / 255 - .5) * 2
            logits = self.rec.run(None, {self.rec_key:x})[0]
            for i, row in zip(indices, logits, strict=True):
                ids = row.argmax(axis=-1)
                chosen = ids != 0
                chosen[1:] &= ids[1:] != ids[:-1]
                if chosen.any():
                    results[i] = (''.join(self.charset[j] for j in ids[chosen]).strip(),
                                  float(row[np.arange(len(ids)),ids][chosen].mean()))
        return results

    def __call__(self, image, *, single=False):
        bgr = np.asarray(image)[:,:,::-1].copy()
        if single:
            [(text, conf)] = self.read([bgr])
            return [Line(text,(Word(Box(0,0,image.width,image.height)),))] if text and conf >= .45 else []
        quads = self.detect(bgr)
        out = []
        for q, (text, conf) in zip(quads, self.read([self.crop(bgr,q) for q in quads]), strict=True):
            if text and conf >= .45:
                l,t,w,h = cv2.boundingRect(q)
                out.append(Line(text,(Word(Box(l,t,w,h)),)))
        return out
