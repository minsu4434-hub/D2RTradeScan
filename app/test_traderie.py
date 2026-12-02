"""Traderie contract and Qt fallback regressions; no network in this module."""
import unittest
import os
from collections import Counter
from dataclasses import replace
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.error import HTTPError
from urllib.parse import urlsplit, parse_qs
from unittest.mock import patch

from main import Window
from model import Dictionary, Query
from sites import Engine
from store import Store
import traderie as tr
from widgets import choose
from PySide6.QtCore import QTimer, Qt
from PySide6.QtWidgets import QApplication, QDialog, QPushButton, QCheckBox, QTableWidget
from PySide6.QtTest import QTest

STAMP='2026-12-01T01:00:00+00:00'
ID='3806138905'

def row(rid, *, sell=True, done=False, item=ID, ladder=True, mode='softcore', platform='PC', prices=True):
    props=[{'name':'Game version','type':'string','string':'Reign of the Warlock'}]
    for name,value in [('Ladder',ladder),('Mode',mode),('Platform',platform)]:
        if value is not None:
            props.append({'name':name,'type':'bool','bool':value} if type(value) is bool else {'name':name,'type':'string','string':value})
    return {'id':str(rid),'item_id':item,'selling':sell,'active':True,'completed':done,'properties':props,'amount':2,
            'updated_at':STAMP,'prices':[{'name':'Jah Rune','quantity':1,'group':0},{'name':'Ber Rune','quantity':2,'group':0},
                     {'name':'Vex Rune','quantity':5,'group':1}] if prices else None}


def with_properties(r, **values):
    for name,value in values.items():
        kind = 'bool' if type(value) is bool else 'number' if type(value) is int else 'string'
        r['properties'].append({'name':name,'type':kind,kind:value})
    return r


