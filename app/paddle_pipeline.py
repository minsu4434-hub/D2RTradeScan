"""Local OCR. Images are never sent to any endpoint."""
import re
from PIL import Image, ImageChops, ImageEnhance, ImageOps
from model import OPTIONS, option_key, parse_option
from ocr_rows import Reading, fuse, group_rows

MAX_PIXELS = 28_000_000


def load_image(path):
    with Image.open(path) as image:
        if image.width * image.height > MAX_PIXELS:
            raise ValueError('28MP보다 큰 이미지입니다. 툴팁 부분만 잘라서 다시 시도해 주세요.')
        return ImageOps.exif_transpose(image).convert('RGB')


def line_tone(line, original, size):
    """Sample unmodified source pixels at the engine's word/line boxes, not enhanced pixels."""
    votes = dict.fromkeys(('yellow','orange','blue','set','unique'),0)
    colored = 0
    sx,sy = original.width/size[0], original.height/size[1]
    for word in line.words:
        b = word.bounding_rect
        box = (max(0,int(b.x*sx)),max(0,int(b.y*sy)),
               min(original.width,int((b.x+b.width)*sx)+1), min(original.height,int((b.y+b.height)*sy)+1))
        if box[2]<=box[0] or box[3]<=box[1]: continue
        region = original.crop(box)
        region.thumbnail((160,48))
        for r,g,b in region.getdata():
            if max(r,g,b)>=135 and max(r,g,b)-min(r,g,b)>=32:
                colored+=1
                votes['yellow']+=r>=168 and g>=152 and abs(r-g)<=38 and min(r,g)-b>=50
                votes['orange']+=r>=175 and 70<=g<=160 and r-g>=65 and g-b>=30
                votes['blue']+=b>=148 and b-max(r,g)>=45
                votes['set']+=g>=150 and g-max(r,b)>=55
                votes['unique']+=r>=145 and r>g>b and 13<=r-g<=51 and 17<=g-b<=65
    tone=max(votes,key=votes.get)
    return tone if votes[tone]>=12 and votes[tone]>=.68*colored else ''


def variants(original, limit):
    def resize(image, max_upscale):
        scale=min(limit/max(image.size),max_upscale)
        return image if scale==1 else image.resize(tuple(max(1,round(n*scale)) for n in image.size),Image.Resampling.LANCZOS)
    regular=resize(original,2 if original.width<1000 else 1)
    yield regular
    gray = ImageOps.grayscale(regular)
    yield ImageOps.autocontrast(gray,cutoff=1).convert('RGB')
    # Max-RGB preserves saturated blue/gold/green glyphs; 3x upscale helps small tooltips stay crisp.
    r,g,b = original.split()
    max_scale = 3 if original.width < 550 else (2 if original.width < 1000 else 1)
    bright = resize(ImageChops.lighter(r,ImageChops.lighter(g,b)), max_scale)
    yield ImageOps.autocontrast(bright,cutoff=.15).convert('RGB')
    yield ImageOps.invert(ImageOps.autocontrast(bright,cutoff=.15)).convert('RGB')


_TOOLTIP_MARKER = re.compile(
    r'방어력|방력|내구도|레벨|피해|저항|홈\s*있음|소지품|삽입|생명력|마나|명중|공격\s*속도|시전\s*속도|타격\s*회복|달리기|Defense|Durability|Required|Damage|Resist|Socketed',
    re.I,
)


