"""Regression tests for V3 offline OCR pipeline improvements."""
import unittest
import numpy as np
from PIL import Image

from model import Dictionary, normalize_d2r_stat, option_key, parse_option
from ocr_rows import filter_rune, rune_sequence, stat_reading
from paddle_pipeline import detect_fullscreen_tooltip_box
from ppocr_adapter import PaddleOCRv5
from recognition import Box, Line, Word
from variable_only import structure


class OcrV3RegressionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.d = Dictionary()

    def test_d2r_font_normalization_before_nfkc(self):
        self.assertEqual(normalize_d2r_stat('생명력+1②'), '생명력+10')
        self.assertEqual(normalize_d2r_stat('타격 회복 속도 +1②%'), '타격 회복 속도 +10%')
        self.assertEqual(normalize_d2r_stat('구레벨:4②'), '구레벨:40')
        self.assertEqual(normalize_d2r_stat('모든저항+1|'), '모든저항+11')
        self.assertEqual(normalize_d2r_stat('저항+||'), '저항+11')
        self.assertEqual(normalize_d2r_stat('힘≠74(캐릭터레벨에 비례)'), '힘+74(캐릭터레벨에 비례)')
        self.assertEqual(normalize_d2r_stat('독저항†22%'), '독저항+22%')
        # Standalone skin socket badges must remain untouched.
        self.assertEqual(normalize_d2r_stat('모너크【⑤】'), '모너크【⑤】')
        self.assertEqual(normalize_d2r_stat('홈②'), '홈②')
        self.assertEqual(parse_option('생명력+1②'), ['생명력', '10', ''])
        self.assertEqual(parse_option('괴물에게서 얻는금화37%증가'), ['골드 발견', '37', '%'])
        self.assertEqual(option_key('피해 13% 감소'), 'dr')

    def test_merge_row_quads_merges_horizontal_not_vertical(self):
        # Two boxes on row 1 (y=10..30) and one box on row 2 (y=36..56) overlapping x
        q1 = np.array([[10, 10], [80, 10], [80, 30], [10, 30]], dtype=np.float32)
        q2 = np.array([[90, 12], [130, 12], [130, 29], [90, 29]], dtype=np.float32)
        q3 = np.array([[20, 36], [120, 36], [120, 56], [20, 56]], dtype=np.float32)
        merged = PaddleOCRv5.merge_row_quads([q1, q2, q3], 300, 100)
        self.assertEqual(len(merged), 2)
        # First row spans both q1 and q2 horizontally
        self.assertLessEqual(merged[0][:, 0].min(), 10)
        self.assertGreaterEqual(merged[0][:, 0].max(), 130)

    def test_socket_stat_reading_and_rune_recovery(self):
        self.assertEqual(stat_reading('홈 있음 [2]'), ('sockets', '2', ''))
        self.assertEqual(filter_rune('움룬[27]', self.d)[1], '오움 룬')
        self.assertEqual(rune_sequence("'자아드베르'", self.d.game)[1], '수수께끼')

    def test_magic_skin_title_and_rare_subtitle_preservation(self):
        a = self.d.parse_skin('차폐의 보석공의$모너크[148e222④]④\n방어력: 148\n막기 속도 +30%\n홈 있음 (4)')
        self.assertEqual((a.ko, a.kind, a.sockets), ('차폐의 보석공의 모너크', 'magic', 4))
        b = self.d.parse_skin('화산의롱스태프③\n양손피해:2-8\n요구레벨:45\n화염 기술 +3 (원소술사전용)')
        self.assertEqual(b.ko, '화산의롱스태프')
        c = self.d.parse_skin('질풍의껍질\n목걸이\n요구레벨:61\n시전 속도 +20%\n활력 +20\n번개 저항 +49%')
        self.assertEqual((c.ko, c.kind), ('질풍의껍질', 'rare'))

    def test_enigma_bonus_def_not_ambiguous_with_total_def(self):
        raw = "수수께끼\n메이지 플레이트\n'자아드베르'\n방어력: 1075\n달리기/걷기 속도 +45%\n방어력 +775\n피해 8% 감소\n홈 있음 (3)"
        item = self.d.parse_skin(raw)
        item.confidence = '높음'
        ev = {'evidence': [{'selected': s, 'reads': [(s, (10, 10 * i, 240, 10 * i + 9), v, 'unique' if i == 0 else '') for v in range(3)]}
                           for i, s in enumerate(raw.splitlines())]}
        out = structure(item, self.d, ev)
        self.assertEqual(out.roll_state['mode'], 'template')
        self.assertIn(['추가 방어력', '775', ''], out.options)
        self.assertIn(['피해 감소', '8', '%'], out.options)

    def test_fullscreen_auto_roi_detects_compact_tooltip_only(self):
        full = Image.new('RGB', (1920, 1080), (0, 0, 0))
        lines = [
            Line('수수께끼', (Word(Box(1100, 200, 160, 26)),)),
            Line('메이지 플레이트', (Word(Box(1080, 232, 200, 26)),)),
            Line('방어력: 1075', (Word(Box(1090, 264, 180, 26)),)),
            Line('모든 기술 +2', (Word(Box(1090, 296, 180, 26)),)),
            Line('홈 있음 (3)', (Word(Box(1100, 328, 160, 26)),)),
        ]
        roi = detect_fullscreen_tooltip_box(full, lines, full.size)
        self.assertIsNotNone(roi)
        self.assertTrue(roi[0] < 1080 and roi[2] > 1280 and roi[1] < 200 and roi[3] > 354)
        # Already-cropped tooltip must not trigger auto-crop
        tight = Image.new('RGB', (450, 400), (0, 0, 0))
        self.assertIsNone(detect_fullscreen_tooltip_box(tight, lines, tight.size))

    def test_chaoscube_api_fil_and_item_parsing_and_base_priority(self):
        import json
        from tempfile import TemporaryDirectory
        from model import Item, Query
        from sites import Engine, parse_cube_api_items, resolve_cube_fil
        from store import Store

        catalog = [
            {'id': 569, 'ko': '슬픔', 'en': 'Grief', 'rarity': 'RUNE_WORD', 'aliases': ['고뇌']},
            {'id': 101, 'ko': '할리퀸 관모', 'en': 'Harlequin Crest', 'rarity': 'UNIQUE', 'aliases': ['샤코']},
        ]
        grief = Item(ko='슬픔', en='Grief', kind='runeword', base='버서커 액스 / Berserker Axe', sockets=5)
        self.assertEqual(resolve_cube_fil(catalog, grief), 569)

        api_payload = {
            'rval': {
                'data': [
                    {
                        'id': 1460373, 'd2REXGameType': 'REIGN_OF_THE_WARLOCK', 'd2REXPlatformType': 'PC',
                        'd2REXLadderType': 'LADDER', 'd2REXGameModeType': 'SOFTCORE', 'onSaleMarketType': 'SELLOFF',
                        'onSalesBasicStatus': 'IN_PROGRESS_SALE', 'amount': 12000, 'quantity': 1,
                        'createDate': '2026-12-01T18:07:18', 'lastModifiedDate': '2026-12-02T08:31:05',
                        'onSalesItemBasicNameKo': '슬픔', 'onSalesItemBasicNameEn': 'Grief',
                        'onSalesItemBasicNameBaseKo': '페이즈 블레이드', 'onSalesItemBasicNameBaseEn': 'Phase Blade',
                        'itemAliasKo': '고뇌', 'onSalesItemBasicItemRarityType': 'RUNE_WORD',
                        'onSalesItemBasicSocketCount': 5, 'onSalesItemBasicIsEthereal': False,
                        'onSalesItemOptions': json.dumps([
                            {'on_sales_item_option_is_fixed_value': 'false', 'on_sales_item_option_filter_name_ko': '공격 속도 (공속) 증가 (%)',
                             'on_sales_item_option_modifier_name_ko': '공격 속도 +$0%',
                             'on_sales_item_option_values': [{'item_option_value_number_value': '35', 'item_option_value_range_value': '공격 속도 +35% ( 30 ~ 40 )'}]},
                            {'on_sales_item_option_is_fixed_value': 'false', 'on_sales_item_option_filter_name_ko': '피해 +',
                             'on_sales_item_option_modifier_name_ko': '피해 +$0',
                             'on_sales_item_option_values': [{'item_option_value_number_value': '380', 'item_option_value_range_value': '피해 +380 ( 340 ~ 400 )'}]},
                        ]),
                    }
                ]
            }
        }
        rows, n = parse_cube_api_items(api_payload, '2026-12-02T00:00:00+00:00')
        self.assertEqual(n, 1)
        self.assertEqual((rows[0].price, rows[0].currency, rows[0].base), (12000, 'CP', '페이즈 블레이드'))
        self.assertEqual((rows[0].options['ias'], rows[0].options['dmg']), (35, 380))
        self.assertIn('공격 속도 +35%', rows[0].title)

        # Default (strict_runeword_base=False) keeps Phase Blade Grief when searching Berserker Axe Grief
        with TemporaryDirectory() as tmp:
            def fake_api(path, payload=None):
                if path == '/fast-item-list':
                    return 'ok', 200, '', {'rval': {'data': [{'id': 569, 'ko': '슬픔', 'en': 'Grief', 'itemRarityType': 'RUNE_WORD', 'aliasesKo': '고뇌'}]}}
                return 'ok', 200, '', api_payload
            eng = Engine(Store(tmp), self.d, fetch_cube_api=fake_api)
            res_rows, out = eng.run(Query(grief, sites=['chaoscube'], season='ladder', mode='sc'))
            self.assertEqual(len(res_rows), 1)
            self.assertEqual(out['chaoscube'].status, 'ok')
            strict_rows, _ = eng.run(Query(grief, sites=['chaoscube'], season='ladder', mode='sc', strict_runeword_base=True))
            self.assertEqual(len(strict_rows), 0)

    def test_key_roll_scoring_summary_and_gui_results_card(self):
        from tempfile import TemporaryDirectory
        from PySide6.QtWidgets import QApplication
        from main import Window
        from model import Item, Listing, Query
        from pricing import item_key_rolls, roll_grade, score_listing, summarize_prices
        from store import Store

        grief = Item(
            ko='슬픔', en='Grief', kind='runeword', base='버서커 액스 / Berserker Axe', sockets=5,
            options=[
                ['공격 속도', '34', '%'],
                ['피해', '375', ''],
                ['적의 독 저항', '-23', '%'],
                ['적 처치 시 생명력', '12', ''],
            ],
        )
        key_rolls = item_key_rolls(grief)
        keys = [kr.key for kr in key_rolls]
        self.assertEqual(keys[:2], ['dmg', 'ias'])
        pct, tier = roll_grade(key_rolls)
        self.assertIsNotNone(pct)
        self.assertIn(tier, ('상급', '중급', '최상급', '으뜸급', '하급'))

        near_ba = Listing(
            '1', '슬픔 (버서커 액스) · 공격 속도 +35% · 피해 +378', 'https://www.chaoscube.co.kr/exchange/detail/1',
            site='chaoscube', side='sell', season='ladder', mode='sc', platform='pc',
            price=18000, price_raw='18,000', currency='CP', base='버서커 액스',
            options={'ias': 35, 'dmg': 378, 'passive_pois_pierce': -22, 'heal_kill': 12},
        )
        far_pb = Listing(
            '2', '슬픔 (페이즈 블레이드) · 공격 속도 +40% · 피해 +400', 'https://www.chaoscube.co.kr/exchange/detail/2',
            site='chaoscube', side='sell', season='ladder', mode='sc', platform='pc',
            price=60000, price_raw='60,000', currency='CP', base='페이즈 블레이드',
            options={'ias': 40, 'dmg': 400, 'passive_pois_pierce': -25, 'heal_kill': 15},
        )
        tr_close = Listing(
            '3', 'Grief', 'https://traderie.com/diablo2resurrected/listing/3',
            site='traderie', side='sell', season='ladder', mode='sc', platform='pc',
            price_raw='Lo + Ohm', base='Berserker Axe', kind='runeword',
            options={'ias': 34, 'dmg': 376, 'passive_pois_pierce': -23},
        )
        sc_near = score_listing(near_ba, grief, key_rolls)
        sc_far = score_listing(far_pb, grief, key_rolls)
        sc_tr = score_listing(tr_close, grief, key_rolls)
        self.assertGreater(sc_near.similarity, 90)
        self.assertLess(sc_far.similarity, 60)
        self.assertGreater(sc_tr.similarity, 90)
        self.assertIn('피해 376', sc_tr.roll_text)
        self.assertIn('공속 34%', sc_tr.roll_text)

        scores = {(r.site, r.id): score_listing(r, grief, key_rolls) for r in (near_ba, far_pb, tr_close)}
        my_line, est_line = summarize_prices([near_ba, far_pb, tr_close], grief, key_rolls, scores)
        self.assertIn('피해 375 (340~400)', my_line)
        self.assertIn('공속 34% (30~40)', my_line)
        self.assertIn('18,000 CP', est_line)
        self.assertIn('Lo + Ohm', est_line)

        # Verify Results tab displays price card, Traderie roll text, similarity sort, and 70%+ filter
        app = QApplication.instance() or QApplication([])
        with TemporaryDirectory() as tmp:
            w = Window(Store(tmp))
            try:
                w.show()
                w.set_item(grief)
                w.last_query = Query(grief, sites=['chaoscube', 'traderie'], season='ladder', mode='sc')
                w.search_done(([far_pb, near_ba, tr_close], {}))
                app.processEvents()
                self.assertTrue(w.price_card.isVisible())
                self.assertIn('피해 375', w.my_rolls_lbl.text())
                self.assertIn('18,000 CP', w.price_est_lbl.text())
                # Similarity sort places close matches (tr_close / near_ba) ahead of far_pb
                self.assertEqual(w.result_row(2).id, '2')
                # Traderie row shows parsed roll text in title cell
                tr_row_idx = next(i for i in range(w.result.rowCount()) if w.result_row(i).id == '3')
                self.assertIn('피해 376', w.result.item(tr_row_idx, 5).text())
                self.assertIn('[유사 ', w.result.item(tr_row_idx, 5).text())
                # Filtering to 70%+ excludes far_pb
                w.result_sim_only.setChecked(True)
                app.processEvents()
                self.assertEqual({w.result_row(i).id for i in range(w.result.rowCount())}, {'1', '3'})
            finally:
                w.close()

    def test_chaoscube_completed_history_uses_end_date_and_populates_history_tab(self):
        from datetime import date, timedelta
        import json
        from tempfile import TemporaryDirectory
        from PySide6.QtWidgets import QApplication
        from main import Window
        from model import Item
        from sites import Engine
        from store import Store

        d_recent = (date.today() - timedelta(days=2)).isoformat()
        d_old = (date.today() - timedelta(days=20)).isoformat()
        completed_payload = {
            'rval': {
                'data': [
                    {
                        'id': 9001, 'd2REXGameType': 'REIGN_OF_THE_WARLOCK', 'd2REXPlatformType': 'PC',
                        'd2REXLadderType': 'LADDER', 'd2REXGameModeType': 'SOFTCORE', 'onSaleMarketType': 'SELLOFF',
                        'onSalesBasicStatus': 'TRADE_COMPLETED', 'amount': 7500, 'quantity': 1,
                        'createDate': d_old + 'T10:00:00', 'endDate': d_recent + 'T14:30:00',
                        'onSalesItemBasicNameKo': '슬픔', 'onSalesItemBasicNameEn': 'Grief',
                        'onSalesItemBasicNameBaseKo': '페이즈 블레이드', 'onSalesItemBasicNameBaseEn': 'Phase Blade',
                        'onSalesItemBasicItemRarityType': 'RUNE_WORD', 'onSalesItemBasicSocketCount': 5,
                        'onSalesItemOptions': json.dumps([
                            {'on_sales_item_option_is_fixed_value': 'false', 'on_sales_item_option_filter_name_ko': '공격 속도 (공속) 증가 (%)',
                             'on_sales_item_option_modifier_name_ko': '공격 속도 +$0%',
                             'on_sales_item_option_values': [{'item_option_value_number_value': '35', 'item_option_value_range_value': '공격 속도 +35%'}]},
                            {'on_sales_item_option_is_fixed_value': 'false', 'on_sales_item_option_filter_name_ko': '피해 +',
                             'on_sales_item_option_modifier_name_ko': '피해 +$0',
                             'on_sales_item_option_values': [{'item_option_value_number_value': '376', 'item_option_value_range_value': '피해 +376'}]},
                        ]),
                    },
                    {
                        'id': 9002, 'd2REXGameType': 'REIGN_OF_THE_WARLOCK', 'd2REXPlatformType': 'PC',
                        'd2REXLadderType': 'LADDER', 'd2REXGameModeType': 'SOFTCORE', 'onSaleMarketType': 'SELLOFF',
                        'onSalesBasicStatus': 'TRADE_COMPLETED', 'amount': 5000, 'quantity': 1,
                        'createDate': d_old + 'T09:00:00', 'endDate': d_old + 'T11:00:00',
                        'onSalesItemBasicNameKo': '슬픔', 'onSalesItemBasicNameEn': 'Grief',
                        'onSalesItemBasicNameBaseKo': '버서커 액스', 'onSalesItemBasicNameBaseEn': 'Berserker Axe',
                        'onSalesItemBasicItemRarityType': 'RUNE_WORD', 'onSalesItemBasicSocketCount': 5,
                        'onSalesItemOptions': '[]',
                    },
                ]
            }
        }
        grief = Item(ko='슬픔', en='Grief', kind='runeword', base='버서커 액스 / Berserker Axe', sockets=5,
                     options=[['공격 속도', '34', '%'], ['피해', '375', '']])
        with TemporaryDirectory() as tmp:
            def fake_api(path, payload=None):
                if path == '/fast-item-list':
                    return 'ok', 200, '', {'rval': {'data': [{'id': 569, 'ko': '슬픔', 'en': 'Grief', 'itemRarityType': 'RUNE_WORD', 'aliasesKo': '고뇌'}]}}
                return 'ok', 200, '', completed_payload
            store = Store(tmp)
            eng = Engine(store, self.d, fetch_cube_api=fake_api)
            rows, res = eng.cube_completed_history(grief, season='ladder', mode='sc')
            self.assertEqual(res.status, 'ok')
            self.assertEqual([r.posted for r in rows], [d_recent + ' 14:30', d_old + ' 11:00'])
            # Daily snapshot uses real endDate (d_recent), not createDate (d_old)
            hist7 = store.history(grief.key, 7, ['site'], 'ladder', 'sc')
            self.assertEqual(len(hist7), 1)
            self.assertEqual((hist7[0]['day'], hist7[0]['median']), (d_recent, 7500.0))

            app = QApplication.instance() or QApplication([])
            w = Window(store, eng)
            try:
                w.set_item(grief)
                w.history_fetched(grief, (rows, res))
                app.processEvents()
                # Default 7-day period shows only the 2-day-old completed trade
                self.assertEqual(w.completed_table.rowCount(), 1)
                self.assertEqual(w.completed_table.item(0, 0).text(), d_recent + ' 14:30')
                self.assertIn('피해 376', w.completed_table.item(0, 4).text())
                self.assertEqual(w.completed_table.item(0, 5).text(), '7,500')
            finally:
                w.close()

    def test_rare_circlet_resolves_category_not_random_name(self):
        import json
        from tempfile import TemporaryDirectory
        from model import Item, Query
        from sites import Engine, resolve_cube_fil_entry
        from store import Store

        catalog = [
            {'id': 1554, 'ko': '레어 써클릿 소서리스 스킬', 'en': 'Rare Circlet Sorceress Skill', 'rarity': 'RARE', 'aliases': ['레어 원소술사 패캐 써클릿']},
            {'id': 1555, 'ko': '레어 써클릿 달려 패캐', 'en': 'Rare Circlet FRW FCR', 'rarity': 'RARE', 'aliases': ['레어 달려 패캐 써클릿']},
            {'id': 1755, 'ko': '레어 써클릿 악마술사 스킬', 'en': 'Rare Circlet Warlock Skill', 'rarity': 'RARE', 'aliases': ['레어 워록 패캐 써클릿']},
        ]
        rare_circlet = Item(
            ko='구울관모', en='', kind='rare', base='써클릿 / Circlet',
            options=[['기괴 기술+2', '2', ''], ['달리기/걷기 속도', '20', '%'], ['시전 속도', '20', '%'], ['힘', '20', ''], ['모든 저항', '18', '']],
            raw='구울관모\n써클릿\n기괴 기술 +2 (악마술사 전용)\n달리기/걷기 속도 +20%\n시전 속도 +20%',
        )
        fid, label = resolve_cube_fil_entry(catalog, rare_circlet)
        self.assertEqual((fid, label), (1755, '레어 써클릿 악마술사 스킬'))

        # Ensure coronet/tiara/diadem listings are kept (never filtered out by '구울관모')
        api_payload = {
            'rval': {
                'data': [{
                    'id': 8801, 'd2REXGameType': 'REIGN_OF_THE_WARLOCK', 'd2REXPlatformType': 'PC',
                    'd2REXLadderType': 'LADDER', 'd2REXGameModeType': 'SOFTCORE', 'onSaleMarketType': 'SELLOFF',
                    'onSalesBasicStatus': 'IN_PROGRESS_SALE', 'amount': 50000, 'quantity': 1,
                    'createDate': '2026-12-01T12:00:00',
                    'onSalesItemBasicNameKo': '', 'onSalesItemBasicNameEn': '',
                    'onSalesItemBasicNameBaseKo': '티아라', 'onSalesItemBasicNameBaseEn': 'Tiara',
                    'fastItemListNameKo': '레어 써클릿 악마술사 스킬',
                    'onSalesItemBasicItemRarityType': 'RARE', 'onSalesItemBasicSocketCount': 0,
                    'onSalesItemOptions': json.dumps([
                        {'on_sales_item_option_is_fixed_value': 'true', 'on_sales_item_option_filter_name_ko': '기괴 기술 (악마술사 전용)',
                         'on_sales_item_option_modifier_name_ko': '기괴 기술 +$0 (악마술사 전용)',
                         'on_sales_item_option_values': [{'item_option_value_number_value': '2', 'item_option_value_range_value': '기괴 기술 +2 (악마술사 전용)'}]},
                        {'on_sales_item_option_is_fixed_value': 'true', 'on_sales_item_option_filter_name_ko': '시전 속도',
                         'on_sales_item_option_modifier_name_ko': '시전 속도 +$0%',
                         'on_sales_item_option_values': [{'item_option_value_number_value': '20', 'item_option_value_range_value': '시전 속도 +20%'}]},
                    ]),
                }]
            }
        }
        with TemporaryDirectory() as tmp:
            def fake_api(path, payload=None):
                if path == '/fast-item-list':
                    return 'ok', 200, '', {'rval': {'data': [{'id': 1755, 'ko': '레어 써클릿 악마술사 스킬', 'en': 'Rare Circlet Warlock Skill', 'itemRarityType': 'RARE', 'aliasesKo': '레어 워록 패캐 써클릿'}]}}
                return 'ok', 200, '', api_payload
            eng = Engine(Store(tmp), self.d, fetch_cube_api=fake_api)
            rows, out = eng.run(Query(rare_circlet, sites=['chaoscube'], season='ladder', mode='sc'))
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0].title, '레어 티아라')
            self.assertEqual((rows[0].options['skill_warlock_eldritch'], rows[0].options['fcr']), (2.0, 20.0))

    def test_gpt_audit_bug_regressions(self):
        from tempfile import TemporaryDirectory
        from model import Item, Listing, Query
        from pricing import item_key_rolls, score_listing, summarize_prices
        from sites import Engine, resolve_cube_fil_entry
        from store import Store

        # #2: Unique/named item must NEVER fall back to Rare/Magic category
        catalog = [{'id': 1554, 'ko': '레어 써클릿 소서리스 스킬', 'en': 'Rare Circlet Sorceress Skill', 'rarity': 'RARE', 'aliases': []}]
        griffon = Item(ko='그리폰의 눈', en="Griffon's Eye", kind='unique', base='다이어뎀 / Diadem')
        self.assertEqual(resolve_cube_fil_entry(catalog, griffon), (None, ''))

        # #6: 429 block stops all further API requests AND does not fall back to HTML
        with TemporaryDirectory() as tmp:
            api_calls = []
            html_calls = []
            def blocked_api(path, payload=None):
                api_calls.append(path)
                if path == '/fast-item-list':
                    return 'ok', 200, '', {'rval': {'data': [{'id': 569, 'ko': '슬픔', 'en': 'Grief', 'itemRarityType': 'RUNE_WORD', 'aliasesKo': ''}]}}
                return 'blocked', 429, '요청 제한', None
            def fail_html(url):
                html_calls.append(url)
                return 'ok', 200, '', ''
            eng = Engine(Store(tmp), self.d, fetch=fail_html, fetch_cube_api=blocked_api)
            grief = Item(ko='슬픔', en='Grief', kind='runeword', base='페이즈 블레이드 / Phase Blade')
            rows, res = eng.run(Query(grief, sites=['chaoscube'], season='all', mode='all', completed=True))
            self.assertEqual(rows, [])
            self.assertEqual(res['chaoscube'].status, 'blocked')
            self.assertEqual(api_calls.count('/add-item-conditions'), 1)
            self.assertEqual(html_calls, [])

        # #13 + #14 + #15: Class skills don't collide across classes, ethereal=0 penalizes ethereal item, buy/sell never average
        sor_circ = Item(ko='유령 관모', kind='rare', base='써클릿 / Circlet', ethereal=True,
                        options=[['원소술사 기술 레벨 +2', '2', ''], ['시전 속도', '20', '%']],
                        raw='유령 관모\n써클릿\n원소술사 기술 레벨 +2 (원소술사 전용)\n시전 속도 +20%')
        krolls = item_key_rolls(sor_circ)
        pal_listing = Listing('10', '레어 다이어뎀', 'https://www.chaoscube.co.kr/exchange/detail/10',
                              side='sell', season='ladder', mode='sc', price=1000, price_raw='1,000', currency='CP',
                              options={'class_skills_pal': 2.0, 'fcr': 20.0, 'ethereal': 0})
        sc_pal = score_listing(pal_listing, sor_circ, krolls)
        # Must reject incompatible class skill completely (Paladin vs Sorceress)
        self.assertIsNone(sc_pal.similarity)
        self.assertIn('다른 직업/트리 스킬', sc_pal.tier_note)
        non_eth_sor = Listing('10b', '레어 다이어뎀', 'https://www.chaoscube.co.kr/exchange/detail/10b',
                              side='sell', season='ladder', mode='sc', price=1000, price_raw='1,000', currency='CP',
                              options={'class_skills_sor': 2.0, 'fcr': 20.0, 'ethereal': 0})
        sc_eth = score_listing(non_eth_sor, sor_circ, krolls)
        self.assertLessEqual(sc_eth.similarity, 45)
        self.assertIn('무형 여부 다름', sc_eth.tier_note)

        buy_row = Listing('11', '레어 다이어뎀', 'https://www.chaoscube.co.kr/exchange/detail/11',
                          side='buy', season='ladder', mode='sc', price=100, price_raw='100', currency='CP',
                          options={'class_skills_sor': 2.0, 'fcr': 20.0, 'ethereal': 1})
        sell_row = Listing('12', '레어 다이어뎀', 'https://www.chaoscube.co.kr/exchange/detail/12',
                           side='sell', season='ladder', mode='sc', price=1000, price_raw='1,000', currency='CP',
                           options={'class_skills_sor': 2.0, 'fcr': 20.0, 'ethereal': 1})
        scores = {(r.site, r.id): score_listing(r, sor_circ, krolls) for r in (buy_row, sell_row)}
        _, est = summarize_prices([buy_row, sell_row], sor_circ, krolls, scores)
        self.assertIn('판매 1,000 CP', est)
        self.assertIn('구매 100 CP', est)
        self.assertNotIn('550 CP', est)

        # #3 + #4: listing_variant uses actual listing traits, and two rare items don't collide on run_id=0 PK
        with TemporaryDirectory() as tmp:
            store = Store(tmp)
            a = Item(ko='구울관모', kind='rare', base='써클릿 / Circlet', ethereal=True)
            b = Item(ko='유령관모', kind='rare', base='다이어뎀 / Diadem', ethereal=False)
            shared = Listing('777', '레어 티아라', 'https://www.chaoscube.co.kr/exchange/detail/777',
                             side='sell', season='ladder', mode='sc', price=5000, price_raw='5,000', currency='CP',
                             completed=True, base='티아라', posted='2026-12-01 12:00', observed='2026-12-01T12:00:00+09:00',
                             options={'ethereal': 0})
            store.record_completed(a, [shared])
            store.record_completed(b, [shared])
            self.assertEqual(len(store.history(a.key, 30, ['site'])), 1)
            self.assertEqual(len(store.history(b.key, 30, ['site'])), 1)
            self.assertEqual(store.history(a.key, 30, ['site'])[0]['variant'], '')

        # #16: skin_grammar must not mislabel 생명력 회복 / 마나 재생 / 생명력 흡수 as 생명력 / 마나
        parsed = self.d.parse_skin('질풍의 껍질\n반지\n시전 속도 +10%\n생명력 회복 +6\n마나 재생 25%\n적중당 생명력 8% 훔침')
        labels = [row[0] for row in parsed.options]
        self.assertNotIn('생명력', labels)
        self.assertNotIn('마나', labels)

    def test_traderie_rare_single_shot_and_direct_browser_link(self):
        from tempfile import TemporaryDirectory
        from urllib.parse import parse_qs, urlsplit
        from model import Item, Query
        from pricing import item_key_rolls, score_listing, summarize_prices
        from sites import ADAPTERS, Engine
        from store import Store
        import traderie as tr

        ghoul = Item(
            ko='구울 관모', en='', kind='rare', base='써클릿 / Circlet',
            options=[
                ['기괴 기술+2', '2', ''],
                ['달리기/걷기 속도', '20', '%'],
                ['시전 속도', '20', '%'],
                ['힘', '20', ''],
                ['마나', '72', ''],
                ['모든 저항', '18', ''],
            ],
            raw='구울 관모\n써클릿\n기괴 기술 +2 (악마술사 전용)\n달리기/걷기 속도 +20%\n시전 속도 +20%\n힘 +20\n마나 +72\n모든 저항 +18',
        )
        # Pre-stored base ID resolution (no /items lookup)
        self.assertEqual(tr.resolve_base_target(ghoul), ('3694218278', 'Circlet', '써클릿'))
        self.assertEqual(tr.resolve_base_target(Item(ko='강철의 작은 부적', kind='charm', base='')), ('3551993524', 'Small Charm', '작은 부적'))
        self.assertEqual(tr.resolve_base_target(Item(ko='진홍빛 주얼', kind='jewel', base='')), ('2732223103', 'Jewel', '주얼'))
        # Auto filters pick Eldritch (1547) + FCR (520)
        self.assertEqual(tr.rare_auto_filters(ghoul), [(1547, 2, '기괴 기술'), (520, 20, '패캐')])

        # Direct filtered browser link points straight to /product/3694218278 with prop_Rarity + prop_1547Min + prop_520Min
        q = Query(ghoul, sites=['traderie'], side='both', season='ladder', mode='sc', platform='pc')
        links = ADAPTERS['traderie'].links(q)
        self.assertIn('/product/3694218278', links[0].url)
        qs = parse_qs(urlsplit(links[0].url).query)
        self.assertEqual(qs.get('prop_Rarity'), ['rare'])
        self.assertEqual(qs.get('prop_1547Min'), ['2'])
        self.assertEqual(qs.get('prop_520Min'), ['20'])

        # Single-shot /listings query (ZERO /items calls, exactly 1 GET even when side='both')
        calls = []
        sample_payload = {
            'listings': [
                {
                    'id': 'tr_rare_1', 'item_id': '3694218278', 'selling': True, 'active': True, 'completed': False,
                    'created_at': '2026-12-01T12:00:00+00:00', 'updated_at': '2026-12-01T12:00:00+00:00',
                    'prices': [{'name': 'Jah Rune', 'quantity': 10, 'group': 0}],
                    'properties': [
                        {'property_id': 797, 'name': 'Rarity', 'type': 'string', 'string': 'rare'},
                        {'property_id': 800, 'name': 'Ladder', 'type': 'bool', 'bool': True},
                        {'property_id': 799, 'name': 'Mode', 'type': 'string', 'string': 'softcore'},
                        {'property_id': 798, 'name': 'Platform', 'type': 'string', 'string': 'PC'},
                        {'property_id': 1547, 'name': '+{{value}} to Eldritch Skills (Warlock Only)', 'type': 'number', 'number': 2},
                        {'property_id': 520, 'name': '+{{value}}% Faster Cast Rate', 'type': 'number', 'number': 20},
                        {'property_id': 441, 'name': '+{{value}} to All Resistances', 'type': 'number', 'number': 17},
                        {'property_id': 437, 'name': '+{{value}} to Strength', 'type': 'number', 'number': 15},
                    ],
                },
                {
                    # Magic rarity must be rejected for rare query
                    'id': 'tr_magic_bad', 'item_id': '3694218278', 'selling': True, 'active': True, 'completed': False,
                    'created_at': '2026-12-01T12:00:00+00:00', 'updated_at': '2026-12-01T12:00:00+00:00',
                    'prices': [{'name': 'Ist Rune', 'quantity': 1, 'group': 0}],
                    'properties': [
                        {'property_id': 797, 'name': 'Rarity', 'type': 'string', 'string': 'magic'},
                        {'property_id': 800, 'name': 'Ladder', 'type': 'bool', 'bool': True},
                        {'property_id': 799, 'name': 'Mode', 'type': 'string', 'string': 'softcore'},
                        {'property_id': 798, 'name': 'Platform', 'type': 'string', 'string': 'PC'},
                    ],
                },
            ]
        }
        with TemporaryDirectory() as tmp:
            store = Store(tmp)
            store.save_settings({'traderie_enabled': True})
            def fake_tr(url):
                calls.append(url)
                return 'ok', 200, '', sample_payload
            eng = Engine(store, self.d, fetch=lambda u: self.fail(u), fetch_traderie=fake_tr)
            rows, res = eng.run(q, allow_traderie=True)
            self.assertEqual(len(calls), 1)
            self.assertIn('/listings?', calls[0])
            req_qs = parse_qs(urlsplit(calls[0]).query)
            self.assertEqual(req_qs.get('item'), ['3694218278'])
            self.assertEqual(req_qs.get('prop_Rarity'), ['rare'])
            self.assertEqual(req_qs.get('prop_1547Min'), ['2'])
            self.assertEqual(req_qs.get('prop_520Min'), ['20'])
            self.assertEqual(res['traderie'].status, 'ok')
            self.assertEqual([r.id for r in rows], ['tr_rare_1'])
            self.assertEqual(rows[0].title, '레어 써클릿')
            self.assertEqual(rows[0].options.get('skill_warlock_eldritch'), 2)
            self.assertEqual(rows[0].options.get('fcr'), 20)
            self.assertEqual(rows[0].options.get('@res'), 17)
            self.assertEqual(rows[0].options.get('str'), 15)
            krolls = item_key_rolls(ghoul)
            sc = score_listing(rows[0], ghoul, krolls)
            self.assertIsNotNone(sc.similarity)
            self.assertGreaterEqual(sc.similarity, 70)
            _, est = summarize_prices(rows, ghoul, krolls, {('traderie', 'tr_rare_1'): sc})
            self.assertIn('트레더리 호가 10× Jah Rune', est)

    def test_appraisal_breakpoints_tier_cap_safeguards_and_tab(self):
        from tempfile import TemporaryDirectory
        from PySide6.QtWidgets import QApplication
        from appraisal import appraise_item
        from main import Window
        from model import Item, Listing
        from pricing import item_key_rolls, score_listing, summarize_prices
        from store import Store

        # 1) High-value 2/20/20frw/20str/18allres Warlock Rare Circlet -> jackpot
        ghoul = Item(
            ko='구울 관모', kind='rare', base='써클릿 / Circlet',
            options=[
                ['기괴 기술+2', '2', ''],
                ['달리기/걷기 속도', '20', '%'],
                ['시전 속도', '20', '%'],
                ['힘', '20', ''],
                ['마나', '72', ''],
                ['모든 저항', '18', ''],
            ],
            raw='구울 관모\n써클릿\n기괴 기술 +2 (악마술사 전용)\n달리기/걷기 속도 +20%\n시전 속도 +20%\n힘 +20\n마나 +72\n모든 저항 +18',
        )
        ap_good = appraise_item(ghoul)
        self.assertEqual(ap_good.code, 'jackpot')
        self.assertTrue(any(s.key == '@res' and s.pct == 90 for s in ap_good.stats))

        # 2) Missing 20 FCR on Circlet -> tier mismatch cap prevents 2/20 listing from scoring 70%+
        no_fcr_circ = Item(
            ko='낡은 관모', kind='rare', base='써클릿 / Circlet',
            options=[['기괴 기술+2', '2', ''], ['힘', '20', ''], ['모든 저항', '18', '']],
            raw='낡은 관모\n써클릿\n기괴 기술 +2 (악마술사 전용)\n힘 +20\n모든 저항 +18',
        )
        ap_low = appraise_item(no_fcr_circ)
        self.assertEqual(ap_low.code, 'self_use')
        self.assertIn('20패캐', ap_low.short_warning)
        listing_2_20 = Listing(
            '501', '레어 다이어뎀', 'https://www.chaoscube.co.kr/exchange/detail/501',
            side='sell', season='ladder', mode='sc', price=200000, price_raw='200,000', currency='CP',
            options={'skill_warlock_eldritch': 2.0, 'fcr': 20.0, 'str': 20.0, '@res': 18.0},
        )
        krolls = item_key_rolls(no_fcr_circ)
        sc = score_listing(listing_2_20, no_fcr_circ, krolls)
        self.assertIsNotNone(sc.similarity)
        self.assertLessEqual(sc.similarity, 50)
        self.assertIn('20패캐', sc.tier_note)
        _, est = summarize_prices([listing_2_20], no_fcr_circ, krolls, {('chaoscube', '501'): sc})
        self.assertIn('⚠', est)

        # 3) Never-Charsi safeguard: 2 sockets or eth+self-repair must NEVER be charsi_hint
        two_os_low = Item(
            ko='이상한 관모', kind='rare', base='써클릿 / Circlet', sockets=2,
            options=[['홈 있음', '2', ''], ['생명력', '15', '']],
            raw='이상한 관모\n써클릿\n홈 있음 (2)\n생명력 +15',
        )
        ap_safe = appraise_item(two_os_low)
        self.assertNotEqual(ap_safe.code, 'charsi_hint')
        self.assertTrue(ap_safe.safeguards)

        # 4) Named breakpoint: Spirit 32 FCR vs 35 FCR listing capped <= 52
        sp32 = Item(ko='영혼', en='Spirit', kind='runeword', base='모너크 / Monarch',
                    options=[['시전 속도', '32', '%'], ['마나', '105', '']])
        sp35_row = Listing('601', '영혼', 'https://www.chaoscube.co.kr/exchange/detail/601',
                           side='sell', season='ladder', mode='sc', price=5000, price_raw='5,000', currency='CP',
                           options={'fcr': 35.0, 'mana': 105.0})
        sc_sp = score_listing(sp35_row, sp32, item_key_rolls(sp32))
        self.assertLessEqual(sc_sp.similarity, 52)
        self.assertIn('35패캐', sc_sp.tier_note)

        # 5) GUI 5th tab ('아이템 판별') renders badge, reasons, and stat-vs-max table
        app = QApplication.instance() or QApplication([])
        with TemporaryDirectory() as tmp:
            w = Window(Store(tmp))
            try:
                self.assertEqual(w.tabs.count(), 5)
                self.assertEqual(w.tabs.tabText(2), '아이템 판별')
                w.set_item(ghoul)
                w.tabs.setCurrentWidget(w.appraisal_page)
                app.processEvents()
                self.assertIn('득템', w.appr_badge.text())
                self.assertGreaterEqual(w.appr_table.rowCount(), 5)
                self.assertIn('[티어 다름:', w.listing_title(listing_2_20, sc))
            finally:
                w.close()

    def test_gpt_v14_22_audit_regressions(self):
        from tempfile import TemporaryDirectory
        from PySide6.QtWidgets import QApplication
        from appraisal import appraise_item, detect_slot, listing_tier_gap
        from main import Window
        from model import Item, Listing, Query
        from pricing import item_key_rolls, score_listing
        from store import Store
        import traderie as tr

        # #2: "Shimmering Small Charm of Vita" must detect small_charm (NEVER ring!) -> jackpot
        sc_5_20 = Item(ko='', en='Shimmering Small Charm of Vita', kind='charm', base='Small Charm',
                       options=[['All Resistances', '5', ''], ['Life', '20', '']])
        self.assertEqual(detect_slot(sc_5_20)[0], 'small_charm')
        self.assertEqual(appraise_item(sc_5_20).code, 'jackpot')

        # #3: English skill modifiers must be recognized (Sorceress 2/20 circlet -> tradeable/jackpot)
        en_circ = Item(ko='', en='Havoc Circlet', kind='rare', base='Circlet',
                       options=[['+2 to Sorceress Skill Levels', '2', ''], ['+20% Faster Cast Rate', '20', '%']])
        self.assertIn(appraise_item(en_circ).code, ('tradeable', 'jackpot'))

        # #4: Tri-res boots (10 FHR + 40/40/40 res + 9 dex + 25 MF) without FRW must NOT be charsi_hint
        tri_boots = Item(ko='영혼의 발걸음', kind='rare', base='배틀 부츠 / Battle Boots',
                         options=[['타격 회복 속도', '10', '%'], ['화염 저항', '40', '%'], ['냉기 저항', '40', '%'],
                                  ['번개 저항', '40', '%'], ['민첩', '9', ''], ['매직 아이템 발견', '25', '%']])
        self.assertEqual(appraise_item(tri_boots).code, 'tradeable')

        # #5: Crafted blood gloves (20 IAS + 10 CB + 3 LL + 20 life + 15 str + 15 dex) -> jackpot
        blood_gloves = Item(ko='피의 손아귀', kind='other', base='뱀파이어본 글러브 / Vampirebone Gloves',
                            options=[['공격 속도', '20', '%'], ['강타 확률', '10', '%'], ['생명력 흡수', '3', '%'],
                                     ['생명력', '20', ''], ['힘', '15', ''], ['민첩', '15', '']])
        self.assertEqual(appraise_item(blood_gloves).code, 'jackpot')

        # #6: 3/20/3frw SC and 10/76/7frw GC -> jackpot
        sc_3_20_3 = Item(ko='섬세한 작은 부적', kind='charm', base='작은 부적 / Small Charm',
                         options=[['최대 피해', '3', ''], ['명중률', '20', ''], ['달리기/걷기 속도', '3', '%']])
        gc_10_76_7 = Item(ko='예리한 거대 부적', kind='charm', base='거대 부적 / Grand Charm',
                          options=[['최대 피해', '10', ''], ['명중률', '76', ''], ['달리기/걷기 속도', '7', '%']])
        self.assertEqual(appraise_item(sc_3_20_3).code, 'jackpot')
        self.assertEqual(appraise_item(gc_10_76_7).code, 'jackpot')

        # #7: 15 IAS / 15 max dmg and 15 IAS / 30 light res jewels -> jackpot
        j_15_15 = Item(ko='열정의 주얼', kind='jewel', options=[['공격 속도', '15', '%'], ['최대 피해', '15', '']])
        j_15_30lr = Item(ko='열정의 주얼', kind='jewel', options=[['공격 속도', '15', '%'], ['번개 저항', '30', '%']])
        self.assertEqual(appraise_item(j_15_15).code, 'jackpot')
        self.assertEqual(appraise_item(j_15_30lr).code, 'jackpot')

        # #8: Crafted 20 FCR amulet shows max 20% (not 10%); magic +3 shows max +3
        craft_amu = Item(ko='마력의 목걸이', kind='other', base='목걸이 / Amulet',
                         options=[['원소술사 기술 레벨 +2', '2', ''], ['시전 속도', '20', '%']])
        ap_ca = appraise_item(craft_amu)
        fcr_stat = next(s for s in ap_ca.stats if s.key == 'fcr')
        self.assertIn('20%', fcr_stat.range_text)

        # #9: Low-roll Enigma / Griffon's Eye stay tradeable (never self_use)
        enigma_750 = Item(ko='수수께끼', en='Enigma', kind='runeword', base='메이지 플레이트 / Mage Plate',
                          options=[['추가 방어력', '750', '']])
        self.assertEqual(appraise_item(enigma_750).code, 'tradeable')

        # #10: Omitted listing sockets must NOT trigger 0-1 socket tier gap against a 2-socket circlet
        my_2os = Item(ko='왕관', kind='rare', base='써클릿 / Circlet', sockets=2,
                      options=[['기괴 기술+2', '2', ''], ['시전 속도', '20', '%'], ['소켓', '2', '']])
        omitted_sock_row = Listing('701', '레어 써클릿', 'https://example.com/1',
                                   options={'skill_warlock_eldritch': 2.0, 'fcr': 20.0})
        self.assertIsNone(listing_tier_gap(omitted_sock_row, my_2os))

        # #11 + #12: Cold +45 life GC vs Lightning +45 life GC must NOT score 100% (incompatible skill trees!)
        ltng_gc = Item(ko='번개 거대 부적', kind='charm', base='거대 부적 / Grand Charm',
                       options=[['번개 기술 +1 (원소술사 전용)', '1', ''], ['생명력', '45', '']])
        cold_gc_row = Listing('702', '냉기 스킬참', 'https://example.com/2',
                              options={'skill_sor_cold': 1.0, 'life': 45.0})
        sc_gc = score_listing(cold_gc_row, ltng_gc, item_key_rolls(ltng_gc))
        self.assertIsNone(sc_gc.similarity)
        self.assertIn('다른 직업/트리 스킬', sc_gc.tier_note)

        # #14: CTA 6 BO vs 5 BO listing hits tier cap <= 52
        cta6 = Item(ko='소집', en='Call to Arms', kind='runeword', base='크리스탈 소드 / Crystal Sword',
                    options=[['전투 지시', '6', '']])
        cta5_row = Listing('703', '소집', 'https://example.com/3', options={'oskill:Battle Orders': 5.0})
        sc_cta = score_listing(cta5_row, cta6, item_key_rolls(cta6))
        self.assertLessEqual(sc_cta.similarity, 52)
        self.assertIn('6오더', sc_cta.tier_note)

        # #15: Named Traderie listing with property_id 510 (ED 190) must NOT be deleted by roll_labels
        titans = Item(ko='타이탄의 복수', en="Titan's Revenge", kind='unique')
        q_tit = Query(titans, sites=['traderie'], side='sell', season='ladder', mode='sc', platform='pc')
        payload_tit = {'listings': [{
            'id': 'tit1', 'item_id': '1234', 'selling': True, 'active': True, 'completed': False,
            'created_at': '2026-12-01T00:00:00+00:00', 'updated_at': '2026-12-01T00:00:00+00:00',
            'properties': [
                {'property_id': 800, 'name': 'Ladder', 'type': 'bool', 'bool': True},
                {'property_id': 799, 'name': 'Mode', 'type': 'string', 'string': 'softcore'},
                {'property_id': 798, 'name': 'Platform', 'type': 'string', 'string': 'PC'},
                {'property_id': 510, 'name': '+{{value}}% Enhanced Damage', 'type': 'number', 'number': 190},
            ],
        }]}
        parsed_tit, _, _ = tr.listings(payload_tit, q_tit, '1234', 'sell', '2026-12-01T00:00:00+00:00')
        self.assertEqual(parsed_tit[0].options.get('ed'), 190)

        # #16: Max-only user filter ('fcr', None, 10) must suppress auto prop_520Min=20
        q_max = Query(en_circ, sites=['traderie'], filters=[('fcr', None, 10)])
        lq = tr.listing_query(q_max, '3694218278', 'sell', rare_mode=True)
        self.assertNotIn('prop_520Min', lq)
        self.assertEqual(lq.get('prop_520Max'), 10)

        # #17: Individual skill '전투의 함성' (Battle Cry) must NOT become Warcries tree filter 406
        slayer = Item(ko='야만 투구', kind='rare', base='슬레이어 가드 / Slayer Guard',
                      options=[['전투의 함성 +3 (야만용사 전용)', '3', '']])
        self.assertFalse(any(pid == 406 for pid, _, _ in tr.rare_auto_filters(slayer)))

        # #18: +9 max dmg jewel vs +9 min dmg listing must NOT collide on 'dmg'
        j_max = Item(ko='주얼', kind='jewel', options=[['최대 피해', '9', '']])
        j_min_row = Listing('704', '주얼', 'https://example.com/4', options={'min_dmg': 9.0})
        self.assertIsNone(score_listing(j_min_row, j_max, item_key_rolls(j_max)).similarity)

        # #19: User-edited item.options overrides stale option_checks
        grief_edited = Item(
            ko='슬픔', en='Grief', kind='runeword', base='페이즈 블레이드 / Phase Blade',
            options=[['공격 속도', '40', '%'], ['피해', '380', '']],
            option_checks={'ias': {'status': 'variable', 'value': 32, 'unit': '%'}},
        )
        ap_ge = appraise_item(grief_edited)
        ias_s = next(s for s in ap_ge.stats if s.key == 'ias')
        self.assertEqual(ias_s.value_text, '40%')

        # #20 + #21: Sockets/ethereal edits bump item_gen; clear_image() does NOT show previous last_query appraisal
        app = QApplication.instance() or QApplication([])
        with TemporaryDirectory() as tmp:
            w = Window(Store(tmp))
            try:
                w.set_item(en_circ)
                g0 = w.item_gen
                w.sockets.setValue(2)
                self.assertGreater(w.item_gen, g0)
                g1 = w.item_gen
                w.eth.setChecked(True)
                self.assertGreater(w.item_gen, g1)
                w.last_query = Query(en_circ)
                w.clear_image()
                self.assertEqual(w.appr_slot.text(), '아이템 없음')
            finally:
                w.close()

        # V15 affix capacity summary: Rare equip=6, Rare jewel=4, Generic jewel=2/4, Magic/Charm=2 (with compound note), Crafted=fixed 3~4 + 4
        self.assertIn('최대 6접사', appraise_item(en_circ).slot_label)
        self.assertTrue(any(tag == '접사 수' and '최대 6접사' in txt for tag, txt in appraise_item(en_circ).reasons))
        rare_j = Item(ko='피의 주얼', kind='rare', base='주얼 / Jewel',
                      options=[['타격 회복 속도', '7', '%'], ['힘', '9', ''], ['민첩', '9', ''], ['화염 저항', '30', '%']])
        self.assertIn('최대 4접사', appraise_item(rare_j).slot_label)
        generic_j = Item(ko='주얼', kind='jewel',
                         options=[['타격 회복 속도', '7', '%'], ['힘', '9', ''], ['민첩', '9', ''], ['화염 저항', '30', '%']])
        self.assertIn('매직 2 / 레어 4접사', appraise_item(generic_j).slot_label)
        self.assertIn('최대 2접사', appraise_item(sc_3_20_3).slot_label)
        self.assertTrue(any('복합 접사 포함' in txt for _, txt in appraise_item(sc_3_20_3).reasons))
        self.assertIn('고정 3~4 + 랜덤 최대 4접사', appraise_item(blood_gloves).slot_label)

        # V15 Korean D2 community slang aliases & manual name search without screenshot
        for slang, expected_ko, expected_en, expected_kind in (
            ('구탄', '거인의 복수', "Titan's Revenge", 'unique'),
            ('신탄', '천둥일격', 'Thunderstroke', 'unique'),
            ('구라세', '라이트세이버', 'Lightsabre', 'unique'),
            ('신라세', '푸른 서슬', 'Azurewrath', 'unique'),
            ('구교복', '독사마술사의 가죽', 'Skin of the Vipermagi', 'unique'),
            ('신교복', '오르무스의 장포', "Ormus' Robes", 'unique'),
            ('뱀파장', '드라쿨의 손아귀', "Dracul's Grasp", 'unique'),
            ('오거장', '강철찢개', 'Steelrend', 'unique'),
            ('발카링', '불카토스의 결혼반지', "Bul-Kathos' Wedding Band", 'unique'),
            ('하이로드', '대군주의 진노', "Highlord's Wrath", 'unique'),
            ('자카럼', '자카룸의 전령', 'Herald of Zakarum', 'unique'),
            ('코아', '시대의 왕관', 'Crown of Ages', 'unique'),
            ('사종', '사신의 종소리', "The Reaper's Toll", 'unique'),
            ('명굴', '명예의 굴레', 'Chains of Honor', 'runeword'),
            ('죽숨', '죽어가는 자의 숨결', 'Breath of the Dying', 'runeword'),
            ('망명', '추방', 'Exile', 'runeword'),
            ('마소', '마지막 소원', 'Last Wish', 'runeword'),
            ('꺼불', '꺼져가는 불길', 'Flickering Flame', 'runeword'),
            ('고무장갑', '안수', 'Laying of Hands', 'set'),
            ('길리엄', '기욤의 얼굴', "Guillaume's Face", 'set'),
            ('냉파참', '추위의 파열', 'Cold Rupture', 'unique'),
        ):
            hits, _ = self.d.find(slang)
            self.assertEqual(len(hits), 1, f'slang={slang} hits={hits}')
            self.assertEqual((hits[0][0], hits[0][1], hits[0][2]), (expected_kind, expected_ko, expected_en))

        # Manual typing '구탄' then immediately calling search() maps it before querying,
        # and switching to '신탄' clears stale base/options/filters (GPT V15 #2)
        with TemporaryDirectory() as tmp:
            w = Window(Store(tmp))
            try:
                w.set_item(Item(
                    ko='거인의 복수', en="Titan's Revenge", kind='unique',
                    base='세레모니얼 재벌린 / Ceremonial Javelin', ethereal=True, sockets=1,
                    options=[['피해 증가', '190', '%']],
                ))
                w.filters = [('ed', 180.0, None)]
                w.show_filters()
                w.ko.setText('신탄')
                captured = []
                w.start_work = lambda fn, done, err: captured.append(w.read_item())
                w.search()
                self.assertEqual(len(captured), 1)
                self.assertEqual((captured[0].ko, captured[0].en, captured[0].kind), ('천둥일격', 'Thunderstroke', 'unique'))
                self.assertEqual(captured[0].base, '')
                self.assertEqual(captured[0].options, [])
                self.assertEqual(captured[0].sockets, 0)
                self.assertFalse(captured[0].ethereal)
                self.assertEqual(w.filters, [])
                self.assertEqual(w.filter_list.count(), 0)
            finally:
                w.close()

    def test_v15_gpt_audit_regressions(self):
        from tempfile import TemporaryDirectory
        from PySide6.QtWidgets import QApplication
        from appraisal import appraise_item
        from main import Window
        from model import Item
        from pricing import item_key_rolls, _item_option_map
        from store import Store
        import traderie as tr

        # #1: Exact base-item names must NOT hijack as Unique aliases
        for base_ko in ('메쉬 아머', '러셋 아머', '본위브 부츠', '샤크스킨 부츠', '메쉬 부츠', '그림 헬름', '데몬하이드 벨트', '스캐럽 부츠'):
            parsed = self.d.parse(f'{base_ko}\n방어력: 210\n홈 있음 (3)')
            self.assertNotEqual(parsed.kind, 'unique', f'{base_ko} hijacked as unique: {parsed}')
            hits, _ = self.d.find(base_ko)
            self.assertFalse(any(h[0] == 'unique' for h in hits), f'{base_ko} resolved to unique: {hits}')
        # Disambiguated aliases still map cleanly
        self.assertEqual(self.d.find('유닉메쉬')[0][0][2], 'Shaftstop')
        self.assertEqual(self.d.find('유닉러셋')[0][0][2], "Skullder's Ire")

        # #3: Korean/English skill tree lines with numeric bonus map to exact tree key & Traderie pid
        pal_gc = Item(ko='거대 부적', kind='magic', base='거대 부적 / Grand Charm',
                      options=[['전투 기술 +1 (성기사 전용)', '1', ''], ['생명력', '45', '']])
        self.assertEqual(_item_option_map(pal_gc)[0].get('skill_pal_combat'), 1.0)
        self.assertTrue(any(pid == 443 for pid, _, _ in tr.rare_auto_filters(pal_gc)))

        # #4: Ormus' Robes distinct Fire/Cold/Lightning skill damage must NOT collapse to generic dmg
        ormus = Item(
            ko='오르무스의 장포', en="Ormus' Robes", kind='unique',
            options=[
                ['화염 기술 피해 +10%', '10', '%'],
                ['냉기 기술 피해 +11%', '11', '%'],
                ['번개 기술 피해 +15%', '15', '%'],
            ],
        )
        ormus_rolls = {r.key: r.value for r in item_key_rolls(ormus)}
        self.assertEqual(ormus_rolls.get('passive_fire_mastery'), 10.0)
        self.assertEqual(ormus_rolls.get('passive_cold_mastery'), 11.0)
        self.assertEqual(ormus_rolls.get('passive_ltng_mastery'), 15.0)

        # #5: Eschuta's class_sor alias preserved & CTA preserves Battle Cry alongside Battle Orders/Command
        eschuta = Item(
            ko='에슈타의 성미', en="Eschuta's Temper", kind='unique',
            options=[['원소술사 기술 +3', '3', ''], ['번개 기술 피해 +20%', '20', '%']],
        )
        eschuta_rolls = {r.key: r.value for r in item_key_rolls(eschuta)}
        self.assertEqual(eschuta_rolls.get('class_skills_sor'), 3.0)
        self.assertEqual(eschuta_rolls.get('passive_ltng_mastery'), 20.0)
        cta = Item(
            ko='소집', en='Call to Arms', kind='runeword',
            options=[['전투 지시', '6', ''], ['전투 명령', '6', ''], ['전투의 함성', '4', '']],
        )
        cta_rolls = {r.key: r.value for r in item_key_rolls(cta)}
        self.assertEqual(cta_rolls.get('oskill:Battle Orders'), 6.0)
        self.assertEqual(cta_rolls.get('oskill:Battle Command'), 6.0)
        self.assertEqual(cta_rolls.get('oskill:Battle Cry'), 4.0)

        # #6: Clearing all option rows in GUI must NOT resurrect stale option_checks
        app = QApplication.instance() or QApplication([])
        with TemporaryDirectory() as tmp:
            w = Window(Store(tmp))
            try:
                w.set_item(Item(
                    ko='슬픔', en='Grief', kind='runeword',
                    options=[['공격 속도', '40', '%'], ['피해', '395', '']],
                    option_checks={'ias': {'status': 'variable', 'value': 40, 'unit': '%'}},
                ))
                w.opt.setRowCount(0)
                cleared = w.read_item()
                self.assertEqual(cleared.options, [])
                self.assertEqual(cleared.option_checks, {})
                self.assertEqual(_item_option_map(cleared)[0], {})
            finally:
                w.close()

        # #7: Regenerate Mana % must NOT overwrite +Mana flat roll
        caster_ammy = self.d.parse('\n'.join([
            'Doom Collar', 'Amulet', 'Required Level: 89',
            '+2 to Sorceress Skill Levels', '+20% Faster Cast Rate',
            '+110 to Mana', 'Regenerate Mana 10%',
        ]))
        opts_by_label = {k: v for k, v, _ in caster_ammy.options}
        self.assertEqual(opts_by_label.get('마나'), '110')
        self.assertEqual(opts_by_label.get('마나 재생'), '10')
        self.assertEqual(_item_option_map(caster_ammy)[0].get('mana'), 110.0)

        # #8: Rarity/craft/base/class-vs-tree max roll accuracy
        # Magic Circlet max sockets = 2 (100%), Magic Amulet whole-class skills = +2, Caster Amulet mana max = 110, Magic Jewel max_dmg = 30
        mag_circ = Item(ko='매직 서클릿', kind='magic', base='서클릿 / Circlet', sockets=2,
                        options=[['시전 속도', '20', '%'], ['홈 있음', '2', '']])
        ap_mc = appraise_item(mag_circ)
        sock_stat = next(s for s in ap_mc.stats if s.key == 'sockets')
        self.assertIn('2', sock_stat.range_text)
        self.assertEqual(sock_stat.pct, 100)

        mag_ammy = Item(ko='아마존 목걸이', kind='magic', base='목걸이 / Amulet',
                        options=[['아마존 기술 +2', '2', ''], ['매찬', '50', '%']])
        ap_ma = appraise_item(mag_ammy)
        sk_stat = next(s for s in ap_ma.stats if s.key.startswith('class_skills'))
        mf_stat = next(s for s in ap_ma.stats if s.key == 'mf')
        self.assertIn('~2', sk_stat.range_text)
        self.assertEqual(sk_stat.pct, 100)
        self.assertIn('50', mf_stat.range_text)
        self.assertEqual(mf_stat.pct, 100)

        caster_ammy_item = Item(
            ko='캐스터 목걸이', kind='crafted', base='목걸이 / Amulet',
            options=[['원소술사 기술 +2', '2', ''], ['시전 속도', '20', '%'], ['마나', '110', ''], ['마나 재생', '10', '%']],
        )
        ap_ca = appraise_item(caster_ammy_item)
        mana_stat = next(s for s in ap_ca.stats if s.key == 'mana')
        self.assertIn('110', mana_stat.range_text)
        self.assertEqual(mana_stat.pct, 100)

        mag_jewel = Item(ko='매직 주얼', kind='magic', base='주얼 / Jewel',
                         options=[['최대 피해', '30', '']])
        ap_mj = appraise_item(mag_jewel)
        md_stat = next(s for s in ap_mj.stats if s.key == 'max_dmg')
        self.assertIn('30', md_stat.range_text)
        self.assertEqual(md_stat.pct, 100)

        # #9: Magic Jewel with 'of Fervor' and kind='other' must NEVER be misclassified as crafted
        fervor_j = Item(ko='Bright Jewel of Fervor', en='Bright Jewel of Fervor', kind='other', base='주얼 / Jewel',
                        options=[['공격 속도', '15', '%'], ['명중률', '100', '']])
        self.assertNotIn('크래프트', appraise_item(fervor_j).slot_label)

        # #10: English non-affix headers excluded from observed affix count
        en_ring = Item(ko='Rare Ring', kind='rare', base='반지 / Ring',
                       options=[['Required Level', '66', ''], ['Required Strength', '0', ''], ['시전 속도', '10', '%'], ['힘', '20', '']],
                       raw='\n'.join(['Chaos Band', 'Ring', 'Required Level: 66', 'Required Strength: 0', '+10% Faster Cast Rate', '+20 to Strength']))
        self.assertTrue(any('현재 2줄 인식' in txt for tag, txt in appraise_item(en_ring).reasons if tag == '접사 수'))

        # #11: Defense affix retained on charms (e.g. +30 Defense / +20 Life SC)
        def_sc = Item(ko='작은 부적', kind='magic', base='작은 부적 / Small Charm',
                      options=[['방어력', '30', ''], ['생명력', '20', '']])
        self.assertTrue(any('현재 2줄 인식' in txt for tag, txt in appraise_item(def_sc).reasons if tag == '접사 수'))


if __name__ == '__main__':
    unittest.main()