class TestTraderie(unittest.TestCase):
    def setUp(self):
        home=TemporaryDirectory(); self.addCleanup(home.cleanup)
        self.store=Store(home.name); self.d=Dictionary()
        self.q=Query(self.d.parse('Vex Rune'),sites=['traderie'],season='ladder',mode='sc',platform='pc',completed=True)
        self.calls=[]

    def engine(self,fn):
        def fetch(url):
            self.calls.append(url)
            return fn(url)
        return Engine(self.store,self.d,fetch=lambda u:self.fail(u),fetch_traderie=fetch)

    def enable(self): self.store.save_settings({'traderie_enabled':True})

    def response(self,url):
        p=parse_qs(urlsplit(url).query); done=p.get('completed')==['true']; sell=p.get('selling')!=['false']
        stem='c' if done else ('s' if sell else 'b')
        return 'ok',200,'',{'listings':[row(stem+str(i),sell=sell,done=done) for i in range(50)]}

    def test_click_and_opt_in_both_required(self):
        e=self.engine(self.response)
        self.assertFalse(self.store.settings()['traderie_enabled'])
        self.assertEqual(e.run(self.q,allow_traderie=True)[1]['traderie'].status,'blocked')
        self.enable()
        for forced in (True,False):
            self.assertEqual(e.run(self.q,force=forced)[1]['traderie'].status,'unsupported')
        self.assertEqual(self.calls,[])

    def test_budget_direction_cap_cache_and_history(self):
        self.enable(); e=self.engine(self.response)
        with patch('sites.monotonic',side_effect=range(100,1000,5)):
            rows,res=e.run(self.q,allow_traderie=True)
            self.assertEqual(Counter('completed' if r.completed else r.side for r in rows),{'sell':10,'buy':10,'completed':10})
            self.assertEqual(res['traderie'].read_count,150)
            reloaded,again=e.run(self.q,force=True,allow_traderie=True)
        self.assertEqual(reloaded,rows); self.assertIsNotNone(again['traderie'].cached_age)
        self.assertEqual(len(self.calls),3)
        params=[parse_qs(urlsplit(u).query) for u in self.calls]
        self.assertEqual([p.get('selling') for p in params],[['true'],['false'],None]); self.assertEqual(params[2]['completed'],['true'])
        for p in params:
            self.assertEqual((p['prop_Ladder'],p['prop_Mode'],p['prop_Platform'],p['page']),(['true'],['softcore'],['PC'],['0']))
        self.assertEqual(len(self.store.traderie_history(self.q.item.key,7,['local'])),20)
        completed=self.store.traderie_history(self.q.item.key,7,['site'])
        self.assertEqual(len(completed),10)
        self.assertTrue(all(r['terms']=='Jah Rune + 2× Ber Rune OR 5× Vex Rune' and r['quantity']==2 for r in completed))
        self.assertEqual(self.store.history(self.q.item.key,7,['site','local']),[])

    def test_validates_each_market_dimension_and_explicit_unknown_policy(self):
        payload={'listings':[row(1),row(2,ladder=False),row(3,mode='hardcore'),row(4,platform='Xbox'),
                             row(5,item='1'),row(6,sell=False),row(7,done=True),row(8,ladder=None,mode=None),
                             row(9,platform=None),row(10,platform='PC,Xbox')]}
        accepted,n,_=tr.listings(payload,self.q,ID,'sell',STAMP)
        self.assertEqual(n,10); self.assertEqual([r.id for r in accepted],['1','8','10'])
        self.assertEqual((accepted[1].season,accepted[1].mode),('unknown','unknown'))
        strict=replace(self.q,unknown_season=False,unknown_mode=False)
        self.assertEqual([r.id for r in tr.listings(payload,strict,ID,'sell',STAMP)[0]],['1','10'])
        fallback=replace(self.q,season='all',mode='all',platform='all')
        params=tr.listing_query(fallback,ID,'sell'); self.assertFalse(any(k.startswith('prop_') for k in params))
        self.assertEqual(tr.listings(payload,fallback,ID,'sell',STAMP)[0][-1].platform,'multi')

    def test_exact_name_lookup_once_and_ambiguous_rejected(self):
        q=replace(self.q,item=self.d.parse('Harlequin Crest'),side='sell',completed=False)
        self.assertIsNone(tr.product({'items':[{'name':'Harlequin Crest','id':11},{'name':'Harlequin Crest','id':12}]},q))
        self.assertIsNone(tr.product({'items':[{'name':'Shako','id':11}]},q))
        self.enable()
        def fetch(url):
            return ('ok',200,'',{'items':[{'name':'Harlequin Crest','id':11}]}) if urlsplit(url).path.endswith('/items') else ('ok',200,'',{'listings':[row(2,item='11')]})
        e=self.engine(fetch)
        with patch('sites.monotonic',side_effect=range(100,1000,5)):
            self.assertEqual(len(e.run(q,allow_traderie=True)[0]),1)
            self.assertEqual(len(e.run(q,allow_traderie=True)[0]),1)
        self.assertEqual(len(self.calls),2); self.assertIn('/items?',self.calls[0]); self.assertIn('item=11',self.calls[1])

    def test_no_retry_after_block_challenge_or_schema(self):
        self.enable()
        for failure in [('blocked',403,'access',None),('blocked',401,'auth',None),('blocked',429,'rate',None),
                        ('blocked',200,'challenge',None),('ok',200,'',{'wrong':[]})]:
            with self.subTest(failure=failure):
                self.calls.clear(); e=self.engine(lambda _:failure)
                for force in (False,True):
                    rows,res=e.run(self.q,force=force,allow_traderie=True)
                    self.assertEqual(rows,[]); self.assertEqual(res['traderie'].status,'limited')
                self.assertEqual(len(self.calls),1)

    def test_transport_is_plain_get_and_stops_on_403(self):
        with patch('traderie.build_opener') as build:
            build.return_value.open.side_effect=HTTPError(tr.API,403,'Forbidden',{},None)
            self.assertEqual(tr.get_json(tr.API)[:2],('blocked',403))
            build.return_value.open.assert_called_once()
            req=build.return_value.open.call_args.args[0]
            self.assertEqual(req.get_method(),'GET')
            self.assertEqual(set(k.lower() for k in req.headers),{'accept','user-agent'})
            self.assertEqual(req.get_header('Accept'),'application/json')
            self.assertIsNone(build.call_args.args[1].redirect_request())

    def test_partial_rows_discarded_on_later_block(self):
        self.enable(); e=self.engine(lambda url:self.response(url) if not self.calls[1:] else ('blocked',403,'access',None))
        with patch('sites.monotonic',side_effect=range(100,1000,5)):
            rows,res=e.run(self.q,allow_traderie=True)
        self.assertEqual(rows,[]); self.assertEqual(res['traderie'].status,'limited'); self.assertEqual(len(self.calls),2)
        self.assertEqual(self.store.traderie_history(self.q.item.key,7,['local','site']),[])

    def search_engine(self, name, item_id, batch):
        self.enable()
        def fetch(url):
            if urlsplit(url).path.endswith('/items'):
                return 'ok',200,'',{'items':[{'name':name,'id':item_id}]}
            return 'ok',200,'',{'listings':batch}
        return self.engine(fetch)

    def test_runeword_base_is_optional_and_never_copied_from_ocr(self):
        item_id='3673698610'; name='Enigma'; q=replace(self.q,side='sell',completed=False,
            item=replace(self.d.parse(name),base='메이지 플레이트',sockets=3))
        prop='Base Item (Body Armor) 3'
        batch=[with_properties(row(1,item=item_id),**{prop:'Dusk Shroud'}),
               with_properties(row(2,item=item_id),**{prop:'Mage Plate'}),row(3,item=item_id)]
        e=self.search_engine(name,item_id,batch)
        with patch('sites.monotonic',side_effect=range(100,1000,5)):
            shown,res=e.run(q,allow_traderie=True)
            strict,res_base=e.run(replace(q,strict_runeword_base=True),allow_traderie=True)
            none,res_empty=e.run(replace(q,strict_runeword_base=True,strict_ocr_traits=True),allow_traderie=True)
        self.assertEqual([(r.id,r.title,r.base,r.match_note) for r in shown],
                         [('1',name,'Dusk Shroud','3홈 미표기'),('2',name,'Mage Plate','3홈 미표기'),('3',name,'','3홈 미표기')])
        self.assertEqual(res['traderie'].result_count,3)
        self.assertEqual([r.id for r in strict],['2']); self.assertEqual(res_base['traderie'].excluded,{'runeword_base':2})
        self.assertEqual(none,[]); self.assertEqual(res_empty['traderie'].excluded,{'runeword_base':2,'sockets':1})
        self.assertEqual(res_empty['traderie'].relaxed_count,3); self.assertEqual(len(self.calls),2)
        history=self.store.traderie_history(q.item.key,7,['local'])
        self.assertEqual({r['listing_id']:r['variant'] for r in history},{'1':'duskshroud','2':'mageplate','3':''})

    def test_reflex_bow_approximation_strict_and_exclusion_counts(self):
        item_id='2405303198'; name='Reflex Bow'; q=replace(self.q,side='sell',completed=False,unknown_season=False,
            item=replace(self.d.parse(name),sockets=4,superior=True))
        socket='Socketed ({{value}})'
        def bow(n, rarity=None, sockets=None, **market):
            props = ({'Rarity':rarity} if rarity else {}) | ({socket:sockets} if sockets is not None else {})
            return with_properties(row(n,item=item_id,**market),**props)
        batch=[bow(1,'normal',3),bow(2),bow(3,'superior',4),bow(4,'superior',4,ladder=None),
               bow(5,'rare',4),bow(6,'normal',4),bow(7,'superior',platform='Xbox'),
               row(8,item='400'),bow(3,'superior',4)]
        batch[2]['updated_at']='2026-11-30T01:00:00+00:00'
        batch[8]['updated_at']=batch[2]['updated_at']
        e=self.search_engine(name,item_id,batch)
        with self.assertLogs('d2r',level='INFO') as logs, patch('sites.monotonic',side_effect=range(100,1000,5)):
            shown,out=e.run(q,allow_traderie=True)
            strict,exact=e.run(replace(q,strict_ocr_traits=True),allow_traderie=True)
            empty,relaxed=e.run(replace(q,filters=[('sockets',6,6)]),allow_traderie=True)
        self.assertEqual([r.id for r in shown],['3','6','2','1'])
        self.assertEqual([r.match_note for r in shown],['4홈 일치 · 고급 일치','4홈 일치 · 고급 다름',
                         '4홈 미표기 · 고급 미표기','4홈 다름 · 고급 다름'])
        r=out['traderie']; self.assertEqual(r.excluded,{'unmarked_market':1,'kind':1,'duplicate':1})
        self.assertEqual((r.adapter_excluded['market_mismatch'], r.adapter_excluded['item_mismatch']),(1,1))
        self.assertEqual(r.read_count,sum(r.excluded.values())+sum(r.adapter_excluded.values())+len(shown))
        self.assertEqual([r.id for r in strict],['3']); self.assertEqual(exact['traderie'].excluded['superior'],1)
        self.assertEqual(empty,[]); self.assertEqual(relaxed['traderie'].relaxed_count,4)
        self.assertIn('수치 범위 5행',relaxed['traderie'].filter_summary)
        self.assertTrue(any('local_excluded=' in line and 'relaxed=4' in line for line in logs.output))
        self.assertEqual(len(self.calls),2)

    def test_equipment_metadata_requires_explicit_evidence(self):
        base,rarity,traits=tr.equipment_properties({'base item (body armor) 3':'Mage Plate','base item rarity':'superior',
                        'socketed ({{value}})':4,'sockets':3,'superior':False,'ethereal':True},'runeword')
        self.assertEqual((base,rarity,traits),('Mage Plate','superior',{'ethereal':1}))
        self.assertEqual(tr.equipment_properties({'base tier':'Elite','sockets':['Jah','Ith','Ber']},'runeword'),('', '', {}))
        self.assertEqual(tr.equipment_properties({'rarity':'normal','socketed ({{value}})':0},'base'),
                         ('','normal',{'sockets':0,'superior':0}))

