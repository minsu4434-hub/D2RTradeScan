import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from datetime import datetime, timezone, date, timedelta
from dataclasses import replace
import json
from urllib.parse import urlparse, parse_qs

from model import Dictionary, Item, Query, Listing, filter_rows, option_key, parse_option
from sites import ADAPTERS, ChaosCube, Engine, decode_nuxt, parse_board, parse_exchange
from store import Store

ARCHIVE=Path(__file__).resolve().parents[1]/'research'/'samples'
STAMP='2026-12-01T01:00:00+00:00'


def literal(data):return '<script>window.__NUXT__='+json.dumps({'data':[data]},ensure_ascii=False)+'</script>'


def post(id,title,board='d2-rsrct-laddTrd-SCcpTrd-16',label='교환'):
    return {'id':id,'board':{'code':board},'title':title,'label':label,'status':'UNDELETED','createDate':STAMP}


def board_body(term,items):return literal({'enteredSearchText':term,'items':items,'total':len(items)})


class TestDictionary(unittest.TestCase):
    def setUp(self): self.d=Dictionary()
    def test_formal_alias_both_directions(self):
        for text in ('할리퀸 관모','Harlequin Crest','유닉샤코'):
            i=self.d.parse(text); self.assertEqual((i.ko,i.en,i.kind),('할리퀸 관모','Harlequin Crest','unique'))
    def test_ambiguous_shako_is_not_assumed(self):
        self.assertEqual({x[0] for x in self.d.find('샤코')[0]},{'base','unique'})
        self.assertEqual(self.d.parse('샤코').en,'')
    def test_runeword_and_rune(self):
        i=self.d.parse('수수께끼\n메이지 플레이트\n요구 레벨: 65\n홈 있음 (3)\n모든 기술 +2');
        self.assertEqual((i.kind,i.en,i.base,i.sockets,i.level),('runeword','Enigma','메이지 플레이트 / Mage Plate',3,65))
        i=self.d.parse('Jah Rune\nQuantity: 3\nRequired Level: 65'); self.assertEqual((i.kind,i.ko,i.quantity),('rune','자 룬',3))
    def test_set_base_charm_other(self):
        for text,kind in [('탈갑','set'),('고급 모너크\n홈 있음 (4)','base'),('작은 부적\n생명력 +20','charm'),('공포의 열쇠','other')]:
            self.assertEqual(self.d.parse(text).kind,kind)
    def test_unknown_retains_original(self):
        self.assertEqual(self.d.parse('새 테스트 품목').ko,'새 테스트 품목')
    def test_ocr_option_confusions(self):
        self.assertEqual(parse_option('Damage Reduced by 100/0'),['피해 감소','10','%'])
        self.assertEqual(parse_option('+2 to AII Skills')[:2],['모든 기술','2']); self.assertEqual(option_key('필요 힘: 50'),'필요힘50')

    def test_legacy_korean_equipment_level_uses_scoped_label(self):
        self.assertEqual(parse_option('착용 가능한 레벨: 20'), ['요구 레벨','20',''])
        self.assertEqual(self.d.parse('리플렉스 보우\n착용 가능한 레를. 20').level, 20)
        self.assertNotEqual(option_key('레를 +20'), 'level')

    def test_korean_filter_headers_and_signed_options(self):
        rune=self.d.parse('(26 벡스룬*\n홈이 있는 아이템에 삽입 가능\n요구 레벨: 55')
        self.assertEqual((rune.en,rune.kind,rune.sockets,rune.level),('Vex Rune','rune',0,55))
        armor=self.d.parse('(고급) 세이크리드 아머 [600e900]\n방어력: 838\n무형 (수리 불가), 홈 있음 (4)')
        self.assertEqual((armor.en,armor.sockets,armor.ethereal,armor.superior),('Sacred Armor',4,True,True))
        self.assertEqual(parse_option('피해 +290/0 증가'),['증가 피해','29','%'])
        self.assertEqual(parse_option('냉기 저항 -75%'),['냉기 저항','-75','%'])

    def test_short_unique_header_needs_distinctive_traits(self):
        text='스월링 크리스탈\n원소술사 기술 레벨 +3\n모든 저항 +20'
        self.assertFalse(self.d.parse(text).en)
        self.assertEqual(self.d.parse(text+'\n마법 아이템 발견 확률 50% 증가').en,'The Oculus')

    def test_generated_names_do_not_invent_english(self):
        jewel=self.d.parse('테스트 명칭\n주얼\n증가 피해 +29%')
        self.assertEqual((jewel.kind,jewel.en),('jewel',''))
        charm=self.d.parse('민첩의 우수한 작은 부적*\n민첩 +2')
        self.assertEqual((charm.ko,charm.kind,charm.en),('민첩의 우수한 작은 부적','charm','Small Charm'))
        self.assertEqual(self.d.parse('거대 부적\n미감별').kind,'charm')

    def test_gear_tooltip_with_surrounding_rune_label(self):
        noisy='티르 룬\n(고급) 리플렉스 보우\n양손 피해: 10 - 21\n홈 있음 (4)'
        self.assertEqual(self.d.parse(noisy).en,'Reflex Bow')
        runeword='읽지 못한 이름\n메이지 플레이트\n자아이드베르\n+1 순간이동\n홈 있음 (3)'
        self.assertEqual(self.d.parse(runeword).en,'Enigma')


