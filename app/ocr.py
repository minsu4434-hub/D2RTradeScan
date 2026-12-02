"""App API: one process-local CPU PaddleOCR instance; no on-demand downloads."""
from functools import lru_cache
from pathlib import Path
from threading import Lock

from model import Dictionary
from paddle_pipeline import recognize_with, load_image, MAX_PIXELS
from paddle_confidence import apply_confidence
from skin_confidence import structure_evidence
from variable_only import structure as structure_rolls

_LOCK = Lock()


@lru_cache(maxsize=1)
def _engine():
    from ppocr_adapter import PaddleOCRv5
    return PaddleOCRv5(Path(__file__).resolve().parent)


def recognize_paddle(image, langs, dictionary: Dictionary, backend, *, diagnostics=None, profile='auto'):
    evidence = diagnostics if diagnostics is not None else {}
    evidence['roll_profile'] = profile
    item, info = recognize_with(image, langs, dictionary, backend, diagnostics=evidence)
    apply_confidence(item, dictionary, evidence)
    item = structure_evidence(item, dictionary, evidence)
    return structure_rolls(item, dictionary, evidence), info


def recognize(image, langs, dictionary: Dictionary, *, diagnostics=None, profile='auto'):
    if not langs:
        return dictionary.parse(''), 'OCR 언어를 선택하거나 직접 입력해 주세요.'
    with _LOCK:
        return recognize_paddle(image, langs, dictionary, _engine(), diagnostics=diagnostics, profile=profile)