def detect_fullscreen_tooltip_box(original, lines, image_size):
    """Locate a single D2R tooltip stack inside a large/fullscreen screenshot."""
    if original.width < 1200 or original.height < 680 or len(lines) < 3:
        return None
    sx, sy = original.width / image_size[0], original.height / image_size[1]
    items = []
    for line in lines:
        rects = [w.bounding_rect for w in line.words]
        if not rects or not line.text.strip():
            continue
        x0 = min(b.x for b in rects) * sx
        y0 = min(b.y for b in rects) * sy
        x1 = max(b.x + b.width for b in rects) * sx
        y1 = max(b.y + b.height for b in rects) * sy
        if x1 > x0 and y1 > y0:
            items.append((x0, y0, x1, y1, line.text.strip()))
    if len(items) < 3:
        return None
    items.sort(key=lambda r: r[1])
    hs = sorted(r[3] - r[1] for r in items)
    med_h = max(8.0, hs[len(hs) // 2])
    # Group into vertically stacked, horizontally overlapping tooltip columns.
    stacks = []
    for item in items:
        x0, y0, x1, y1, _ = item
        cx = (x0 + x1) / 2
        best = None
        best_gap = float('inf')
        for st in stacks:
            sx0 = min(r[0] for r in st)
            sx1 = max(r[2] for r in st)
            sy1 = max(r[3] for r in st)
            scx = (sx0 + sx1) / 2
            gap = y0 - sy1
            overlap_x = min(x1, sx1) - max(x0, sx0)
            min_w = max(1.0, min(x1 - x0, sx1 - sx0))
            if -med_h <= gap <= 3.2 * med_h and (overlap_x >= 0.2 * min_w or abs(cx - scx) <= max(60.0, 4.0 * med_h)):
                if abs(gap) < best_gap:
                    best_gap = abs(gap)
                    best = st
        if best is not None:
            best.append(item)
        else:
            stacks.append([item])
    best_score = (0, 0)
    best_box = None
    full_area = original.width * original.height
    for st in stacks:
        if len(st) < 3:
            continue
        markers = sum(bool(_TOOLTIP_MARKER.search(r[4])) for r in st)
        if markers < 1:
            continue
        bx0 = min(r[0] for r in st)
        by0 = min(r[1] for r in st)
        bx1 = max(r[2] for r in st)
        by1 = max(r[3] for r in st)
        bw, bh = bx1 - bx0, by1 - by0
        if bw > original.width * 0.65 or bh > original.height * 0.92:
            continue
        pad_x = max(24.0, 1.8 * med_h)
        pad_y = max(20.0, 1.8 * med_h)
        crop_box = (
            max(0, int(bx0 - pad_x)),
            max(0, int(by0 - pad_y)),
            min(original.width, int(bx1 + pad_x)),
            min(original.height, int(by1 + pad_y)),
        )
        crop_area = (crop_box[2] - crop_box[0]) * (crop_box[3] - crop_box[1])
        if crop_area >= full_area * 0.45:
            continue
        item_signals = sum(1 for ln in st if re.search(r'요구\s*레벨|내구도|방어력\s*:|피해\s*:|홈\s*있음|모든\s*기술|기술\s*레벨|한손\s*피해|양손\s*피해', ln[4]))
        char_sheet_noise = sum(1 for ln in st if re.search(r'^(?:체력|마나|힘|민첩|활력|마력|스태미나|경험치|다음\s*레벨)\s*\d', ln[4].strip()))
        if char_sheet_noise >= 3 and item_signals == 0:
            continue
        score = (item_signals * 2 + markers, len(st))
        if score > best_score:
            best_score = score
            best_box = crop_box
    return best_box


def recognize_with(image, langs, dictionary, backend, *, diagnostics=None, _allow_auto_roi=True):
    original = image
    if not langs:
        return dictionary.parse(''), 'OCR 언어를 선택하거나 직접 입력해 주세요.'
    limit = 10000  # same as WinRT on the measured host
    best = (-1, dictionary.parse(''), 0)
    best_ko = best
    use_rows = 'ko' in langs
    passes = []
    other_passes = []

    def evaluate(lines, image):
        raw = '\n'.join(line.text for line in lines)
        tones = {line.text.strip():line_tone(line,original,image.size) for line in lines[:4]}
        parsed = dictionary.parse(raw,tones)
        known = {option_key(option[0]) for option in parsed.options} & OPTIONS.keys()
        rank = {'높음':36,'보통':29,'낮음':3}.get(parsed.confidence,0)+min(len(known),16)*2
        rank += min(len(parsed.options),20)*.25
        rank += 8 if parsed.kind in ('rare','jewel','charm','magic') else 0
        rank += min(5,sum(s['status'] in ('fixed','variable') for s in parsed.option_checks.values()))*.6
        rank += 3*bool(parsed.sockets)+2*parsed.ethereal+2*parsed.superior
        rank += (3 if parsed.base and ' / ' in parsed.base else 0)
        return rank,parsed

    def points(lines, image, variant, with_tones=True):
        out=[]
        sx,sy=original.width/image.width,original.height/image.height
        for i,line in enumerate(lines):
            rects=[w.bounding_rect for w in line.words]
            if rects:
                box=(round(min(b.x for b in rects)*sx),round(min(b.y for b in rects)*sy),
                     round(max(b.x+b.width for b in rects)*sx),round(max(b.y+b.height for b in rects)*sy))
                out.append(Reading(line.text.strip(),box,variant,line_tone(line,original,image.size) if with_tones and i<6 else ''))
        return out

    for index,image in enumerate(variants(original,limit)):
        lines = backend(image)
        if index == 0 and _allow_auto_roi:
            auto_box = detect_fullscreen_tooltip_box(original, lines, image.size)
            if auto_box is not None:
                crop_diag = {} if diagnostics is not None else None
                cropped_item, cropped_info = recognize_with(original.crop(auto_box), langs, dictionary, backend, diagnostics=crop_diag, _allow_auto_roi=False)
                # Keep cropped result if it parsed a valid item or non-empty options; otherwise fall back to full image.
                if cropped_item.confidence in ('높음', '보통') or len(cropped_item.options) >= 2:
                    if diagnostics is not None and crop_diag is not None:
                        diagnostics.update(crop_diag)
                        diagnostics['auto_roi'] = list(auto_box)
                    return cropped_item, cropped_info
        ko_lines = [line for line in lines if re.search('[가-힣]',line.text) or parse_option(line.text)]
        if use_rows and 'en' not in langs:
            lines = ko_lines
        rank,parsed=evaluate(lines,image)
        if use_rows:
            passes.append(points(ko_lines,image,index))
            kr,kp=(rank,parsed) if lines is ko_lines else evaluate(ko_lines,image)
            if kr>best_ko[0]: best_ko=(kr,kp,index)
        if 'en' in langs:
            other_passes.append(points(lines,image,index))
        if rank > best[0]: best = (rank, parsed,index)
    last = best[1]
    # Preserve the established English path for English-only images even when
    # both recognizers are enabled. Require Korean script across the tooltip.
    korean_evidence=max((sum(bool(re.search(r'[가-힣].*[가-힣]',r.text)) for r in ls) for ls in passes),default=0)
    if passes and ('en' not in langs or korean_evidence>=3):
        def scan(image):
            return points(backend(image, single=True),image,5,False)

        last=fuse(original,passes,best_ko[1],best_ko[2],dictionary,scan,limit,diagnostics)
    elif other_passes and diagnostics is not None and max(original.size)<=1200:
        preferred=best[2]
        diagnostics['evidence']=[{'selected':next((r.text for r in group if r.variant==preferred), None),
                                  'reads':[(r.text,r.box,r.variant,r.tone) for r in group]}
                                 for group in group_rows(r for ls in other_passes for r in ls)]
    info = backend.label
    if not last.raw.strip():
        info = '글자를 읽지 못했습니다. 이미지를 더 크게 캡처하거나 ‘상세 수정’에서 직접 입력해 주세요. '+info
    return last, info