class TestSites(unittest.TestCase):
    def test_literal_not_executed(self):
        self.assertEqual(decode_nuxt(literal({'items':[],'total':0})),{'items':[],'total':0})
        with self.assertRaises((ValueError,KeyError)):decode_nuxt('<script>window.__NUXT__=alert(1)</script>')
    @unittest.skipUnless(ARCHIVE.exists(),'parent archive not present')
    def test_archived_exchange_all_presets(self):
        for suffix,expected in [('',('ladder','sc')),('-standard',('nonladder','sc')),('-hc',('ladder','hc'))]:
            body=(ARCHIVE/f'chaoscube-exchange{suffix}.body').read_text(encoding='utf-8')
            rows,n=parse_exchange(body,expected,STAMP)
            self.assertEqual(n,30); self.assertEqual({(r.season,r.mode) for r in rows},{expected}); self.assertTrue(all(r.currency=='CP' and r.side=='sell' for r in rows))
        body=(ARCHIVE/'chaoscube-exchange.body').read_text(encoding='utf-8'); row=next(r for r in parse_exchange(body,('ladder','sc'),STAMP)[0] if r.id=='1461043')
        self.assertEqual((row.price,row.options['def'],row.url),(4000,141,'https://www.chaoscube.co.kr/exchange/detail/1461043'))
        with self.assertRaises(ValueError):parse_exchange(body,('ladder','hc'),STAMP)
    @unittest.skipUnless(ARCHIVE.exists(),'parent archive not present')
    def test_integrated_counts_are_not_trade_counts(self):
        body=(ARCHIVE/'chaoscube-search-shako.body').read_text(encoding='utf-8')
        self.assertEqual(parse_board(body,'샤코',STAMP),([],30))
    def test_board_modes_and_mixed_trade_logic(self):
        body=board_body('샤코',[post(1,'샤코 4,000CP 삽니다'),post(2,'샤코 팝니다','d2-rsrct-stdTrd-HCitemTrd'),post(3,'샤코 삽니다 팝니다'),post(4,'샤코 삽니다','d2-rsrct-stdCommu-freeBrd'),post(5,'샤코 구매완료',label='구매'),post(6,'아이템 가격 80CP',label='판매')])
        rows,n=parse_board(body,'샤코',STAMP); self.assertEqual(n,6)
        self.assertEqual([(x.id,x.side,x.season,x.mode,x.platform,x.price) for x in rows],[('post-1','buy','ladder','sc','unknown',4000),('post-2','sell','nonladder','hc','unknown',None),('post-6','sell','ladder','sc','unknown',80)])
    def test_links_manual_scope(self):
        q=Query(Item(ko='수수께끼',en='Enigma'),side='buy',season='nonladder',mode='hc',platform='pc')
        self.assertEqual(ADAPTERS['inven'].links(q)[0].url,'https://www.inven.co.kr/board/diablo2/5816')
        self.assertEqual(ADAPTERS['inven'].links(q)[0].copy,'수수께끼')
        qs=parse_qs(urlparse(ADAPTERS['traderie'].links(q)[0].url).query)
        self.assertEqual(qs,{'search':['Enigma'],'prop_Ladder':['false'],'prop_Mode':['hardcore'],'prop_Platform':['PC']})
        self.assertEqual(ChaosCube.routes(q),[])
    def test_browser_only_and_selected_only(self):
        with TemporaryDirectory() as f:
            calls=[]; e=Engine(Store(f),Dictionary(),lambda u:calls.append(u))
            _,r=e.run(Query(Item(ko='수수께끼'),sites=['inven'])); self.assertEqual(list(r),['inven']); self.assertEqual(r['inven'].status,'blocked'); self.assertEqual(calls,[])
            _,r=e.run(Query(Item(ko='수수께끼'),sites=['traderie'])); self.assertEqual(list(r),['traderie']); self.assertEqual(calls,[])
    def test_no_retries_after_block_or_429(self):
        for code in (403,429):
            with TemporaryDirectory() as f:
                calls=[]
                def fake(url):calls.append(url); return 'blocked',code,'limited',''
                e=Engine(Store(f),Dictionary(),fake); q=Query(Item(ko='샤코'),sites=['chaoscube'])
                for force in (False,True):
                    rows,res=e.run(q,force); self.assertEqual(rows,[]); self.assertEqual(res['chaoscube'].status,'blocked')
                self.assertEqual(len(calls),1)
    def test_parse_failure_not_empty_and_cache(self):
        with TemporaryDirectory() as f:
            calls=[]; d=Dictionary(); q=Query(d.parse('샤코'),sites=['chaoscube'],side='buy')
            def fake(url):calls.append(url); return 'ok',200,'',board_body('샤코',[post(1,'샤코 4000CP 삽니다')])
            e=Engine(Store(f),d,fake)
            rows,res=e.run(q); self.assertEqual(len(rows),1); self.assertEqual(res['chaoscube'].status,'ok')
            rows,res=e.run(q); self.assertEqual(len(calls),1); self.assertIsNotNone(res['chaoscube'].cached_age)
        with TemporaryDirectory() as f:
            e=Engine(Store(f),d,lambda _:('ok',200,'','<p>changed</p>')); self.assertEqual(e.run(q)[1]['chaoscube'].status,'error')
            e=Engine(Store(f),d,lambda _:('error',None,'인터넷 연결을 확인해 주세요.','')); self.assertIn('인터넷 연결',e.run(q)[1]['chaoscube'].message)


