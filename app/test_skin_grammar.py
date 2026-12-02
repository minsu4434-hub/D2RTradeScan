import unittest
from model import Dictionary, option_key
from skin_grammar import title_core

class SkinGrammarTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls): cls.d=Dictionary()

    def test_decorated_subtitle_and_real_socket(self):
        text="E7q\n(어떤 필터 별칭)\n◆〔영혼〕 ☆\n시전 25~35% / 마나 89~112\n(룬어용) 모너크【⑤】 139E\n'탈주울오르트앰'\n시전 속도 +33%\n홈 있음 (4)\n가격 5자"
        a=self.d.parse_skin(text)
        self.assertEqual((a.ko,a.kind,a.base,a.sockets),('영혼','runeword','모너크 / Monarch',4))
        self.assertIn(['시전 속도','33','%'],a.options)
        self.assertTrue(any('⑤' in s for s in a.annotations))
        self.assertTrue(any('25~35' in s for s in a.annotations))
        self.assertFalse(any(x[1] in ('5','25','35','89','112','139') for x in a.options))
        self.assertEqual(text,a.raw)

    def test_full_shape_does_not_equal_substring(self):
        a=self.d.parse_skin('슬픔\n콜로서스 블레이드 [6]\n화염 피해 5→30 추가\n악마에게 주는 피해 +163% (캐릭터 레벨에 비례)\n적의 독 저항 -24%\n피해 +379\n값싼 방어력 1500 판매\n홈 있음 (5)')
        rows={x[0]:x[1:] for x in a.options}
        self.assertEqual(rows['화염 피해 추가'],['5–30',''])
        self.assertEqual(rows['악마에게 주는 피해 (캐릭터 레벨에 비례)'],['163','%'])
        self.assertEqual(rows['적의 독 저항'],['-24','%'])
        self.assertEqual(rows['피해'],['379',''])
        self.assertIn('값싼 방어력 1500 판매',a.annotations)
        self.assertNotEqual(option_key('적의 독 저항'), 'poison_res')
        self.assertEqual(a.option_checks['passive_pois_pierce']['value'],24)

    def test_ambiguity_and_boundary(self):
        a=self.d.parse_skin('전용 캐릭터 5자\n영혼\n방어력: 150\n모너크[4]\n홈 있음 (4)')
        self.assertFalse(a.base)
        self.assertEqual(title_core('무한의 공간을 좋아함',self.d.game),None)
        self.assertEqual(title_core('(깊은 고뇌)',self.d.game),None)
        self.assertEqual(title_core('**Crystal Sword [TC 24]**',self.d.game), 'Crystal Sword')
        self.assertIsNone(title_core('워 햇 어비스 그레이트 헬름',self.d.game))

    def test_rune_and_body_suffix_are_not_rolled_options(self):
        a=self.d.parse_skin('30) 베르 룬 ◆\n수량: 3/20\n숨은공속 24%\n방어력: 138 [100~148]')
        self.assertEqual((a.ko,a.kind,a.quantity),('베르 룬','rune',3))
        self.assertIn(['방어력','138',''],a.options)
        self.assertNotIn(['공격 속도','24','%'],a.options)
        self.assertNotIn('숨은공속 24%',a.raw.split('필터 주석')[-1] if '필터 주석' in a.raw else '')