class TestTraderieGui(unittest.TestCase):
    @classmethod
    def setUpClass(cls): cls.app=QApplication.instance() or QApplication([])

    def setUp(self):
        storage=TemporaryDirectory(); self.addCleanup(storage.cleanup); self.store=Store(storage.name)
        self.calls=[]
        def fetch(url):
            self.calls.append(url); return 'blocked',403,'서버 접근 제한',None
        self.w=Window(self.store,Engine(self.store,Dictionary(),fetch=lambda u:self.fail(u),fetch_traderie=fetch))
        self.addCleanup(self.w.close); self.w.resize(1250,760); self.w.show(); self.app.processEvents()
        for key,c in self.w.sites.items(): c.setChecked(key=='traderie')
        self.w.set_item(self.w.dictionary.parse('Vex Rune')); self.w.season['ladder'].setChecked(True); self.w.mode['sc'].setChecked(True)
        choose(self.w.platform,'pc')

    def test_strict_controls_zero_hint_stats_and_listing_bases(self):
        w=self.w; item_id='3673698610'; item=replace(w.dictionary.parse('Enigma'),base='Mage Plate',sockets=3)
        w.set_item(item); w.side['sell'].setChecked(True)
        self.assertFalse(w.make_query().strict_runeword_base); self.assertFalse(w.make_query().strict_ocr_traits)
        self.store.save_settings({'traderie_enabled':True})
        def fetch(url):
            self.calls.append(url)
            if urlsplit(url).path.endswith('/items'): return 'ok',200,'',{'items':[{'name':'Enigma','id':item_id}]}
            prop='Base Item (Body Armor) 3'
            return 'ok',200,'',{'listings':[with_properties(row(1,item=item_id),**{prop:'Dusk Shroud'}),row(2,item=item_id)]}
        w.engine.fetch_traderie=fetch
        w.strict_base.setChecked(True); w.strict_traits.setChecked(True)
        def click_search():
            QTest.mouseClick(w.go,Qt.MouseButton.LeftButton)
            for _ in range(100):
                if w.work is None: break
                QTest.qWait(20)
            self.assertIsNone(w.work)
        with patch('sites.monotonic',side_effect=range(100,1000,5)):
            click_search()
            self.assertEqual(w.result.rowCount(),0)
            self.assertIn('룬워드 베이스 2행',w.status.text()); self.assertIn('조건 완화 결과 2건 있음',w.status.text())
            self.assertIn('조건 완화 결과 2건 있음',w.empty.text())
            w.relax.click()
            q=w.make_query(); self.assertEqual((q.side,q.season,q.mode,q.platform),('sell','ladder','sc','pc'))
            self.assertFalse(q.strict_runeword_base); self.assertFalse(q.strict_ocr_traits)
            click_search()
        self.assertEqual(w.result.rowCount(),2)
        self.assertIn('베이스: Dusk Shroud',w.result.item(0,5).text()); self.assertIn('베이스: 미표기',w.result.item(1,5).text())
        w.result_text.setText('dusk shroud'); self.assertEqual(w.result.rowCount(),1)
        self.assertEqual(len(self.calls),2)

    def test_403_badge_and_existing_browser_dialog(self):
        w=self.w; dlg=w.settings_dialog(); c=dlg.findChild(QCheckBox,'traderie_enabled')
        self.assertFalse(c.isChecked()); self.assertIn('§4',c.toolTip())
        c.setChecked(True); next(b for b in dlg.findChildren(QPushButton) if b.text()=='저장').click(); dlg.close()
        self.assertTrue(self.store.settings()['traderie_enabled']); self.assertEqual(self.calls,[])
        w.completed.setChecked(True); self.app.processEvents(); self.assertEqual(self.calls,[])
        QTest.mouseClick(w.go,Qt.MouseButton.LeftButton)
        for _ in range(100):
            if w.work is None: break
            QTest.qWait(20)
        self.assertIsNone(w.work); self.assertEqual(len(self.calls),1)
        self.assertIn('트레더리 접근 제한',w.availability.text()); self.assertEqual(w.result.rowCount(),0)
        evidence=os.environ.get('D2R_TRADERIE_EVIDENCE')
        if evidence:
            target=Path(evidence)/'mock-403-browser-fallback.png'
            self.assertTrue(w.grab().save(str(target)))
        def choose_browser():
            modal=self.app.activeModalWidget()
            if not isinstance(modal,QDialog): return
            next(b for b in modal.findChildren(QPushButton) if b.text()=='품목 검색').click()
            modal.reject()
        with patch.object(w,'open_url') as opened, patch('main.QApplication.clipboard'):
            QTimer.singleShot(30,choose_browser)
            next(b for b in w.site_notes.findChildren(QPushButton) if b.text()=='브라우저로 열기').click()
            opened.assert_called_once()
            self.assertEqual(urlsplit(opened.call_args.args[0]).path,'/diablo2resurrected/products')
            self.assertEqual(parse_qs(urlsplit(opened.call_args.args[0]).query)['search'],['Vex Rune'])
        self.assertEqual(len(self.calls),1)

if __name__=='__main__': unittest.main()
