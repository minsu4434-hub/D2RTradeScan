import unittest
from PIL import Image, ImageDraw
from model import Dictionary
from ocr_rows import Reading, bands, clean_header, filter_rune, group_rows, header_result, row_body, rune_sequence, stat_reading


def r(text, y=10, variant=0, tone=''):
    return Reading(text,(1,y,199,y+10),variant,tone)


class KoreanOCRRowsTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.d=Dictionary()

    def test_positions_not_string_or_key(self):
        gs=group_rows([r('생명력 +9',30),r('생명력 +9',10),r('생명릭 +9',31,1)])
        self.assertEqual([len(g) for g in gs],[1,2])

    def test_losing_title_does_not_consume_first_option(self):
        it=self.d.parse('홈이 있는 아이템에 삽입 가능\n요구 레벨: 18\n공격 속도 +15%',title_limit=0)
        self.assertFalse(it.ko)
        self.assertEqual(it.level,18)
        self.assertIn(['공격 속도','15','%'],it.options)

    def test_filter_base(self):
        name=clean_header('◆〔고급〕 발록 블레이드 **')
        self.assertEqual(name,'발록 블레이드')
        it=self.d.parse(name+'\n요구 레벨: 53', title_limit=1)
        self.assertEqual((it.kind,it.level),('base',53))

    def test_rune_overlay_with_footer(self):
        t=filter_rune('〈24) 이스트 룬[2+사파=굴]',self.d)
        self.assertEqual(t[1],'이스트 룬')
        self.assertIsNone(filter_rune('이상한 른 (20)',self.d))
        a=header_result([[r('이스트 른(24)',10,tone='orange'),r('홈이 있는 아이템에 삽입 가능',25)]],self.d)
        self.assertEqual(a[1],('rune','이스트룬'))

    def test_gold_alone_not_runeword(self):
        self.assertIsNone(rune_sequence('랄티르탈솔',self.d.game))
        self.assertEqual(rune_sequence("'랄티르탈솔'",self.d.game)[1],'통찰')
        a=header_result([[r("'랄티르탈솔'",10,tone='unique'),r('요구 레벨: 27',24)]],self.d)
        self.assertIsNone(a)

    def test_magic_charm_with_affix_and_jewel_title(self):
        a=header_result([[r('활기의 석류석 작은 부적',10,tone='blue'),r('소지품에 보관 시 보너스 획득',24)]],self.d)
        self.assertEqual(a[1],('charm','활기의석류석작은부적'))
        b=header_result([[r('씁쓸한 눈',10,tone='yellow'),r('홈이 있는 아이템에 삽입 가능',24)]],self.d)
        self.assertEqual(b[1],('jewel','씁쓸한눈'))

    def test_signed_numeric_conflict_does_not_flip(self):
        line=r('화염 저항 -12%')
        choice=row_body([line,*(r('화염 저항 +12%',10,i) for i in range(1,4))],0)
        self.assertEqual(choice,line)
        self.assertIsNone(stat_reading('적의 화염 저항 -12%'))
        self.assertIsNone(stat_reading('공격 속도 +15'))

    def test_aligned_reading_fills_missing_line(self):
        self.assertIsNone(row_body([r('민첩 +4',10,1)],0))
        self.assertEqual(row_body([r('민첩 +4',10,1),r('민첩 +4',10,2)],0).text,'민첩 +4')
        self.assertIsNone(row_body([r('민첩 +4',10,1),r('민첩 +9',10,5)],0))

    def test_blue_text_y_projection(self):
        im=Image.new('RGB',(100,65),(18,18,18)); pen=ImageDraw.Draw(im)
        for y in (7,26,44):
            for x in (24,32,40,48,56): pen.rectangle((x,y,x+2,y+7),fill=(40,45,199))
        self.assertEqual(len(bands(im,8)),3)


if __name__=='__main__':
    unittest.main()
