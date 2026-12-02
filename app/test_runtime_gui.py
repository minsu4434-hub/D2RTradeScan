"""Qt regressions. No network or system clipboard used. For headless runs set QT_QPA_PLATFORM=offscreen."""
import os
from datetime import date, timedelta

from tempfile import TemporaryDirectory
from time import monotonic
import unittest
from unittest.mock import patch

from PIL import Image
from PySide6.QtCore import QPoint, Qt
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QComboBox, QDialog, QLabel, QPushButton, QToolTip

from main import CropPreview, Edit, Help, Window
from model import Item, Listing, Query, filter_rows
from store import Store, prune_logs
from tooltip_audit import assemble, inspect_screen, write_report
from widgets import SPEC, choose


class TestRuntimeGui(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.app = QApplication.instance() or QApplication([])
        cls.app.setStyle('Fusion')

    def setUp(self):
        storage = TemporaryDirectory()
        self.addCleanup(storage.cleanup)
        self.store = Store(storage.name)
        self.w = Window(self.store)
        self.addCleanup(self.w.close)
        self.w.show()
        self.app.processEvents()

    def checks(self):
        edit = Edit(self.w, self.w.read_item(), self.w.pix)
        settings = self.w.settings_dialog()
        for page in (self.w.search_page, self.w.result_page, self.w.history_page, self.w.runs_page):
            self.w.tabs.setCurrentWidget(page)
            self.app.processEvents()
            self.assertTrue(page.isVisible())
        checks = inspect_screen(self.w, 'main')
        for label, dlg in (('edit', edit), ('settings', settings)):
            dlg.show()
            self.app.processEvents()
            checks += inspect_screen(dlg, label)
            dlg.close()
        return checks

    def test_game_roll_warning_and_filter(self):
        item=self.w.dictionary.parse('수수께끼\n메이지 플레이트\n방어력 +163\n달리기/걷기 속도 +45%')
        self.w.ocr_done((item,'Windows OCR'))
        self.assertIn('옵션 1개 확인 필요',self.w.status.text())
        dlg=Edit(self.w,item,self.w.pix)
        self.addCleanup(dlg.close)
        self.assertTrue(any('후보 763' in x.text() for x in dlg.findChildren(QLabel)))
        combo=self.w.option_choice
        self.assertLess(combo.findData('frw'),0)
        choose(combo,'bonus_def')
        self.w.opt_min.setText('163'); self.w.add_filter()
        self.assertEqual(self.w.filters,[])
        self.w.opt_min.setText('763'); self.w.add_filter()
        self.assertEqual(self.w.filters,[('bonus_def',763,None)])

    def test_runtime_coverage(self):
        checks = self.checks()
        report = assemble(checks)
        destination = os.environ.get('D2R_TOOLTIP_EVIDENCE')
        if destination:
            write_report(report, destination)
        print(f"\nRuntime help {report['bound']}/{report['defined']} (full={report['full']}, partial={report['partial']}); "
              f"MUST {report['must']-len(report['missing_must'])}/{report['must']}; "
              f"unimplemented={report['unimplemented']}; invalid_bindings={report['binding_missing_or_invalid']}; "
              f"missing_controls={report['missing_control']}; strict T-22={report['t22_strict']}", flush=True)
        self.assertEqual(report['defined'], 110)
        self.assertEqual(report['must'], 60)
        self.assertEqual(report['unexpected'], [])
        self.assertEqual(report['missing_must'], [])
        self.assertEqual({c['id'] for c in checks if '/header:' in c['where']},
                         {f'C-{n}' for n in range(101, 111)} | {'C-137'})
        self.assertEqual({(c['id'], c['where'].split('tab:')[1]) for c in checks if '/tab:' in c['where']},
                         {('C-80','검색'), ('C-100','결과'), ('C-135','예전 시세'), ('C-140','검색 기록')})

    def test_missing_icon_vs_missing_control_vs_unimplemented(self):
        icon = self.w.findChild(Help, 'help_C-05')
        icon.setParent(None)
        self.w.result.horizontalHeaderItem(9).setToolTip('')  # C-110 also exists on the open button.
        report = assemble(self.checks())
        self.assertIn('C-05', report['binding_missing_or_invalid'])
        self.assertIn('C-110', report['binding_missing_or_invalid'])
        self.assertIn('C-110', report['missing_must'])
        self.assertIn('C-94', report['unimplemented'])
        self.assertNotIn('C-94', report['binding_missing_or_invalid'])
        self.w.crop_button.setParent(None)
        self.assertIn('C-05', assemble(self.checks())['missing_control'])

    def test_tooltip_keyboard_display(self):
        icon = self.w.findChild(Help, 'help_C-05')
        try:
            self.w.activateWindow()
            icon.setFocus(Qt.FocusReason.TabFocusReason)
            QTest.qWait(520)
            self.assertTrue(QToolTip.isVisible())
            self.assertIn(SPEC['C-05'][2], QToolTip.text())
        finally:
            QToolTip.hideText()

    def test_crop_dialog_ocr_input_keeps_original(self):
        self.assertFalse(self.w.crop_button.isEnabled())
        image = Image.new('RGB', (400, 200), 'black')
        image.paste('white', (100, 40, 302, 152))
        dimensions = []
        def recognize(img, *_):
            dimensions.append((img.size, img.getpixel((0, 0))))
            return Item(ko='영역 테스트'), '로컬 테스트 OCR'

        def select(dlg):
            preview = dlg.findChild(CropPreview)
            pick = next(b for b in dlg.findChildren(QPushButton) if b.text() == '선택 영역 인식')
            self.assertFalse(pick.isEnabled())
            start = QPoint(preview.width()//4, preview.height()//5)
            end = QPoint(preview.width()*3//4-1, preview.height()*3//4-1)
            QTest.mouseClick(preview, Qt.MouseButton.LeftButton, pos=start)
            self.assertFalse(pick.isEnabled())
            QTest.mousePress(preview, Qt.MouseButton.LeftButton, pos=end)
            QTest.mouseMove(preview, start)
            QTest.mouseRelease(preview, Qt.MouseButton.LeftButton, pos=start)
            self.assertTrue(pick.isEnabled())
            QTest.mouseClick(pick, Qt.MouseButton.LeftButton)

        def modal_run(fn):
            def act(dlg):
                dlg.show()
                fn(dlg)
                return dlg.result()
            with patch.object(QDialog, 'exec', act):
                QTest.mouseClick(self.w.crop_button, Qt.MouseButton.LeftButton)
            wait_for_ocr()

        def wait_for_ocr():
            until=monotonic()+3
            while self.w.work is not None and monotonic()<until:
                QTest.qWait(20)
            self.assertIsNone(self.w.work)

        with patch('main.recognize', side_effect=recognize):
            self.w.set_image(image)
            wait_for_ocr()
            modal_run(select)
            self.assertIs(self.w.image, image)
            self.assertTrue(195 <= dimensions[-1][0][0] <= 202 and 106 <= dimensions[-1][0][1] <= 112)
            self.assertEqual(dimensions[-1][1], (255,255,255))
            QTest.mouseClick(self.w.retry, Qt.MouseButton.LeftButton)
            wait_for_ocr()
            self.assertEqual(dimensions[-1], dimensions[-2])
            modal_run(lambda dlg: next(b for b in dlg.findChildren(QPushButton) if b.text() == '전체 이미지 인식').click())
            self.assertIsNone(self.w.ocr_region)
            self.assertEqual(dimensions[-1], ((400,200), (0,0,0)))

    def test_visible_row_open_and_numeric_filter(self):
        item = Item(ko='할리퀸 관모', en='Harlequin Crest', kind='unique')
        self.w.set_item(item)
        rows = [Listing(str(n), f'샤코 {defense}', f'https://www.chaoscube.co.kr/exchange/detail/{n}',
                        side='sell', season='ladder', mode='sc', options={'def':defense}, price_raw=str(defense))
                for n, defense in [(1,120), (2,141), (3,161)]]
        choose(self.w.option_choice, 'def'); self.w.opt_min.setText('135'); self.w.opt_max.setText('145'); self.w.add_filter()
        q = self.w.make_query()
        self.w.last_query = q
        self.w.search_done((filter_rows(rows, q, self.w.dictionary.terms(item)), {}))
        self.app.processEvents()
        self.assertEqual(self.w.result.rowCount(), 1)
        self.assertEqual(self.w.result_row(0).options['def'], 141)
        self.assertIsNone(self.w.result_row(-1)); self.assertIsNone(self.w.result_row(1))
        with patch.object(self.w, 'open_url') as opened:
            table = self.w.result
            point = table.visualItemRect(table.item(0, 5)).center()
            QTest.mouseClick(table.viewport(), Qt.MouseButton.LeftButton, pos=point)
            QTest.mouseDClick(table.viewport(), Qt.MouseButton.LeftButton, pos=point)
            opened.assert_called_once_with(rows[1].url)
        self.w.result_text.setText('없는 제목')
        self.assertIsNone(self.w.result_row(0))

    def test_settings_save_and_reload_name_display_and_log_days(self):
        w = self.w
        item = Item(ko='수수께끼', en='Enigma', kind='runeword')
        w.set_item(item)
        w.last_query = Query(item)
        self.store.record(w.last_query, [], {})
        self.assertEqual(w.display_name(item), '수수께끼 / Enigma')
        log = self.store.home/'logs'; log.mkdir()
        old = log/f'app-{date.today()-timedelta(days=12):%Y%m%d}.log'
        old.touch()
        with patch.object(QDialog, 'exec', lambda d: d.reject()):
            w.show_settings()
        self.assertTrue(old.exists())
        dlg = w.settings_dialog()
        dlg.show()
        choose(dlg.findChild(QComboBox, 'C-159'), 7)
        choose(dlg.findChild(QComboBox, 'C-161'), 'en')
        next(b for b in dlg.findChildren(QPushButton) if b.text() == '저장').click()
        self.assertEqual(dlg.result(), QDialog.DialogCode.Accepted)
        persisted = Store(self.store.home)
        self.assertEqual((persisted.settings()['name_display'], persisted.settings()['log_days']), ('en', 7))
        self.assertFalse(old.exists())
        self.assertTrue(w.banner.text().startswith('Enigma '))
        self.assertTrue(w.h_title.text().startswith('Enigma '))
        self.assertEqual(w.runs.item(0,1).text(), 'Enigma')
        self.assertEqual(w.read_item().ko, '수수께끼')
        reloaded = Window(persisted)
        try:
            self.assertEqual(reloaded.display_name(item), 'Enigma')
        finally:
            reloaded.close()

    def test_log_cleanup_only_old_app_log_files(self):
        log = self.store.home/'logs'; log.mkdir()
        old, border, newest, invalid, unrelated = [log/name for name in ('app-20261201.log','app-20261202.log','app-20261208.log','app-20261131.log','trace-20260101.log')]
        for fn in (old, border, newest, invalid, unrelated): fn.touch()
        prune_logs(self.store.home, 7, today=date(2026,12,8))
        self.assertFalse(old.exists())
        for fn in (border, newest, invalid, unrelated): self.assertTrue(fn.exists())


if __name__ == '__main__':
    unittest.main(verbosity=2)
