"""Game-dictionary regressions: no network or screenshot dependence."""
from dataclasses import asdict
import unittest
from game_data import Spec, match_stat
from model import Dictionary, Item, Query, data_warnings, item_rolls, option_key
from traderie import listing_query, listings, roll_filters
from test_traderie import row


class TestGameData(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.d = Dictionary()

    def test_source_coverage_and_manual_lookup(self):
        g=self.d.game
        self.assertEqual(set(g.layers),{'rotw','base'})
        self.assertGreater(len(g.named),600)
        self.assertGreater(len(g.all_bases),500)
        self.assertEqual(self.d.find('섬뜩한 얼굴')[0][0][2],'The Face of Horror')
        self.assertEqual(self.d.find('벡스 룬',kind='rune')[0][0][2],'Vex Rune')

    def test_rare_name_type_restrictions(self):
        correct=self.d.parse('그람자의 탑\n0비술 고문서 [142e213이\n방어력: 100')
        self.assertEqual((correct.ko,correct.kind,correct.en),('그림자의 탑','rare',''))
        self.assertEqual(correct.options,[['방어력','100','']])
        for code in ('rin','crs'):
            self.assertIsNone(self.d.game.rare_title('그람자의 탑',code,True))

    def test_magic_name_grammar_and_illegal_affix(self):
        for title,base,kind in [('강철의 크리스탈 소드','Crystal Sword','magic'),('민첩의 우수한 작은 부적','Small Charm','charm')]:
            item=self.d.parse(title+'\n요구 레벨: 21',{title:'blue'})
            self.assertEqual((item.kind,item.ko),(kind,title))
            self.assertIn(base,item.base or item.en)
        title='알수없는 크리스탈 소드'
        self.assertNotEqual(self.d.parse(title+'\n한손 피해: 5 - 15',{title:'blue'}).kind,'magic')

    def test_fixed_template_and_set_level(self):
        item=self.d.parse('탈 라샤의 보호\n래커드 플레이트\n방어력: 925\n요구 레벨. 11\n마법 아이템 발견 확률 80% 증가')
        self.assertEqual(item.level,71)
        self.assertIn(['방어력','925',''],item.options)
        self.assertEqual(item.option_checks['mf']['value'],88)
        self.assertNotIn('fcr',item_rolls(item))
        self.assertEqual(Item(**asdict(item)),item)

    def test_signed_variable_boundary_and_invalid_ocr(self):
        head='잠복하는 추위의 파열\n거대 부적\n'
        for value in (-90,-75,-70):
            rec=self.d.parse(head+f'냉기 저항 {value}%').option_checks['cold_res']
            self.assertEqual((rec['status'],rec['value']),('variable',value))
        item=self.d.parse(head+'냉기 저항 -95%')
        rec=item.option_checks['cold_res']
        self.assertEqual((rec['status'],rec['observed'],rec['value']),('out_of_range',-95,None))
        self.assertIn(-75,rec['candidates'])
        self.assertNotIn('cold_res',[option_key(x[0]) for x in item.options])
        self.assertIn('허용 -90~-70%',data_warnings(item)[0])

    def test_runeword_does_not_confuse_total_def_or_dynamic_stat(self):
        text='수수께끼\n메이지 플레이트\n방어력: 1013\n방어력 +163\n달리기/걷기 속도 +나5%\n마법 아이템 발견 확률 92% 증가 (캐릭터 레벨에 비례)'
        item=self.d.parse(text)
        self.assertEqual(item.option_checks['bonus_def']['candidates'],[763])
        self.assertIn(['방어력','1013',''],item.options)
        self.assertIn(['달리기/걷기 속도','45','%'],item.options)
        self.assertNotIn('mf',item.option_checks)
        self.assertNotIn('mf',item_rolls(item))
        item=self.d.parse(text.replace('방어력 +163','방어력 +751\n방어력 +760'))
        self.assertEqual(item.option_checks['bonus_def']['status'],'ambiguous')
        self.assertNotIn('751',[r[1] for r in item.options])

    def test_prop_bounds_only_for_verified_variable_option(self):
        item=self.d.parse('수수께끼\n메이지 플레이트\n방어력 +773\n달리기/걷기 속도 +45%')
        q=Query(item,filters=[('frw',45,45),('skills',2,2),('bonus_def',773,775),('def',1000,1100)])
        params = listing_query(q,'3673698610','sell')
        self.assertEqual(roll_filters(q),[('bonus_def',773,775)])
        self.assertEqual({k:v for k,v in params.items() if k.startswith('prop_')},{'prop_399Min':773,'prop_399Max':775})
        bad=Query(item,filters=[('bonus_def',163,775),('bonus_def',763.5,None),('bonus_def',775,750)])
        self.assertEqual(roll_filters(bad),[])
        q.ignore_options=True
        self.assertNotIn('prop_399Min',listing_query(q,'3673698610','sell'))
        gheed=Query(self.d.parse('기드의 행운\n거대 부적'),filters=[('mf',38,40)])
        self.assertEqual(listing_query(gheed,'3792129580','sell')['prop_461Min'],38)
        oculus=Query(Item(ko='망울',en='The Oculus',kind='unique'),filters=[('mf',50,50)])
        self.assertNotIn('prop_461Min',listing_query(oculus,'2181188084','sell'))

    def test_typed_defense_roll_not_total_defense(self):
        q=Query(Item(ko='수수께끼',en='Enigma',kind='runeword'))
        r=row('defTest',item='3673698610')
        r['properties']+= [{'name':'Defense','type':'number','number':1013},
                           {'name':'+{{value}} Defense','type':'number','number':763}]
        found,_,_=listings({'listings':[r]},q,'3673698610','sell','2026-12-01T16:00:00Z')
        self.assertEqual(found[0].options['bonus_def'],763)
        r['properties'].pop()
        found,_,_=listings({'listings':[r]},q,'3673698610','sell','2026-12-01T16:00:00Z')
        self.assertNotIn('bonus_def',found[0].options)
        # A variable label is not enough to confirm a numeric read if no digits exist.
        spec=Spec('bonus_def',750,775,'방어력 %+d','%+d Defense')
        self.assertIsNone(match_stat('방어력: 1013',[spec]))


if __name__=='__main__':
    unittest.main()
