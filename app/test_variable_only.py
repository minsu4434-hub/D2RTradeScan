from dataclasses import asdict, replace
import unittest

from model import Dictionary, Item, Query, item_rolls, option_key
from traderie import roll_filters
from variable_only import base_code, filter_value, identity_proof, projection, reconcile, structure


class VariableOnlyTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.d=Dictionary()

    def evidence(self, lines, kind):
        return {'evidence':[{'selected':s,'reads':[(s,(10,10*i,240,10*i+9),v,kind if i==0 else '') for v in range(3)]}
                            for i,s in enumerate(lines.splitlines())]}

    def finish(self, raw, kind, confidence='높음'):
        item=self.d.parse_skin(raw)
        return structure(replace(item,kind=kind,confidence=confidence),self.d,self.evidence(raw,kind))

    def test_set_fixed_rows_need_no_ocr(self):
        item=self.finish('천사의 후광\n요구 레벨: 12','set')
        self.assertEqual(item.base,'반지 / Ring')
        self.assertIn(['생명력','20',''],item.options)
        self.assertEqual(item.roll_state['tags']['생명력'],'고정 · DB')
        self.assertIn(['생명력 회복','6',''],item.options)
        self.assertEqual(item_rolls(item),{})
        self.assertFalse(item.option_checks)

    def test_unique_fixed_defence_and_variable_range_flags(self):
        item=self.finish('흡혈귀의 눈길\n그림 헬름\n방어력 +|00% 증가\n적중당 마나 9% 훔침','unique')
        self.assertIn(['방어력 증가','100','%'],item.options)
        mr=item.option_checks['manadrainmindam']
        self.assertEqual((mr['status'],mr['observed'],mr['min'],mr['max']),('out_of_range',9,6,8))
        self.assertIn(8,mr['candidates'])
        self.assertFalse(any(r[1]=='9' for r in item.options))
        self.assertIn(['냉기 피해 추가','6–22',''],item.options)

    def test_uncertain_identity_never_injects_db(self):
        item=self.finish('천사의 후광\n반지\n생명력','set','보통')
        self.assertEqual(item.roll_state['mode'],'review')
        self.assertTrue(item.roll_state['candidates'])
        self.assertNotIn(['생명력','20',''],item.options)
        self.assertFalse(item_rolls(item))

    def test_runeword_rolls_base_and_level_separate(self):
        raw="슬픔\n페이즈 블레이드\n'에드티르로말랄'\n공격 속도 +32%\n피해 +350\n악마에게 주는 피해 +150% (캐릭터 레벨에 비례)\n적의 독 저항 -20%\n적 처치 시 생명력 +13\n[30~40]"
        i=self.finish(raw,'runeword')
        self.assertEqual(i.roll_state['mode'],'template')
        self.assertEqual(set(item_rolls(i)),{'ias','dmg','passive_pois_pierce','heal_kill'})
        self.assertEqual(i.sockets,5)
        self.assertIn(['화염 피해 추가','5–30',''],i.options)
        self.assertIn('캐릭터 레벨 연동',i.roll_state['tags'].values())
        self.assertEqual([r for r in i.options if '악마에게 주는 피해' in r[0]],
                         [['악마에게 주는 피해 (캐릭터 레벨에 비례)','150','%']])
        self.assertEqual(filter_value(i,'passive_pois_pierce'),20)
        self.assertEqual(roll_filters(Query(i,filters=[('ias',32,None),('sockets',5,None),('def',500,None),('ias',44,None)])),[('ias',32.,None)])
        self.assertIn('[30~40]',i.annotations)
        changed=reconcile(i,replace(i,base='콜로서스 블레이드 / Colossus Blade'))
        self.assertEqual(item_rolls(changed),{})
        self.assertFalse(any(r[0]=='화염 피해 추가' for r in changed.options))

    def test_skin_numeric_range_not_roll_and_conflicting_rows(self):
        prefix="슬픔\n페이즈 블레이드\n'에드티르로말랄'\n"
        i=self.finish(prefix+'공격 속도 +32%\n공격 속도 +38%\n피해 +340~400','runeword')
        self.assertEqual(i.option_checks['ias']['status'],'ambiguous')
        self.assertEqual(i.option_checks['dmg']['status'],'unreadable')
        self.assertIsNone(filter_value(i,'ias'))

    def test_changing_editions_does_not_replace_roll(self):
        g=self.d.game
        id=g.identity_for('runeword','영원','Eternity')
        common,alt,_=projection(id,'7cr',5,False)
        self.assertNotIn('ed',{x[0] for x in common})
        self.assertIn(('ed','scalar',300,390),{x[:4] for x in alt})
        common,_,_=projection(id,'7cr',5,False,'rotw')
        self.assertIn(('ed','scalar',300,390),{x[:4] for x in common})
        bow=g.base_code('쉐도우 보우')
        common,_,_=projection(id,bow,5,False)
        self.assertIn(('ed','scalar',300,390),{x[:4] for x in common})
        self.assertIn(('ias','scalar',30,30),{x[:4] for x in common})

    def test_socketed_unique_and_unknown_affix_path(self):
        g=self.d.game
        id=g.identity_for('unique','흡혈귀의 눈길','Vampire Gaze')
        common,_,conditional=projection(id,'xh9',1,False)
        self.assertNotIn('edef',{x[0] for x in common})
        self.assertIn('edef',conditional)
        item=Item(kind='rare',options=[['시전 속도','10','%']]); before=asdict(item)
        self.assertEqual(asdict(structure(item,self.d,{})),before)

    def test_incompatible_base_must_not_gain_fixed_values(self):
        item=self.finish('흡혈귀의 눈길\n페이즈 블레이드\n방어력','unique')
        self.assertEqual(item.roll_state['mode'],'review')
        self.assertNotIn(['방어력 증가','100','%'],item.options)

    def test_requirement_and_total_do_not_compete_with_roll(self):
        i=self.finish('골수걸음\n본위브 부츠\n힘:118\n힘+20','unique')
        self.assertEqual(i.option_checks['str']['value'],20)
        i=self.finish("영혼\n크리스탈 소드\n'탈주울오르트앰'\n마나 +107\n마나: 530",'runeword')
        self.assertEqual(i.option_checks['mana']['value'],107)

    def test_bracketed_socket_count_is_a_roll_not_a_title_badge(self):
        i=self.finish('거인 두개골\n본 비지즈\n홈 있음[2]','unique')
        self.assertEqual(i.option_checks['sockets']['value'],2)
        self.assertIn(['소켓','2',''],i.options)
