"""Display calibration unit tests using deterministic OCR evidence, not model IO."""
from dataclasses import asdict
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from model import Dictionary, Item
from paddle_confidence import apply_confidence
import ocr


def pack(*entries):
    return {'reads':[[text,(10,5,190,25),i,tone] for text,i,tone in entries]}


class PaddleDefaultTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dictionary = Dictionary()

    def apply(self, item, *groups):
        before=asdict(item); diag={'evidence':groups}
        actual=apply_confidence(item,self.dictionary,diag)
        self.assertIs(actual,item)
        self.assertEqual(asdict(item),dict(before,confidence=item.confidence))
        return diag['confidence_gate']['reason']

    def test_same_exact_game_title_keeps_high(self):
        item=Item(ko='모너크',kind='base',confidence='높음')
        self.assertEqual(self.apply(item,pack(('모너크',0,''),('모너크',1,''),('모너크',2,''),('모너',3,''))), 'exact_title_and_kind_supported')
        self.assertEqual(item.confidence,'높음')

    def test_no_high_for_subtitle_or_retry_supported_title(self):
        item=Item(ko='모너크',kind='base',confidence='높음')
        self.assertEqual(self.apply(item,pack(('보석공의 모너크',0,'blue'),('보석공의 모너크',1,'blue'),('모너크',5,'')),pack(('모너크',0,''),('모너크',1,''),('모너크',2,''))), 'insufficient_exact_title_margin')
        self.assertEqual(item.confidence,'보통')

    def test_color_conflict_demotes_without_rewriting(self):
        item=Item(ko='모너크',kind='base',confidence='높음',options=[['방어력','148','']])
        self.assertEqual(self.apply(item,pack(*[('모너크',i,'blue') for i in range(4)])), 'missing_or_conflicting_title_color')
        self.assertEqual(item.confidence,'보통')

    def test_public_entry_reuses_backend_without_language_download(self):
        fake=SimpleNamespace()
        with patch('ppocr_adapter.PaddleOCRv5',return_value=fake) as factory, patch.object(ocr,'recognize_with',return_value=(Item(),'PaddleOCR')) as pipeline:
            ocr._engine.cache_clear()
            try:
                ocr.recognize(None,[],self.dictionary)
                factory.assert_not_called()
                ocr.recognize(None,['ko'],self.dictionary)
                ocr.recognize(None,['ko','en'],self.dictionary)
                factory.assert_called_once()
                self.assertEqual(pipeline.call_count,2)
            finally:
                ocr._engine.cache_clear()