class TestFilter(unittest.TestCase):
    def setUp(self):
        self.d=Dictionary(); self.q=Query(self.d.parse('Harlequin Crest')); self.terms=self.d.terms(self.q.item)
        self.r=[Listing(str(i),'샤코','https://www.chaoscube.co.kr/exchange/detail/'+str(i),side=side,season=s,mode=m,platform=p,options={'def':n} if n is not None else {},price=n,posted=f'2026-12-01 12:0{i}',currency='CP')
                for i,(side,s,m,p,n) in enumerate([('sell','ladder','sc','pc',141),('buy','nonladder','hc','switch',120),('sell','unknown','unknown','unknown',None),('sell','nonladder','sc','pc',130)])]
    def keep(self,**kw):return [int(r.id) for r in filter_rows(self.r,replace(self.q,**kw),self.terms)]
    def test_buys_sells_both_and_independent_axes(self):
        self.assertEqual(self.keep(side='buy'),[1]); self.assertEqual(self.keep(side='sell'),[3,2,0]); self.assertEqual(self.keep(),[3,2,1,0])
        self.assertEqual(self.keep(season='ladder'),[2,0]); self.assertEqual(self.keep(season='ladder',unknown_season=False),[0]); self.assertEqual(self.keep(season='nonladder'),[3,2,1])
        self.assertEqual(self.keep(mode='hc',unknown_mode=False),[1]); self.assertEqual(self.keep(mode='sc'),[3,2,0]); self.assertEqual(self.keep(season='nonladder',mode='sc',unknown_season=False),[3])
        self.assertEqual(self.r[2].season,'unknown'); self.assertEqual(self.r[2].mode,'unknown')
    def test_range_platform_sort(self):
        self.assertEqual(self.keep(filters=[('def',135,145)],platform='pc'),[0]); self.assertEqual(self.keep(filters=[('def',135,145)],ignore_options=True),[3,2,1,0])
        self.assertEqual(self.keep(platform='switch'),[1]); self.assertEqual(self.keep(sort='low'),[1,3,0,2]); self.assertEqual(self.keep(sort='high'),[0,3,1,2])
    def test_limit_dedup_and_base_separation(self):
        self.r.append(self.r[0]); self.assertEqual(len(self.keep()),4); self.assertEqual(len(self.keep(dedup=False)),5); self.assertEqual(self.keep(limit=1),[3]);
        self.r[0].kind='base'; self.assertNotIn(0,self.keep())


class TestStore(unittest.TestCase):
    def test_windows_sqlite_observations_and_export(self):
        with TemporaryDirectory() as f:
            store=Store(f); d=Dictionary(); q=Query(d.parse('Enigma')); key=q.item.key
            def row(id,price,s,m,stamp=STAMP,**kw):return Listing(str(id),'수수께끼','https://www.chaoscube.co.kr/exchange/detail/'+str(id),side='sell',season=s,mode=m,platform='pc',price=price,price_raw=str(price),currency='CP',observed=stamp,**kw)
            r=[row(1,10,'ladder','sc'),row(2,100,'nonladder','sc'),row(3,30,'ladder','hc'),row(4,90,'ladder','sc'),row(5,11,'ladder','sc')]
            store.record(q,r,{},STAMP); store.record(q,r,{},STAMP.replace('01:00','02:00'))
            results=store.history(key,7,['local'],today=date(2026,12,1)); self.assertEqual(len(results),3)
            ladder=next(x for x in results if (x['season'],x['mode'])==('ladder','sc'))
            self.assertEqual((ladder['median'],ladder['n'],ladder['min'],ladder['max']),(11,3,10,90))
            self.assertEqual(len(store.runs()),2)
            with store.db() as db:self.assertEqual(db.execute('SELECT count(*) FROM price_snapshot').fetchone()[0],10)
            self.assertEqual(store.history(key,7,['local'],today=date(2026,12,10)),[])
            self.assertEqual(len(store.history(key,30,['local'],season='ladder',mode='hc',today=date(2026,12,10))),1)
            self.assertEqual(store.history(key,30,['site'],today=date(2026,12,10)),[])
            store.save_settings({'site_gap':5,'ttl':30}); self.assertEqual(store.settings()['site_gap'],5)
            backup=Path(f)/'backup.db'; store.backup(backup); self.assertGreater(backup.stat().st_size,0)
            store.delete_runs(None); self.assertEqual(store.runs(),[]); self.assertEqual(len(store.history(key,30,['local'],today=date(2026,12,10))),3)

if __name__=='__main__':unittest.main(verbosity=2)
