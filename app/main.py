from collections import Counter
from dataclasses import replace
from datetime import date, timedelta
from pathlib import Path
import logging
import sys
import re
from threading import Event
from urllib.parse import urlsplit
from PIL import Image, ImageQt
from PySide6.QtCore import Qt, QThread, Signal, QUrl, QTimer, QRect
from PySide6.QtGui import QDesktopServices, QShortcut, QKeySequence, QPixmap, QBrush, QColor, QAction, QIntValidator
from PySide6.QtWidgets import *

from model import Item, Listing, Query, Dictionary, ROOT, KINDS, OPTIONS, LABELS, SITES, number, option_key, item_rolls, data_warnings
from store import Store, log_setup, prune_logs
from sites import ADAPTERS, Engine
from traderie import TERMS_NOTICE, roll_filters
from ocr import load_image, recognize, MAX_PIXELS
from pricing import item_key_rolls, score_listing, summarize_prices
from appraisal import appraise_item
from variable_only import filter_value, reconcile

from widgets import CleanStyle, Help, SPEC, STYLE, Chart, card, table, fill, combo, choices, choose, wraptext, export_csv, helpwrap, help_header

UNSPEC='미표기'
LOG=logging.getLogger('d2r')
RESULT_HEAD=['사이트','구분','래더','모드','플랫폼','제목','가격','통화','작성시각','링크']
GRAPH_HEAD=['날짜','사이트','래더','모드','구분','기기','판본','출처','종류/재료','통화','중앙값','평균','최저','최고','표본 수']
SORT=[('latest','최신순'),('low','가격 낮은순 (통화별)'),('high','가격 높은순 (통화별)')]


def vbox(parent=None):
    l=QVBoxLayout(parent); l.setSpacing(8); return l

def hbox(*widgets):
    w=QWidget(); h=QHBoxLayout(w); h.setContentsMargins(0,0,0,0); h.setSpacing(8)
    for a in widgets: h.addWidget(a)
    return w

def button(text,fn=None,primary=False):
    b=QPushButton(text)
    if fn: b.clicked.connect(fn)
    if primary: b.setProperty('primary',True)
    return b

def group(title):
    b=QGroupBox(title); return b,vbox(b)

def spin(mini,maxi,value,suffix=''):
    b=QSpinBox(); b.setRange(mini,maxi); b.setValue(value); b.setSuffix(suffix); return b


def option_rows(w):
    return [[w.item(i,j).text().strip() if w.item(i,j) else '' for j in range(3)] for i in range(w.rowCount()) if w.item(i,0) and w.item(i,0).text().strip()]


def fill_item_options(widget,item):
    tags=item.roll_state.get('tags',{})
    fill(widget,[[*row,tags.get(row[0],'')] for row in item.options])
    for i in range(widget.rowCount()):
        tag=widget.item(i,3)
        tag.setFlags(tag.flags() & ~Qt.ItemFlag.ItemIsEditable)
        t=tag.text()
        if t.startswith('변동'):
            tag.setForeground(QBrush(QColor('#0f5132')))
        elif t.startswith('고정'):
            tag.setForeground(QBrush(QColor('#555555')))
            for c in range(3):
                cell=widget.item(i,c); cell.setFlags(cell.flags() & ~Qt.ItemFlag.ItemIsEditable)
                cell.setForeground(QBrush(QColor('#555555')))
        elif '레벨' in t:
            tag.setForeground(QBrush(QColor('#0044aa')))
        elif '판본' in t:
            tag.setForeground(QBrush(QColor('#8a4b00')))
        elif t:
            tag.setForeground(QBrush(QColor('#000080')))


class CropPreview(QLabel):
    selected=Signal(bool)

    def __init__(self,pix):
        super().__init__(); self.setPixmap(pix); self.setFixedSize(pix.size())
        self.setCursor(Qt.CursorShape.CrossCursor); self.start=None; self.region=QRect()
        self.band=QRubberBand(QRubberBand.Shape.Rectangle,self)

    def mousePressEvent(self,event):
        if event.button()==Qt.MouseButton.LeftButton:
            self.start=event.position().toPoint(); self.region=QRect(); self.selected.emit(False)
            self.band.setGeometry(QRect(self.start,self.start)); self.band.show()

    def mouseMoveEvent(self,event):
        if self.start is not None:
            self.band.setGeometry(QRect(self.start,event.position().toPoint()).normalized().intersected(self.rect()))

    def mouseReleaseEvent(self,event):
        if event.button()==Qt.MouseButton.LeftButton and self.start is not None:
            self.mouseMoveEvent(event); self.start=None; self.region=self.band.geometry()
            valid=min(self.region.width(),self.region.height())>=4
            self.band.setVisible(valid); self.selected.emit(valid)

    def crop_box(self,size):
        r=self.region; w,h=size; pw,ph=self.width(),self.height()
        return (r.left()*w//pw,r.top()*h//ph,
                ((r.right()+1)*w+pw-1)//pw,((r.bottom()+1)*h+ph-1)//ph)


class Work(QThread):
    result=Signal(object); error=Signal(str); progress=Signal(str,str)
    def __init__(self,fn,parent): super().__init__(parent); self.fn=fn
    def run(self):
        try: self.result.emit(self.fn(self.progress.emit))
        except Exception as e:
            LOG.error('operation failed type=%s',type(e).__name__)
            self.error.emit(type(e).__name__)


class Edit(QDialog):
    def __init__(self,parent,item,pix):
        super().__init__(parent); self.setWindowTitle('상세 수정 · 원본과 옵션 대조'); self.resize(870,590)
        self.origin=item; self.parent_app=parent
        root=vbox(self); panel=QSplitter(); root.addWidget(panel,1)
        image=QLabel('원본 이미지 없음'); image.setAlignment(Qt.AlignmentFlag.AlignCenter)
        if pix: image.setPixmap(pix.scaled(380,390,Qt.AspectRatioMode.KeepAspectRatio,Qt.TransformationMode.SmoothTransformation))
        panel.addWidget(helpwrap(image,'C-90'))
        right=QWidget(); r=vbox(right); panel.addWidget(right)
        self.inputs={key:QLineEdit(getattr(item,key)) for key in ('ko','en','base','tier','durability')}
        for key,id,title in [('ko','C-10','한글 이름'),('en','C-11','영문 이름'),('base','C-13','베이스')]:
            r.addWidget(helpwrap(self.inputs[key],id,title))
        self.kind=combo(KINDS.items(),item.kind); self.sockets=spin(0,6,item.sockets); self.eth=QCheckBox('에테리얼/무형'); self.eth.setChecked(item.ethereal)
        self.superior=QCheckBox('고급'); self.superior.setChecked(item.superior)
        r.addWidget(hbox(helpwrap(self.kind,'C-12','종류'),helpwrap(self.sockets,'C-14','소켓'),helpwrap(self.eth,'C-15'),self.superior))
        self.qty=spin(0,99999,item.quantity or 0); self.lvl=spin(0,99,item.level or 0)
        r.addWidget(hbox(QLabel('등급'),self.inputs['tier'],QLabel('수량'),self.qty,QLabel('레벨'),self.lvl))
        self.opt=table(['옵션명','수치','단위','출처'],True); fill_item_options(self.opt,item); self.opt.horizontalHeader().setSectionResizeMode(0,QHeaderView.ResizeMode.Stretch)
        r.addWidget(helpwrap(self.opt,'C-91'),1)
        self.warn=wraptext(''); r.addWidget(helpwrap(self.warn,'C-93'))
        if item.roll_state.get('mode')=='review':
            names=' / '.join(item.roll_state.get('candidates',[])) or '없음'
            r.addWidget(wraptext('이름·종류·베이스 확인 필요 · 고정값 자동 채움 안 함\n후보: '+names))
        elif item.roll_state.get('differing_specs'):
            r.addWidget(wraptext('판본·베이스·세트 또는 소켓에 따라 달라지는 옵션은 고정값으로 채우지 않았습니다.'))
        if warnings:=data_warnings(item):
            flagged=wraptext('게임 데이터 대조 · 수치를 확정하지 않았습니다.\n'+'\n'.join(warnings)); r.addWidget(flagged)
        self.opt.cellChanged.connect(self.validate)
        r.addWidget(helpwrap(hbox(button('추가',self.add),button('삭제',self.remove),button('↑',lambda:self.move(-1)),button('↓',lambda:self.move(1))),'C-92'))
        raw=QPlainTextEdit(item.raw); raw.setReadOnly(True); raw.setMaximumHeight(117); raw.setPlaceholderText('OCR 원문'); r.addWidget(helpwrap(raw,'C-20'))
        if item.annotations:
            notes=QPlainTextEdit('\n'.join(item.annotations)); notes.setReadOnly(True); notes.setMaximumHeight(65)
            r.addWidget(QLabel('필터 주석 / 구조화하지 않은 OCR 텍스트')); r.addWidget(notes)
        self.search=QCheckBox('저장 후 검색 (클릭 시 조회)'); self.search.setChecked(False)
        root.addWidget(hbox(helpwrap(self.search,'C-95'),helpwrap(button('되돌리기',self.reset),'C-96'),button('취소',self.reject),button('저장',self.accept,True)))
        self.validate()
    def add(self):
        i=self.opt.rowCount(); self.opt.insertRow(i); self.opt.setItem(i,0,QTableWidgetItem('')); self.opt.editItem(self.opt.item(i,0))
    def remove(self):
        if self.opt.currentRow()>=0: self.opt.removeRow(self.opt.currentRow()); self.validate()
    def move(self,delta):
        i=self.opt.currentRow(); j=i+delta
        if i<0 or not 0<=j<self.opt.rowCount():return
        self.opt.blockSignals(True)
        for k in range(self.opt.columnCount()):
            a,b=self.opt.takeItem(i,k),self.opt.takeItem(j,k)
            if b:self.opt.setItem(i,k,b)
            if a:self.opt.setItem(j,k,a)
        self.opt.blockSignals(False); self.opt.selectRow(j); self.validate()
    def validate(self,*_):
        invalid=[]; self.opt.blockSignals(True)
        for i in range(self.opt.rowCount()):
            c=self.opt.item(i,1); n=self.opt.item(i,0)
            if not c or not c.text():continue
            val=number(c.text()); k=option_key(n.text() if n else '')
            if val is None and re.fullmatch(r'\d+(?:–|/)\d+',c.text()): continue
            bound={'sockets':(0,6),'level':(1,99),'skills':(-10,10),'fcr':(0,200),'ias':(0,300),'mf':(0,500)}.get(k,(-9999,9999))
            bad=val is None or not bound[0]<=val<=bound[1]
            c.setForeground(QBrush(QColor('#b91c1c')) if bad else QBrush());
            if bad:invalid.append(str(i+1))
        self.opt.blockSignals(False); self.warn.setText('수치 확인 필요: '+', '.join(invalid)+'행 (저장 가능)' if invalid else '옵션 수치는 저장 전에 원본과 대조하세요.')
    def reset(self):
        i=self.parent_app.ocr_initial or self.origin
        for k,w in self.inputs.items():w.setText(getattr(i,k))
        choose(self.kind,i.kind); self.sockets.setValue(i.sockets); self.eth.setChecked(i.ethereal); self.superior.setChecked(i.superior)
        self.qty.setValue(i.quantity or 0); self.lvl.setValue(i.level or 0); self.origin=i; fill_item_options(self.opt,i); self.validate()
    def edited(self):
        return reconcile(self.origin,replace(self.origin,**{k:w.text().strip() for k,w in self.inputs.items()},kind=self.kind.currentData(),sockets=self.sockets.value(),ethereal=self.eth.isChecked(),superior=self.superior.isChecked(),quantity=self.qty.value() or None,level=self.lvl.value() or None,options=option_rows(self.opt)))


class Window(QMainWindow):
    def __init__(self,store,engine=None):
        super().__init__(); self.store=store; self.settings=store.settings(); self.dictionary=Dictionary(store.home/'items.csv'); self.engine=engine or Engine(store,self.dictionary)
        app=QApplication.instance()
        if app and not isinstance(app.style(), CleanStyle):
            app.setStyle(CleanStyle())
        self.setWindowTitle('D2R 시세검색'); self.setMinimumSize(1060,720); self.resize(1340,860); self.setAcceptDrops(True)
        self.setStyleSheet(STYLE); self.item=Item(); self.ocr_initial=None; self.image=None; self.pix=None; self.ocr_region=None; self.known_item=False; self.map_busy=False; self.item_gen=0; self.work=None
        self.last_query=None; self.rows=[]; self.visible_rows=[]; self.scores={}; self.key_rolls=[]; self.outcome={}; self.filters=[]; self.history_rows=[]; self.history_csv=[]; self.completed_rows=[]; self.completed_visible=[]; self.completed_key=''; self.completed_note=''; self.history_runs=[]; self.run_ids=[]; self.cancel=None
        root=QWidget(); self.setCentralWidget(root); main=vbox(root); main.setContentsMargins(18,12,18,12); main.setSpacing(10)
        header=QWidget(); header.setObjectName('header'); bar=QHBoxLayout(header); bar.setContentsMargins(10,6,8,6); bar.setSpacing(12)
        title=QLabel('D2R 시세검색'); title.setObjectName('hero')
        sub=QLabel('아이템 스샷 인식  ·  카오스큐브 / 트레더리 시세 비교'); sub.setObjectName('sub')
        bar.addWidget(title); bar.addWidget(sub,1); bar.addWidget(button('설정',self.show_settings)); main.addWidget(header)
        self.tabs=QTabWidget(); main.addWidget(self.tabs,1)
        self.search_page=self.build_search(); self.result_page=self.build_result(); self.appraisal_page=self.build_appraisal(); self.history_page=self.build_history(); self.runs_page=self.build_runs()
        for name,w in [('검색',self.search_page),('결과',self.result_page),('아이템 판별',self.appraisal_page),('예전 시세',self.history_page),('검색 기록',self.runs_page)]: self.tabs.addTab(w,name)
        for idx,id,desc in [(0,'C-80','검색 조건과 인식'),(1,'C-100','통합 표'),(3,'C-135','분리 시세'),(4,'C-140','로컬 검색 기록')]:
            self.tabs.setTabToolTip(idx,desc); self.tabs.tabBar().setTabButton(idx,QTabBar.ButtonPosition.RightSide,Help(id))
        self.tabs.setTabToolTip(2,'필수 컷라인 기준 득템·거래가능·내수·환 판별 및 옵션별 최대 수치 비교')
        self.tabs.currentChanged.connect(self.change_page)
        self.status=wraptext('Ctrl+V로 아이템 스샷을 붙여넣거나 이미지를 끌어다 놓으세요.'); self.status.setProperty('muted',True)
        self.progress=QProgressBar(); self.progress.setRange(0,1); self.progress.setValue(0); self.progress.setTextVisible(False); self.progress.setFixedWidth(100)
        self.cache=QLabel(''); self.cache.setProperty('muted',True); main.addWidget(hbox(helpwrap(self.status,'C-83'),self.progress,helpwrap(self.cache,'C-84')))
        self.update_summary(); self.update_enabled(); self.update_result(); self.update_appraisal()

    def set_conf_badge(self, text):
        self.conf.setText(text)
        lvl = 'high' if ('높음' in text or '정확' in text or ('확인' in text and '미확인' not in text and '필요' not in text)) else ('mid' if ('보통' in text or '필요' in text) else ('low' if '낮음' in text else 'none'))
        self.conf.setProperty('level', lvl)
        self.conf.style().unpolish(self.conf); self.conf.style().polish(self.conf)

    def build_search(self):
        outer=QWidget(); panel=QHBoxLayout(outer); panel.setContentsMargins(0,14,0,6); panel.setSpacing(14)
        left=QWidget(); ll=vbox(left); ll.setContentsMargins(0,0,4,0); ll.setSpacing(12)
        ls=QScrollArea(); ls.setWidgetResizable(True); ls.setFrameShape(QFrame.Shape.NoFrame); ls.setWidget(left)
        panel.addWidget(ls,10)

        # Right column: scrollable cards + ALWAYS-VISIBLE pinned action bar at bottom
        right_col=QWidget(); rc=vbox(right_col); rc.setContentsMargins(0,0,0,0); rc.setSpacing(12)
        right=QWidget(); rr=vbox(right); rr.setContentsMargins(0,0,4,0); rr.setSpacing(12)
        rs=QScrollArea(); rs.setWidgetResizable(True); rs.setFrameShape(QFrame.Shape.NoFrame); rs.setWidget(right)
        rc.addWidget(rs,1)
        panel.addWidget(right_col,11)

        # --- LEFT 01: Screenshot ---
        box,b=card('스크린샷','Ctrl+V 붙여넣기 또는 드래그'); ll.addWidget(box)
        self.drop=QLabel('여기에 아이템 스샷을 끌어다 놓거나 Ctrl+V로 붙여넣기\n전체 화면 스샷도 툴팁만 자동으로 잘라 읽습니다'); self.drop.setObjectName('drop'); self.drop.setAlignment(Qt.AlignmentFlag.AlignCenter); self.drop.setMinimumSize(240,114)
        self.preview=QScrollArea(); self.preview.setFrameShape(QFrame.Shape.NoFrame); self.preview.setWidget(self.drop); self.preview.setWidgetResizable(True); self.preview.setMinimumHeight(124); self.preview.setMaximumHeight(165)
        b.addWidget(helpwrap(self.preview,'C-01'),1)
        self.crop_button=button('영역 선택',self.select_region)
        b.addWidget(hbox(helpwrap(button('붙여넣기',self.paste_image),'C-03'),helpwrap(button('파일 열기',self.open_image),'C-02'),helpwrap(self.crop_button,'C-05'),helpwrap(button('지우기',self.clear_image),'C-06')))
        self.zoom=QSlider(Qt.Orientation.Horizontal); self.zoom.setRange(50,400); self.zoom.setValue(100); self.zoom.setMaximumWidth(110); self.zooml=QLabel('100%'); self.zooml.setObjectName('muted'); self.zoom.valueChanged.connect(self.update_preview)
        self.ocr_profile=combo([('auto','자동 (공통 수치)'),('rotw','악마술사의 군림 (3.4)'),('base','파괴의 군주')],'auto')
        self.ocr_profile.setToolTip('획득 당시 게임 버전을 확실히 알 때만 선택하세요. 기본(자동)이 가장 안전합니다.')
        p_lbl=QLabel('버전'); p_lbl.setObjectName('field_label')
        b.addWidget(hbox(helpwrap(self.zoom,'C-04','확대'),self.zooml,p_lbl,self.ocr_profile))

        # --- LEFT 02: Recognized Item ---
        box,b=card('인식된 아이템','스샷 없이도 아이템명·줄임말(구탄/신탄/신라세/샤코 등)을 직접 입력해 검색할 수 있습니다'); ll.addWidget(box,1)
        self.ko=QLineEdit(); self.en=QLineEdit(); self.ko.setPlaceholderText('예: 슬픔, 샤코, 구탄, 신탄, 신라세, 수수'); self.en.setPlaceholderText('예: Grief, Enigma')
        self.kind=combo(KINDS.items(),'other'); self.base=QLineEdit(); self.base.setPlaceholderText('예: 페이즈 블레이드')
        self.sockets=spin(0,6,0); self.eth=QCheckBox('무형(에테리얼)')
        b.addWidget(hbox(helpwrap(self.ko,'C-10','한글'),helpwrap(self.en,'C-11','영문')))
        b.addWidget(hbox(helpwrap(self.kind,'C-12','종류'),helpwrap(self.base,'C-13','베이스')))
        self.conf=QLabel('미인식'); self.conf.setProperty('badge',True); self.conf.setAlignment(Qt.AlignmentFlag.AlignCenter); self.set_conf_badge('미인식')
        b.addWidget(hbox(helpwrap(self.sockets,'C-14','소켓'),helpwrap(self.eth,'C-15'),helpwrap(self.conf,'C-19')))
        self.opt=table(['옵션명','수치','단위','구분'],True); self.opt.horizontalHeader().setSectionResizeMode(0,QHeaderView.ResizeMode.Stretch); self.opt.setColumnWidth(1,66); self.opt.setColumnWidth(2,44); self.opt.setColumnWidth(3,108); self.opt.setMinimumHeight(112); b.addWidget(helpwrap(self.opt,'C-16'),1)
        self.raw=QPlainTextEdit(); self.raw.setReadOnly(True); self.raw.setMaximumHeight(130); self.raw.hide(); b.addWidget(self.raw)
        self.retry=button('다시 인식',self.run_ocr)
        b.addWidget(hbox(helpwrap(button('상세 수정',self.edit),'C-18'),helpwrap(button('옵션 추가',self.add_option),'C-17'),helpwrap(self.retry,'C-21'),helpwrap(button('원문 보기',lambda:self.raw.setVisible(not self.raw.isVisible())),'C-20')))
        self.ko.editingFinished.connect(lambda:self.map_name('ko')); self.en.editingFinished.connect(lambda:self.map_name('en')); self.kind.currentIndexChanged.connect(self._user_edited)
        self.ko.textEdited.connect(self._user_edited); self.en.textEdited.connect(self._user_edited); self.base.textEdited.connect(self._user_edited)
        self.sockets.valueChanged.connect(self._user_edited); self.eth.toggled.connect(self._user_edited)
        self.ko.textChanged.connect(self.update_enabled); self.en.textChanged.connect(self.update_enabled); self.opt.cellChanged.connect(self._opt_edited)
        QShortcut(QKeySequence('Ctrl+V'),self).activated.connect(self.paste_image)

        # --- RIGHT 03: Search Conditions ---
        box,b=card('검색 조건','사이트와 서버를 고르세요'); rr.addWidget(box)
        self.sites={k:QCheckBox(v) for k,v in SITES.items()}
        for cb in self.sites.values():cb.setChecked(True); cb.stateChanged.connect(self.update_enabled)
        b.addWidget(hbox(*(helpwrap(cb,id) for cb,id in zip(self.sites.values(),('C-30','C-31','C-32'))),helpwrap(button('전체 선택',self.toggle_sites),'C-33')))
        self.side=self.radio(b,'구분',[('buy','구매글'),('sell','판매글'),('both','전체')],('C-40','C-41','C-42'),'both')
        self.season=self.radio(b,'래더',choices(['all','ladder','nonladder']),('C-45','C-46','C-47'),'all')
        self.mode=self.radio(b,'모드',[('all','전체'),('sc','소프트코어'),('hc','하드코어')],('C-50','C-51','C-52'),'all')
        self.summary=QLabel(''); self.summary.setProperty('muted',True)
        self.availability=wraptext(''); self.availability.setProperty('muted',True)
        b.addWidget(helpwrap(self.summary,'C-54'))
        b.addWidget(helpwrap(self.availability,'C-34'))
        self.update_availability()

        # Collapsible advanced search options
        self.adv_toggle=QPushButton('▸  세부 조건 더보기  (플랫폼 · 정렬 · 완료글 · 베이스 엄격 일치)')
        self.adv_toggle.setProperty('toggle',True); self.adv_toggle.setCheckable(True); self.adv_toggle.setChecked(False)
        b.addWidget(self.adv_toggle)
        self.adv_panel=QWidget(); adv=vbox(self.adv_panel); adv.setContentsMargins(4,4,4,2); adv.setSpacing(8)
        self.unknown_season=combo([(True,'포함'),(False,'제외')]); self.unknown_mode=combo([(True,'포함'),(False,'제외')])
        adv.addWidget(hbox(helpwrap(self.unknown_season,'C-48','래더 미표기'),helpwrap(self.unknown_mode,'C-53','모드 미표기')))
        self.platform=combo(choices(['all','pc','ps','xbox','switch'])); self.sort=combo(SORT); self.limit=spin(10,100,30)
        adv.addWidget(hbox(helpwrap(self.platform,'C-60','기기'),helpwrap(self.sort,'C-61','정렬'),helpwrap(self.limit,'C-62','최대')))
        self.dedup=QCheckBox('중복 매물 합치기'); self.dedup.setChecked(True); self.completed=QCheckBox('거래완료 글 포함')
        adv.addWidget(hbox(helpwrap(self.dedup,'C-43'),helpwrap(self.completed,'C-63')))
        self.strict_base=QCheckBox('룬워드: 같은 베이스만 보기')
        self.strict_base.setToolTip('기본은 다른 베이스 매물도 함께 보여줍니다. 켜면 같은 베이스만 남깁니다.')
        self.strict_traits=QCheckBox('소켓 · 무형 · 고급 엄격 일치')
        self.strict_traits.setToolTip('켜면 소켓 수나 무형 여부가 다른 매물을 제외합니다.')
        adv.addWidget(self.strict_base); adv.addWidget(self.strict_traits)
        self.adv_panel.setVisible(False)
        def toggle_adv(checked):
            self.adv_panel.setVisible(checked)
            self.adv_toggle.setText(('▾' if checked else '▸') + '  세부 조건 더보기  (플랫폼 · 정렬 · 완료글 · 베이스 엄격 일치)')
        self.adv_toggle.toggled.connect(toggle_adv)
        b.addWidget(self.adv_panel)

        # --- RIGHT 04: Option Numeric Filters (Compact, no dead black void) ---
        box,b=card('옵션 수치 필터','특정 수치 이상만 보고 싶을 때 (선택)'); rr.addWidget(box)
        self.option_choice=combo([]); self.opt_min=QLineEdit(); self.opt_max=QLineEdit(); self.opt_min.setPlaceholderText('최소'); self.opt_max.setPlaceholderText('최대')
        self.opt_min.setMaximumWidth(78); self.opt_max.setMaximumWidth(78)
        b.addWidget(hbox(helpwrap(self.option_choice,'C-70','옵션'),helpwrap(self.opt_min,'C-71','최소'),helpwrap(self.opt_max,'C-72','최대'),helpwrap(button('+ 추가',self.add_filter),'C-73')))
        self.filter_list=QListWidget(); self.filter_list.setMinimumHeight(64); self.filter_list.setMaximumHeight(96); removable=hbox(self.filter_list,button('삭제',self.remove_filter)); b.addWidget(helpwrap(removable,'C-74'))
        self.keyword=combo([(True,'브라우저 검색어에 포함'),(False,'결과에서만 거르기')]); self.ignore=QCheckBox('수치 필터 무시'); b.addWidget(hbox(helpwrap(self.keyword,'C-75'),helpwrap(self.ignore,'C-76')))
        hint=wraptext('비워두면 전체 매물을 불러와 내 아이템과 비슷한 수치 순으로 자동 정렬합니다.'); hint.setObjectName('muted'); b.addWidget(hint)
        rr.addStretch()

        # --- PINNED BOTTOM ACTION BAR ---
        act=QWidget(); act.setObjectName('action_bar'); al=QHBoxLayout(act); al.setContentsMargins(12,12,12,12); al.setSpacing(10)
        self.go=button('시세 검색  (Ctrl+Enter)',lambda:self.search(allow_traderie=True),True); self.go.setMinimumHeight(42)
        self.stop=button('중지',self.stop_search); self.stop.setMinimumHeight(42)
        self.browser=button('브라우저로 열기',self.browser_links); self.browser.setMinimumHeight(42)
        al.addWidget(helpwrap(self.go,'C-80'),3); al.addWidget(helpwrap(self.browser,'C-82'),2); al.addWidget(helpwrap(self.stop,'C-81'),1)
        rc.addWidget(act)

        hot=QShortcut(QKeySequence('Ctrl+Return'),self); hot.activated.connect(lambda: self.go.click() if self.tabs.currentWidget()==self.search_page else None)
        self.fill_options(); return outer

    def radio(self,layout,title,options,ids,default):
        controls={}; g=QButtonGroup(self); lbl=QLabel(title); lbl.setObjectName('field_label'); lbl.setFixedWidth(36); row=[lbl]
        for (key,text),id in zip(options,ids):
            w=QRadioButton(text); w.setChecked(key==default); g.addButton(w); controls[key]=w; row.append(helpwrap(w,id)); w.toggled.connect(self.update_summary)
        layout.addWidget(hbox(*row)); return controls

    @staticmethod
    def selected(rad):return next((k for k,w in rad.items() if w.isChecked()),next(iter(rad)))

    def build_result(self):
        w=QWidget(); l=vbox(w); l.setContentsMargins(0,14,0,6); l.setSpacing(10)
        self.banner=wraptext(''); self.banner.setProperty('muted',True)
        l.addWidget(helpwrap(self.banner,'C-120'))
        self.site_notes=QWidget(); self.site_note_layout=vbox(self.site_notes); self.site_note_layout.setContentsMargins(0,0,0,0); l.addWidget(self.site_notes)
        self.price_card=QFrame(); self.price_card.setObjectName('price_card')
        pc=vbox(self.price_card); pc.setContentsMargins(16,12,16,12); pc.setSpacing(7)
        self.my_rolls_lbl=wraptext(''); self.my_rolls_lbl.setObjectName('price_my')
        div=QFrame(); div.setObjectName('divider')
        self.price_est_lbl=wraptext(''); self.price_est_lbl.setObjectName('price_est')
        pc.addWidget(self.my_rolls_lbl); pc.addWidget(div); pc.addWidget(self.price_est_lbl)
        self.price_card.setVisible(False)
        l.addWidget(self.price_card)
        self.result_text=QLineEdit(); self.result_text.setPlaceholderText('베이스 · 수치 · 가격 검색'); self.result_site=combo([('all','전체'),*SITES.items()]); self.result_season=combo(choices(['all','ladder','nonladder','unknown'])); self.result_mode=combo(choices(['all','sc','hc','unknown']))
        self.result_sim_sort=QCheckBox('비슷한 수치 우선'); self.result_sim_sort.setChecked(True)
        self.result_sim_sort.setToolTip('내 아이템의 핵심 변동 옵션 수치와 비슷한 매물을 위쪽에 보여줍니다.')
        self.result_sim_only=QCheckBox('비슷한 매물만 (70%+)'); self.result_sim_only.setChecked(False)
        self.result_sim_only.setToolTip('핵심 옵션 유사도가 70% 이상인 매물만 골라 봅니다.')
        l.addWidget(hbox(helpwrap(self.result_text,'C-113','찾기'),helpwrap(self.result_site,'C-114','사이트'),helpwrap(self.result_season,'C-115','래더'),helpwrap(self.result_mode,'C-116','모드'),self.result_sim_sort,self.result_sim_only))
        self.result_text.textChanged.connect(self.update_result)
        for c in (self.result_site,self.result_season,self.result_mode): c.currentIndexChanged.connect(self.update_result)
        self.result_sim_sort.toggled.connect(self.update_result)
        self.result_sim_only.toggled.connect(self.update_result)
        self.result=table(RESULT_HEAD); self.result.itemDoubleClicked.connect(lambda c:self.open_result(c.row()));
        self.result.horizontalHeader().setStretchLastSection(False)
        for i,width in enumerate((84,74,66,60,66,360,112,56,124,68)):self.result.setColumnWidth(i,width)
        self.result.horizontalHeader().setSectionResizeMode(5,QHeaderView.ResizeMode.Stretch)
        for i,id in enumerate(('C-101','C-102','C-103','C-104','C-105','C-106','C-107','C-108','C-109','C-110')):
            help_header(self.result.horizontalHeaderItem(i),id)
        l.addWidget(helpwrap(self.result,'C-100'),1)
        self.empty=wraptext('시세 검색을 실행하면 매물이 여기에 표시됩니다.'); self.relax=button('조건 완화',self.relax_filters); l.addWidget(helpwrap(hbox(self.empty,self.relax),'C-119'))
        self.aggregate=wraptext(''); self.aggregate.setProperty('muted',True); l.addWidget(helpwrap(self.aggregate,'C-121'))
        self.refresh=button('새로고침',lambda:self.search(force=True,previous=True)); self.openrow=button('선택 글 열기',lambda:self.open_result(self.result.currentRow()))
        menu=QMenu(self); menu.addAction('CSV 복사',lambda:self.result_export(True)); menu.addAction('CSV 저장',lambda:self.result_export(False)); self.csv=button('CSV ▾'); self.csv.setMenu(menu)
        columns=QMenu(self)
        for i,label in enumerate(RESULT_HEAD):
            a=QAction(label,columns); a.setCheckable(True); a.setChecked(True); a.toggled.connect(lambda val, idx=i:self.result.setColumnHidden(idx,not val)); columns.addAction(a)
        col=button('표시 컬럼 ▾'); col.setMenu(columns)
        l.addWidget(hbox(helpwrap(self.openrow,'C-110'),helpwrap(self.csv,'C-117'),helpwrap(self.refresh,'C-118'),helpwrap(col,'C-112'))); return w

    def build_appraisal(self):
        w=QWidget(); l=vbox(w); l.setContentsMargins(0,12,0,6); l.setSpacing(10)
        # Verdict banner card
        self.appr_card=QFrame(); self.appr_card.setObjectName('card')
        cl=vbox(self.appr_card); cl.setContentsMargins(14,12,14,12); cl.setSpacing(6)
        top_row=QHBoxLayout(); top_row.setContentsMargins(0,0,0,0); top_row.setSpacing(10)
        self.appr_badge=QLabel('판별 대기')
        self.appr_badge.setStyleSheet('font-size:15px;font-weight:700;padding:5px 12px;border:2px solid #808080;background:#eeeeee;color:#000000;')
        self.appr_slot=QLabel(''); self.appr_slot.setStyleSheet('font-size:13px;font-weight:700;color:#000080;')
        top_row.addWidget(self.appr_badge,0); top_row.addWidget(self.appr_slot,1)
        cl.addLayout(top_row)
        self.appr_summary=wraptext('스크린샷을 붙여넣거나 아이템을 입력하면 필수 컷라인 기준 판별 결과가 표시됩니다.')
        self.appr_summary.setStyleSheet('font-size:13px;font-weight:600;color:#000000;')
        cl.addWidget(self.appr_summary)
        self.appr_guard=wraptext('')
        self.appr_guard.setStyleSheet('font-size:12px;font-weight:700;color:#7a003c;background:#fde8ef;border:1px solid #c2185b;padding:5px 8px;')
        self.appr_guard.hide()
        cl.addWidget(self.appr_guard)
        l.addWidget(self.appr_card)

        # Checklist of breakpoint reasons + stat-vs-max table in vertical splitter
        split=QSplitter(Qt.Orientation.Vertical)
        rbox,rb=card('판별 근거 · 필수 컷라인 체크','비싼 아이템을 잘못 버리지 않도록 핵심 컷라인과 특수 고가 보호 규칙을 함께 점검합니다')
        self.appr_reasons=QPlainTextEdit(); self.appr_reasons.setReadOnly(True); self.appr_reasons.setMinimumHeight(96)
        self.appr_reasons.setStyleSheet('background:#ffffff;color:#000000;font-size:12px;')
        rb.addWidget(self.appr_reasons,1)
        split.addWidget(rbox)

        sbox,sb=card('옵션별 수치 vs 최대 수치 비교','현재 수치와 이 아이템/부위에서 붙을 수 있는 최대 수치(범위)·달성률·가격 영향을 비교합니다')
        self.appr_table=table(['옵션명','현재 수치','이 부위/아이템 최대치(범위)','달성률','등급','가격 영향 · 해설'])
        self.appr_table.horizontalHeader().setStretchLastSection(False)
        for i,width in enumerate((150,90,190,68,86,320)): self.appr_table.setColumnWidth(i,width)
        self.appr_table.horizontalHeader().setSectionResizeMode(5,QHeaderView.ResizeMode.Stretch)
        sb.addWidget(self.appr_table,1)
        split.addWidget(sbox)
        split.setStretchFactor(0,2); split.setStretchFactor(1,4)
        l.addWidget(split,1)

        note=wraptext('※ 판별은 디아2 주요 거래 컷라인 기준의 참고 가이드입니다. PVP·저렙듀얼(LLD)·특수 크래프트·신규 메타 아이템은 반드시 결과 탭과 거래소 매물을 함께 확인하세요.')
        note.setProperty('muted',True); l.addWidget(note)
        l.addWidget(hbox(button('판별 결과 복사',self.copy_appraisal),button('결과 탭 보기',lambda:self.tabs.setCurrentWidget(self.result_page)),button('검색 탭으로',lambda:self.tabs.setCurrentWidget(self.search_page))))
        return w

    def update_appraisal(self,*_):
        if not hasattr(self,'appr_table'): return
        item=self.read_item()
        appr=appraise_item(item)
        self._last_appraisal=appr
        self.appr_badge.setText(appr.label)
        self.appr_badge.setStyleSheet(f'font-size:14px;font-weight:700;padding:5px 12px;border:2px solid {appr.fg};background:{appr.bg};color:{appr.fg};')
        self.appr_slot.setText(appr.slot_label)
        self.appr_summary.setText(appr.summary)
        if appr.safeguards:
            self.appr_guard.setText('⚠ 고가 보호 감지 (환 판정 금지): ' + ' · '.join(appr.safeguards))
            self.appr_guard.show()
        else:
            self.appr_guard.hide()
        lines=[f'[{tag}] {text}' for tag,text in appr.reasons]
        for g in appr.safeguards:
            lines.append(f'[고가 보호] {g}')
        self.appr_reasons.setPlainText('\n'.join(lines) if lines else '옵션이 인식되면 필수 컷라인 충족 여부와 판별 사유가 여기에 표시됩니다.')
        rows=[[s.label, s.value_text, s.range_text, (f'{s.pct}%' if s.pct is not None else '-'), s.grade, s.impact] for s in appr.stats]
        fill(self.appr_table, rows)
        for i,s in enumerate(appr.stats):
            self.appr_table.item(i,1).setTextAlignment(Qt.AlignmentFlag.AlignCenter)
            self.appr_table.item(i,3).setTextAlignment(Qt.AlignmentFlag.AlignCenter)
            self.appr_table.item(i,4).setTextAlignment(Qt.AlignmentFlag.AlignCenter)
            if s.missing_required or s.grade=='미달':
                for c in range(6):
                    self.appr_table.item(i,c).setBackground(QBrush(QColor('#fde8ef')))
                    self.appr_table.item(i,c).setForeground(QBrush(QColor('#9b1c1c')))
            elif s.grade=='최상(으뜸)':
                self.appr_table.item(i,4).setForeground(QBrush(QColor('#0f5132')))
                f=self.appr_table.item(i,4).font(); f.setBold(True); self.appr_table.item(i,4).setFont(f)
            elif s.grade=='상급':
                self.appr_table.item(i,4).setForeground(QBrush(QColor('#000080')))
                f=self.appr_table.item(i,4).font(); f.setBold(True); self.appr_table.item(i,4).setFont(f)

    def copy_appraisal(self):
        appr=getattr(self,'_last_appraisal',None)
        if not appr: return
        parts=[f'[{appr.label}] {appr.slot_label}', appr.summary]
        if appr.safeguards:
            parts.append('고가 보호: ' + ' / '.join(appr.safeguards))
        for tag,txt in appr.reasons:
            parts.append(f'- [{tag}] {txt}')
        if appr.stats:
            parts.append('옵션별 최대치 비교:')
            for s in appr.stats:
                pct_s = f' ({s.pct}% · {s.grade})' if s.pct is not None else f' ({s.grade})'
                parts.append(f'  · {s.label}: {s.value_text} / {s.range_text}{pct_s}')
        QApplication.clipboard().setText('\n'.join(parts))
        self.status.setText('아이템 판별 결과를 클립보드에 복사했습니다.')

    def build_history(self):
        w=QWidget(); l=vbox(w); l.setContentsMargins(0,10,0,6); self.h_title=wraptext(''); l.addWidget(self.h_title)
        self.period=combo([(7,'최근 7일'),(30,'최근 30일'),(90,'최근 90일'),(0,'직접 입력')],7); self.days=spin(1,3650,7,'일'); self.days.hide()
        self.h_local=QCheckBox('내 검색 기록'); self.h_site=QCheckBox('사이트 거래완료'); self.h_local.setChecked(True); self.h_site.setChecked(True)
        self.h_season=combo(choices(['all','ladder','nonladder','unknown'])); self.h_mode=combo(choices(['all','sc','hc','unknown'])); self.h_style=combo([('line','꺾은선'),('bar','막대'),('table','표만')])
        self.fetch_history_btn=button('실제 거래내역 조회',self.fetch_site_history,True)
        self.fetch_history_btn.setToolTip('카오스큐브에서 이 아이템의 실제 거래완료 내역(거래일시·옵션·가격)을 불러옵니다.')
        l.addWidget(hbox(helpwrap(hbox(self.period,self.days),'C-130','기간'),helpwrap(hbox(self.h_local,self.h_site),'C-131','출처'),helpwrap(self.h_season,'C-132','래더'),helpwrap(self.h_mode,'C-133','모드'),helpwrap(self.h_style,'C-135','보기'),self.fetch_history_btn))
        self.h_sim_sort=QCheckBox('비슷한 수치 우선'); self.h_sim_sort.setChecked(False)
        self.h_sim_sort.toggled.connect(self.update_history)
        l.addWidget(hbox(helpwrap(wraptext('원문 통화로 구분 · 실제 거래완료 날짜 기준'),'C-134','화폐 기준'),self.h_sim_sort))
        self.chart=Chart(); self.chart.setMinimumHeight(145); self.chart.setMaximumHeight(185)
        l.addWidget(self.chart)
        split=QSplitter(Qt.Orientation.Vertical)
        top_pane=QWidget(); tl=vbox(top_pane); tl.setContentsMargins(0,0,0,0); tl.setSpacing(4)
        self.completed_hdr=QLabel('실제 사이트 거래완료 내역 (더블클릭하면 거래글 열기)'); self.completed_hdr.setProperty('card_title',True)
        tl.addWidget(self.completed_hdr)
        self.completed_table=table(['거래일시','사이트','래더','모드','아이템 · 핵심 수치','거래가','통화','링크'])
        self.completed_table.horizontalHeader().setStretchLastSection(False)
        for i,width in enumerate((126,88,62,56,360,96,52,64)):self.completed_table.setColumnWidth(i,width)
        self.completed_table.horizontalHeader().setSectionResizeMode(4,QHeaderView.ResizeMode.Stretch)
        self.completed_table.itemDoubleClicked.connect(lambda c:self.open_completed(c.row()))
        tl.addWidget(self.completed_table,1)
        bot_pane=QWidget(); bl=vbox(bot_pane); bl.setContentsMargins(0,0,0,0); bl.setSpacing(4)
        sum_hdr=QLabel('날짜별 시세 요약'); sum_hdr.setProperty('card_title',True); bl.addWidget(sum_hdr)
        self.history_table=table(GRAPH_HEAD); help_header(self.history_table.horizontalHeaderItem(len(GRAPH_HEAD)-1),'C-137')
        for n in range(len(GRAPH_HEAD)): self.history_table.setColumnWidth(n,96 if n in (0,8,13) else 74)
        bl.addWidget(helpwrap(self.history_table,'C-136'),1)
        split.addWidget(top_pane); split.addWidget(bot_pane); split.setStretchFactor(0,3); split.setStretchFactor(1,2)
        l.addWidget(split,1)
        self.h_msg=wraptext(); self.h_msg.setProperty('muted',True); l.addWidget(helpwrap(self.h_msg,'C-139'))
        l.addWidget(hbox(helpwrap(button('예전 시세 CSV 내보내기',lambda:export_csv(self,GRAPH_HEAD,self.history_csv)),'C-138'),button('트레더리 룬 가격 원문',self.show_traderie_history)))
        for c in (self.period,self.h_season,self.h_mode,self.h_style): c.currentIndexChanged.connect(self.update_history)
        self.days.valueChanged.connect(self.update_history); self.h_local.toggled.connect(self.update_history); self.h_site.toggled.connect(self.update_history)
        return w

    def build_runs(self):
        w=QWidget(); l=vbox(w); l.setContentsMargins(0,14,0,6); self.runs=table(['실행 시각','아이템','사이트','구분','래더','모드','기기','결과']); self.runs.horizontalHeader().setSectionResizeMode(1,QHeaderView.ResizeMode.Stretch); self.runs.setSelectionMode(QAbstractItemView.SelectionMode.ExtendedSelection)
        for i,width in enumerate((175,370,185,65,70,65,60,65)):self.runs.setColumnWidth(i,width)
        self.runs.itemDoubleClicked.connect(lambda *_:self.restore()); l.addWidget(helpwrap(self.runs,'C-140'),1)
        l.addWidget(hbox(helpwrap(button('조건 다시 불러오기',self.restore),'C-141'),helpwrap(button('선택 기록 삭제',self.delete_runs),'C-142'),helpwrap(button('전체 기록 지우기',lambda:self.delete_runs(True)),'C-143')))
        return w

    def update_enabled(self,*_):
        if not hasattr(self,'go'):return
        ready=bool(self.ko.text().strip() or self.en.text().strip()); sites=any(c.isChecked() for c in self.sites.values()); busy=self.work is not None
        self.go.setEnabled(ready and sites and not busy); self.browser.setEnabled(ready and sites); self.retry.setEnabled(self.image is not None and not busy); self.stop.setEnabled(self.cancel is not None)
        self.crop_button.setEnabled(self.image is not None and not busy)
        if hasattr(self,'refresh'):self.refresh.setEnabled(self.last_query is not None and not busy)
        if hasattr(self,'fetch_history_btn'):self.fetch_history_btn.setEnabled((ready or self.last_query is not None) and not busy)

    def update_availability(self):
        if not hasattr(self,'availability'): return
        if self.settings.get('traderie_enabled'):
            self.availability.setText('자동 검색: 카오스큐브 · 트레더리  ·  인벤은 브라우저로 열기')
        else:
            self.availability.setText('자동 검색: 카오스큐브  ·  트레더리는 우측 상단 [설정]에서 켜기  ·  인벤은 브라우저로 열기')

    def update_summary(self,*_):
        if hasattr(self,'summary'):
            self.summary.setText(f'선택 조건  ·  래더 {LABELS[self.selected(self.season)]} / 모드 {LABELS[self.selected(self.mode)]}')

    def toggle_sites(self):
        state=not all(c.isChecked() for c in self.sites.values())
        for c in self.sites.values():c.setChecked(state)

    def update_preview(self,*_):
        pct=self.zoom.value(); self.zooml.setText(f'{pct}%')
        if not self.pix:return
        fitted=self.pix.scaled(max(self.preview.viewport().width()-8,240),max(self.preview.viewport().height()-8,147),Qt.AspectRatioMode.KeepAspectRatio,Qt.TransformationMode.SmoothTransformation)
        scaled=fitted.scaled(round(fitted.width()*pct/100),round(fitted.height()*pct/100),Qt.AspectRatioMode.KeepAspectRatio,Qt.TransformationMode.SmoothTransformation)
        self.drop.setPixmap(scaled); self.drop.setMinimumSize(max(scaled.width(),220),max(scaled.height(),153))

    def open_image(self):
        paths,_=QFileDialog.getOpenFileNames(self,'아이템 툴팁 열기','','이미지 (*.png *.jpg *.jpeg *.bmp *.webp)')
        if paths:self.read_image(paths[-1])

    def read_image(self,path):
        if self.work is not None: self.status.setText('진행 중인 작업이 끝난 후 다시 시도해 주세요.'); return
        try: self.set_image(load_image(path))
        except (OSError,ValueError,Image.DecompressionBombError):self.status.setText('이미지를 열 수 없습니다. 지원하는 PNG/JPEG/BMP/WebP 파일을 확인해 주세요.')

    def set_image(self,img):
        if img.width*img.height>MAX_PIXELS: self.status.setText('28MP 이하로 잘라서 다시 시도해 주세요.'); return
        if self.work is not None: self.status.setText('진행 중인 작업이 끝난 후 다시 시도해 주세요.'); return
        self.image=img; self.ocr_region=None; im=img.copy(); im.thumbnail((850,700)); self.pix=QPixmap.fromImage(ImageQt.ImageQt(im)); self.update_preview(); self.set_item(Item()); self.run_ocr()

    def clear_image(self):
        if self.work is not None:return
        self.image=None; self.pix=None; self.ocr_region=None; self.ocr_initial=None; self.drop.clear(); self.drop.setText('툴팁 이미지를 여기로 끌어놓으세요\n또는 Ctrl+V로 붙여넣기'); self.drop.setMinimumSize(250,155)
        self.set_item(Item()); self.status.setText('이미지와 현재 인식 결과를 지웠습니다.'); self.update_enabled()

    def dragEnterEvent(self,event):
        if any(url.isLocalFile() and Path(url.toLocalFile()).suffix.lower() in ('.png','.jpg','.jpeg','.bmp','.webp') for url in event.mimeData().urls()):event.acceptProposedAction()

    def dropEvent(self,event):
        urls=[u.toLocalFile() for u in event.mimeData().urls() if u.isLocalFile() and Path(u.toLocalFile()).suffix.lower() in ('.png','.jpg','.jpeg','.bmp','.webp')]
        if urls: event.acceptProposedAction(); self.tabs.setCurrentWidget(self.search_page); self.read_image(urls[-1])

    def paste_image(self):
        cb=QApplication.clipboard(); im=cb.image()
        if not im.isNull():
            self.tabs.setCurrentWidget(self.search_page)
            if im.width()*im.height()>MAX_PIXELS: self.status.setText('28MP 이하로 잘라서 다시 시도해 주세요.'); return
            self.set_image(ImageQt.fromqimage(im).convert('RGB')); return
        paths=[u.toLocalFile() for u in cb.mimeData().urls() if u.isLocalFile() and Path(u.toLocalFile()).suffix.lower() in ('.png','.jpg','.jpeg','.bmp','.webp')]
        if paths:self.read_image(paths[-1]); return
        focused=self.focusWidget()
        if isinstance(focused,(QLineEdit,QPlainTextEdit)) and not focused.isReadOnly():focused.paste()
        else:self.status.setText('클립보드에 이미지가 없습니다.')

    def start_work(self,fn,done,error):
        self.work=Work(fn,self); self.work.result.connect(done); self.work.error.connect(error)
        self.work.progress.connect(lambda key,text:self.status.setText(f'{SITES.get(key,key)}: {text}')); self.work.finished.connect(self.work_done)
        self.progress.setRange(0,0); self.update_enabled(); self.work.start()

    def work_done(self):
        self.work.deleteLater(); self.work=None; self.cancel=None; self.progress.setRange(0,1); self.progress.setValue(1); self.update_enabled()

    def select_region(self):
        if self.work is not None or self.image is None:return
        dlg=QDialog(self); dlg.setWindowTitle('인식 영역 지정'); l=vbox(dlg)
        l.addWidget(wraptext('미리보기에서 툴팁 영역을 드래그한 뒤 인식을 누르세요. 원본 이미지는 유지합니다.'))
        screen=self.screen().availableGeometry(); pix=self.pix.scaled(max(1,screen.width()-80),max(1,screen.height()-180),Qt.AspectRatioMode.KeepAspectRatio,Qt.TransformationMode.SmoothTransformation)
        preview=CropPreview(pix); l.addWidget(preview,0,Qt.AlignmentFlag.AlignHCenter)
        run=button('선택 영역 인식',dlg.accept,True); run.setEnabled(False); preview.selected.connect(run.setEnabled)
        l.addWidget(hbox(button('취소',dlg.reject),button('전체 이미지 인식',lambda:dlg.done(2)),run))
        outcome=dlg.exec()
        if outcome in (1,2):
            self.ocr_region=preview.crop_box(self.image.size) if outcome==1 else None
            self.run_ocr()
        dlg.deleteLater()

    def _user_edited(self, *_):
        if not self.map_busy:
            self.item_gen += 1
            self.update_appraisal()
        self.update_enabled()

    def _opt_edited(self, *_):
        if not self.map_busy:
            self.item_gen += 1
            self.update_appraisal()
        self.fill_options()

    def run_ocr(self):
        if self.work is not None or self.image is None:return
        source=self.image; region=self.ocr_region; langs=[lang for lang in ('ko','en') if self.settings[lang]]
        profile=self.ocr_profile.currentData()
        config={} if profile=='auto' else {'profile':profile}
        gen=self.item_gen
        self.status.setText('선택 영역에서 글자를 읽고 있습니다…' if region else '장치에서 글자를 읽고 있습니다…')
        self.start_work(lambda _:recognize(source.crop(region) if region else source,langs,self.dictionary,**config),lambda out,g=gen:self.ocr_done(out,gen=g),lambda _:self.status.setText('글자를 읽지 못했습니다. 이미지를 더 크게 캡처하거나 ‘상세 수정’에서 직접 입력해 주세요.'))

    def ocr_done(self,output,gen=None):
        item, info = output; self.ocr_initial=item
        if gen is not None and gen != self.item_gen:
            self.status.setText('인식 중 직접 수정한 내용을 유지했습니다. (OCR 결과는 다시 인식으로 적용 가능)')
            return
        self.set_item(item)
        if item.confidence in ('보통','낮음') or item.roll_state.get('mode')=='review':
            info += ' · 이름·종류를 상세 수정에서 확인하세요.'
        self.status.setText(info)
        if warnings:=data_warnings(item):
            self.status.setText(info+f' · 옵션 {len(warnings)}개 확인 필요 (상세 수정)')
        LOG.info('ocr outcome=%s options=%d',item.kind,len(item.options))

    def set_item(self,item):
        self.map_busy=True; self.item=item
        self.ko.setText(item.ko); self.en.setText(item.en); choose(self.kind,item.kind); self.base.setText(item.base); self.sockets.setValue(item.sockets); self.eth.setChecked(item.ethereal); fill_item_options(self.opt,item)
        self.raw.setPlainText(item.raw); self.set_conf_badge('신뢰도 '+item.confidence); self.map_busy=False
        if hasattr(self,'option_choice'): self.option_choice.clear()
        self.fill_options(); self.update_enabled(); self.update_appraisal()

    def map_name(self,source):
        if self.map_busy:return
        primary,other=(self.ko,self.en) if source=='ko' else (self.en,self.ko); text=primary.text().strip()
        if not text:return
        hits,quality=self.dictionary.find(text)
        if len(hits)>1:
            options=[f'{KINDS[k]} · {ko} / {en}' for k,ko,en,_,_ in hits]
            choice,ok=QInputDialog.getItem(self,'아이템 선택','별칭에 해당하는 정확한 품목을 고르세요.',options,0,False)
            if ok:hits=[hits[options.index(choice)]]
        if len(hits)==1:
            kind,ko,en,_,tier=hits[0]
            changed_identity = bool((self.item.ko or self.item.en) and (self.item.kind, self.item.ko, self.item.en) != (kind, ko, en))
            self.map_busy=True
            try:
                self.ko.setText(ko); self.en.setText(en); choose(self.kind,kind)
                if changed_identity:
                    self.base.clear(); self.sockets.setValue(0); self.eth.setChecked(False)
                    self.opt.setRowCount(0); self.raw.clear(); self.filters=[]; self.show_filters()
                    self.item=Item(ko=ko, en=en, kind=kind, tier=tier, confidence='높음')
                else:
                    self.item=replace(self.item,tier=tier)
                self.set_conf_badge('사전 매핑 확인')
            finally:
                self.map_busy=False
            if changed_identity:
                self.fill_options()
        else:
            # Do not silently retain a translation for a previous name after its name was replaced.
            old=getattr(self.item,source)
            if old!=text and other.text()==getattr(self.item,'en' if source=='ko' else 'ko'):other.clear()
            self.set_conf_badge('이름 미확인')
        updated=self.read_item()
        if self.item.roll_state and updated.roll_state!=self.item.roll_state:
            self.set_item(updated)
        else:
            self.item=updated
            self.update_appraisal()

    def read_item(self):
        opts = option_rows(self.opt)
        checks = {} if not opts else self.item.option_checks
        return reconcile(self.item,replace(self.item,ko=self.ko.text().strip(),en=self.en.text().strip(),kind=self.kind.currentData(),base=self.base.text().strip(),sockets=self.sockets.value(),ethereal=self.eth.isChecked(),options=opts,option_checks=checks))

    def edit(self):
        editor=Edit(self,self.read_item(),self.pix)
        try:
            if editor.exec()==QDialog.DialogCode.Accepted:
                self.item_gen += 1
                self.set_item(editor.edited()); self.status.setText('수정 내용을 적용했습니다.');
                if editor.search.isChecked():self.search()
        finally:
            editor.deleteLater()

    def add_option(self):
        t,ok=QInputDialog.getItem(self,'옵션 추가','옵션을 선택하거나 이름을 입력하세요.',[v[0] for v in OPTIONS.values()],0,True)
        if ok and t.strip():
            i=self.opt.rowCount(); self.opt.insertRow(i); self.opt.setItem(i,0,QTableWidgetItem(t)); self.opt.setItem(i,1,QTableWidgetItem('')); self.opt.editItem(self.opt.item(i,1)); self.fill_options()

    def fill_options(self,*_):
        if not hasattr(self,'option_choice') or self.map_busy:return
        prev=self.option_choice.currentData(); self.option_choice.clear(); unique={}
        rolls = item_rolls(self.read_item())
        if rolls is None:
            for row in option_rows(self.opt):
                if number(row[1]) is not None and '캐릭터 레벨에 비례' not in row[0] and 'Based on Character Level' not in row[0]:
                    k = option_key(row[0])
                    if k not in ('def', 'level', 'durability', 'qty'):
                        unique[k] = row[0]
            for k,value in OPTIONS.items():unique.setdefault(k,value[0])
        else:
            unique={key:f'{s.label} ({s.low}~{s.high}{s.unit})' for key,s in rolls.items()}
            # Aggregate armour defence is a manual domestic-site condition, not an item roll.
            if not self.item.roll_state: unique['def']='방어력 합계 (국내 사이트만)'
        for key,name in unique.items():self.option_choice.addItem(name,key)
        if prev:choose(self.option_choice,prev)

    def add_filter(self):
        lo,hi=self.opt_min.text().strip(),self.opt_max.text().strip()
        key=self.option_choice.currentData()
        if key and not lo and not hi:
            # An explicitly selected OCR option can use the edited cell as an exact-match shortcut.
            rolls = item_rolls(self.read_item())
            keys = {key}
            if rolls and key in rolls: keys.add(option_key(rolls[key].label))
            edited=self.read_item()
            matching=[filter_value(edited,key)] if edited.roll_state else [number(x[1]) for x in option_rows(self.opt) if option_key(x[0]) in keys]
            if len(matching)==1 and matching[0] is not None: lo=hi=f'{matching[0]:g}'
        low,high=number(lo),number(hi)
        if not key or (not lo and not hi) or (lo and low is None) or (hi and high is None) or (low is not None and high is not None and low>high):
            self.status.setText('최소/최대값을 숫자로 입력하세요. 최소값은 최대값 이하여야 합니다.'); return
        rolls = item_rolls(self.read_item())
        if rolls is not None and key!='def':
            spec=rolls.get(key)
            if not spec or any(not n.is_integer() or not spec.low<=n<=spec.high for n in (low,high) if n is not None):
                self.status.setText('게임 데이터에 확인된 변동 범위 안의 정수만 추가할 수 있습니다.'); return
        self.filters.append((key,low,high)); self.show_filters(); self.opt_min.clear(); self.opt_max.clear()

    def show_filters(self):
        self.filter_list.clear()
        for k,lo,hi in self.filters:self.filter_list.addItem(f'{OPTIONS.get(k,(k,))[0]} : {lo if lo is not None else "제한 없음"} ~ {hi if hi is not None else "제한 없음"}')

    def remove_filter(self):
        i=self.filter_list.currentRow()
        if i>=0: self.filters.pop(i); self.show_filters()

    def make_query(self):
        q=Query(self.read_item(),[k for k,c in self.sites.items() if c.isChecked()],self.selected(self.side),self.selected(self.season),self.selected(self.mode),self.platform.currentData(),self.unknown_season.currentData(),self.unknown_mode.currentData(),self.sort.currentData(),self.limit.value(),self.dedup.isChecked(),self.filters[:],self.ignore.isChecked(),self.completed.isChecked(),self.keyword.currentData(),strict_runeword_base=self.strict_base.isChecked(),strict_ocr_traits=self.strict_traits.isChecked())
        if q.item.roll_state:
            q.filters=roll_filters(q)
        return q

    def search(self,checked=False,*,force=False,previous=False,allow_traderie=False):
        if self.work is not None:return
        if not previous:
            ko_now, en_now = self.ko.text().strip(), self.en.text().strip()
            if (self.ko.hasFocus() and ko_now) or (ko_now and ko_now != self.item.ko):
                self.map_name('ko')
            elif (self.en.hasFocus() and en_now) or (en_now and en_now != self.item.en):
                self.map_name('en')
            elif ko_now and not en_now and self.kind.currentData()=='other':
                if len(self.dictionary.find(ko_now)[0])==1:
                    self.map_name('ko')
        q=self.last_query if previous else self.make_query()
        if q is None:return
        if not (q.item.ko or q.item.en):self.status.setText('아이템 이름이 비어 있습니다. 인식 결과에서 이름을 확인해 주세요.'); return
        if not q.sites:self.status.setText('검색할 사이트를 하나 이상 선택해 주세요.'); return
        self.cancel=Event(); cancel=self.cancel; self.cache.clear(); self.status.setText('선택한 사이트를 조회합니다…')
        self.start_work(lambda p:self.engine.run(q,force,cancel,p,allow_traderie=allow_traderie),lambda out,qry=q:self.search_done(out,query=qry),lambda _:self.status.setText('검색을 마치지 못했습니다. 로컬 로그 또는 폴더 권한을 확인해 주세요.'))

    def stop_search(self):
        if self.cancel:self.cancel.set(); self.status.setText('진행 중인 안전한 요청까지만 마치고 중지합니다…')

    def search_done(self,output,query=None):
        if query is not None:
            self.last_query=query
        self.rows,self.outcome=output
        self.cache.setText('캐시 포함' if any(r.cached_age is not None for r in self.outcome.values()) else '')
        traderie=self.outcome.get('traderie')
        details=[]
        if traderie and traderie.filter_summary: details.append('트레더리 '+traderie.filter_summary)
        if traderie and traderie.relaxed_count: details.append(f'조건 완화 결과 {traderie.relaxed_count}건 있음')
        if self.cancel and self.cancel.is_set(): details.append('중지됨')
        self.status.setText(' · '.join([f'검색 완료 · 표시 {len(self.rows)}건',*details]))
        self.availability.setText(' · '.join(f'{SITES[k]}: {self.status_name(r.status)}' for k,r in self.outcome.items()))
        self.build_notes(); self.update_result(); self.tabs.setCurrentWidget(self.result_page)

    @staticmethod
    def status_name(s):
        return {'ok':'조회됨','empty':'받은 범위에서 없음','blocked':'자동 조회 불가','limited':'트레더리 접근 제한','unsupported':'조건 미지원','error':'오류'}.get(s,s)

    def build_notes(self):
        while self.site_note_layout.count():
            w=self.site_note_layout.takeAt(0).widget()
            if w:w.deleteLater()
        for k,r in self.outcome.items():
            note=wraptext(f'{SITES[k]}  ·  {self.status_name(r.status)} ({r.result_count}건)  —  {r.message}'+
                          (f'\n{r.filter_summary}' if r.filter_summary else ''))
            note.setObjectName('muted')
            b=button('브라우저로 열기',lambda _,k=k:self.browser_links(site=k)); rline=hbox(note,helpwrap(b,'C-82')); rline.layout().setStretch(0,1)
            self.site_note_layout.addWidget(rline)

    def browser_links(self,checked=False,site=None):
        q=self.last_query if site else self.make_query()
        if not q:return
        dlg=QDialog(self); dlg.setWindowTitle('브라우저로 검색 결과 열기'); dlg.resize(720,560); outer=vbox(dlg)
        scroll=QScrollArea(); scroll.setWidgetResizable(True); content=QWidget(); l=vbox(content); scroll.setWidget(content); outer.addWidget(scroll)
        for k in ([site] if site else q.sites):
            a=ADAPTERS[k]; box,b=group(SITES[k]+'  ·  '+a.reason); l.addWidget(box)
            for link in a.links(q):
                def open_link(_,link=link):
                    if link.copy:QApplication.clipboard().setText(link.copy)
                    self.open_url(link.url,log=False)
                info=wraptext(link.note); row=hbox(helpwrap(button(link.label,open_link),'C-82'),info); row.layout().setStretch(1,1); b.addWidget(row)
        l.addWidget(wraptext('버튼을 누르면 기본 브라우저를 열고 입력할 검색어를 클립보드에 복사합니다. 앱은 로그인하거나 글을 쓰지 않습니다.'))
        outer.addWidget(button('닫기',dlg.reject))
        try:
            dlg.exec()
        finally:
            dlg.deleteLater()

    def open_url(self,url,log=True):
        u=urlsplit(url)
        if u.scheme!='https' or u.hostname not in ('www.chaoscube.co.kr','traderie.com','www.inven.co.kr'):return
        if log:LOG.info('open_listing %s%s',u.hostname,u.path)
        if not QDesktopServices.openUrl(QUrl(url)): self.status.setText('기본 브라우저를 열 수 없습니다.')

    def result_row(self,row):
        """Listing backing the currently displayed table row, or None."""
        cell=self.result.item(row,0) if 0<=row<self.result.rowCount() else None
        return cell.data(Qt.ItemDataRole.UserRole) if cell else None

    def open_result(self,row):
        listing=self.result_row(row)
        if listing is not None:self.open_url(listing.url)

    def display_name(self,item):
        mode=self.settings['name_display']
        if mode=='ko':return item.ko or item.en
        if mode=='en':return item.en or item.ko
        return ' / '.join(x for x in (item.ko,item.en) if x)

    @staticmethod
    def listing_title(r, score=None):
        title=r.title
        if r.site=='traderie':
            if r.kind=='runeword': title+=f'  |  베이스: {r.base or "미표기"}'
            if r.kind=='base' and not r.rarity: title+='  |  품질 미표기'
            if score and score.roll_text: title+='  |  '+score.roll_text
            if r.match_note: title+='  |  '+r.match_note
        elif score and score.roll_text:
            base_title=title.split(' · ',1)[0] if (r.site=='chaoscube' and ' · ' in title) else title
            title=base_title+'  |  '+score.roll_text
        if score and score.tier_note:
            title=f'[티어 다름: {score.tier_note}] '+title
        if score and score.similarity is not None:
            title=f'[유사 {score.similarity}%] '+title
        return title

    @staticmethod
    def values(r, score=None):
        return [SITES[r.site],LABELS[r.side]+(' · 완료' if r.completed else ''),LABELS[r.season],LABELS[r.mode],LABELS[r.platform],Window.listing_title(r,score),r.price_raw or '-',('원문' if r.site=='traderie' and r.price_raw else (r.currency if r.currency!='unknown' else '-')),r.posted or '-',r.url]

    def update_result(self,*_):
        if not hasattr(self,'result'):return
        item=self.last_query.item if self.last_query else self.read_item()
        self.key_rolls=item_key_rolls(item) if (item.ko or item.en) else []
        self.scores={(r.site,r.id):score_listing(r,item,self.key_rolls) for r in self.rows}
        has_scores=any(sc.similarity is not None for sc in self.scores.values())
        text=self.result_text.text().casefold(); site=self.result_site.currentData(); s=self.result_season.currentData(); m=self.result_mode.currentData()
        sim_only=self.result_sim_only.isChecked()
        self.visible_rows=[
            r for r in self.rows
            if (site=='all' or r.site==site) and (s=='all' or r.season==s) and (m=='all' or r.mode==m)
            and (not sim_only or ((sc:=self.scores.get((r.site,r.id))) and sc.similarity is not None and sc.similarity>=70))
            and text in (self.listing_title(r,self.scores.get((r.site,r.id)))+' '+r.price_raw).casefold()
        ]
        if self.result_sim_sort.isChecked() and has_scores:
            self.visible_rows.sort(
                key=lambda r: (
                    (sc:=self.scores.get((r.site,r.id))) is not None and sc.similarity is not None,
                    sc.similarity if (sc and sc.similarity is not None) else -1,
                    bool(sc and sc.same_base),
                ),
                reverse=True,
            )
        cells=[self.values(r,self.scores.get((r.site,r.id)))[:-1]+['열기 ↗'] for r in self.visible_rows]; fill(self.result,cells)
        for i,r in enumerate(self.visible_rows):
            self.result.item(i,0).setData(Qt.ItemDataRole.UserRole,r)
            for c in (1,2,3,4,5,6,9):self.result.item(i,c).setToolTip(r.url if c==9 else str(cells[i][c]))
            for col,v in ((2,r.season),(3,r.mode)):
                color={'ladder':'#0044aa','hc':'#b91c1c','sc':'#166534','unknown':'#666666','nonladder':'#333333'}.get(v,'#000000'); self.result.item(i,col).setForeground(QBrush(QColor(color)))
            self.result.item(i,6).setTextAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
            pfont=self.result.item(i,6).font(); pfont.setBold(True); self.result.item(i,6).setFont(pfont)
            self.result.item(i,6).setForeground(QBrush(QColor('#000000')))
            self.result.item(i,7).setForeground(QBrush(QColor('#333333')))
            self.result.item(i,8).setForeground(QBrush(QColor('#444444')))
            self.result.item(i,9).setForeground(QBrush(QColor('#0000ee')))
            self.result.item(i,9).setTextAlignment(Qt.AlignmentFlag.AlignCenter)
            sc=self.scores.get((r.site,r.id))
            if sc and sc.tier_note:
                self.result.item(i,5).setForeground(QBrush(QColor('#8a4b00')))
            elif sc and sc.similarity is not None:
                if sc.similarity>=80:
                    self.result.item(i,5).setForeground(QBrush(QColor('#0f5132')))
                elif sc.similarity>=65:
                    self.result.item(i,5).setForeground(QBrush(QColor('#000080')))
            if self.last_query and self.last_query.item.key.endswith(':') is False and self.last_query.item.kind=='other':self.result.item(i,5).setText(cells[i][5]+'  [이름 미확인]')
        if self.last_query:
            i=self.last_query.item; self.banner.setText(self.display_name(i)+f'  ·  {LABELS[self.last_query.side]}  ·  매물 {len(self.rows)}건 조회됨 (판매자 호가 기준)')
            my_line,est_line=summarize_prices(self.visible_rows,i,self.key_rolls,self.scores)
            self.my_rolls_lbl.setText(my_line); self.price_est_lbl.setText(est_line); self.price_card.setVisible(True)
        else:
            self.price_card.setVisible(False)
        self.empty.setVisible(not self.visible_rows); self.relax.setVisible(not self.visible_rows and self.last_query is not None)
        if self.last_query and not self.visible_rows:
            found=self.outcome.get('traderie')
            hint=f' 트레더리 조건 완화 결과 {found.relaxed_count}건 있음 (같은 페이지).' if found and found.relaxed_count else ''
            if sim_only and self.rows:
                self.empty.setText('유사도 70% 이상인 매물이 없습니다. 위 ‘비슷한 매물만 (70%+)’ 체크를 풀면 전체 매물을 볼 수 있습니다.')
            else:
                self.empty.setText('조건에 맞는 매물이 없습니다. 조건을 완화하거나 브라우저로 직접 확인해 보세요.'+hint)
        cs=Counter(r.season for r in self.visible_rows); cm=Counter(r.mode for r in self.visible_rows)
        self.aggregate.setText(f'표시 {len(self.visible_rows)}건  ·  래더 {cs["ladder"]} / 비래더 {cs["nonladder"]}  ·  스탠 {cm["sc"]} / 하드 {cm["hc"]}')
        self.openrow.setEnabled(bool(self.visible_rows)); self.csv.setEnabled(bool(self.visible_rows)); self.update_enabled()

    def result_export(self,clip): export_csv(self,RESULT_HEAD,[self.values(r,self.scores.get((r.site,r.id))) for r in self.visible_rows],clip)

    def relax_filters(self):
        self.filters=[]; self.show_filters(); self.strict_base.setChecked(False); self.strict_traits.setChecked(False); self.result_sim_only.setChecked(False)
        found=self.outcome.get('traderie')
        local_only=bool(found and found.relaxed_count)
        if not local_only:
            self.season['all'].setChecked(True); self.mode['all'].setChecked(True); choose(self.platform,'all')
        self.result_text.clear(); choose(self.result_site,'all'); choose(self.result_season,'all'); choose(self.result_mode,'all'); self.tabs.setCurrentWidget(self.search_page)
        self.status.setText(('시장 조건은 유지하고 베이스·OCR 속성·수치 범위를 완화했습니다.' if local_only else
                             '래더·모드·기기 및 옵션 범위를 완화했습니다.')+' 검색 버튼을 다시 누르세요.')

    def change_page(self,index):
        page=self.tabs.widget(index)
        if page is self.appraisal_page:self.update_appraisal()
        elif page is self.history_page:self.update_history()
        elif page is self.runs_page:self.update_runs()

    def open_completed(self, row):
        if 0 <= row < len(self.completed_visible):
            self.open_url(self.completed_visible[row].url)

    def fetch_site_history(self):
        if self.work is not None:
            return
        item = self.read_item()
        item = item if (item.ko or item.en) else (self.last_query.item if self.last_query else item)
        if not (item.ko or item.en):
            self.status.setText('먼저 검색 탭에서 아이템을 인식하거나 이름을 입력해 주세요.')
            return
        season = self.h_season.currentData()
        mode = self.h_mode.currentData()
        if season == 'unknown':
            season = 'all'
        if mode == 'unknown':
            mode = 'all'
        plat = self.platform.currentData() if hasattr(self, 'platform') else 'pc'
        self.cancel = Event()
        cancel = self.cancel
        self.status.setText('카오스큐브에서 실제 거래완료 내역을 불러오고 있습니다…')
        self.start_work(
            lambda p: self.engine.cube_completed_history(item, season=season, mode=mode, platform=plat, cancel=cancel, progress=p),
            lambda out: self.history_fetched(item, out),
            lambda _: self.status.setText('실제 거래내역을 불러오지 못했습니다. 인터넷 연결을 확인해 주세요.'),
        )

    def history_fetched(self, item, output):
        rows, res = output
        self.completed_key = item.key
        self.completed_rows = rows
        self.completed_note = res.message
        self.status.setText(res.message)
        self.update_history()

    def update_history(self,*_):
        selected=self.period.currentData(); self.days.setVisible(selected==0); days=selected or self.days.value()
        sources=[k for k,c in (('local',self.h_local),('site',self.h_site)) if c.isChecked()]
        item=self.read_item(); item=item if item.ko or item.en else (self.last_query.item if self.last_query else item)
        self.h_title.setText((self.display_name(item) or '조회할 아이템을 먼저 입력하세요.')+'   |   실제 사이트 거래완료 내역과 일별 시세를 래더·모드별로 비교합니다.')
        # Load cached completed trades when switching to an item we already fetched
        if item.key and self.completed_key != item.key:
            _, cached = self.store.cache('completed:v1:' + item.key)
            self.completed_key = item.key
            self.completed_rows = [Listing(**row) for row in cached] if isinstance(cached, list) else []
            self.completed_note = ''
        today=date.today()
        start_day=(today-timedelta(days=days-1)).isoformat()
        h_s=self.h_season.currentData(); h_m=self.h_mode.currentData()
        krolls=item_key_rolls(item) if (item.ko or item.en) else []
        c_scores={(r.site,r.id):score_listing(r,item,krolls) for r in self.completed_rows}
        self.completed_visible=[
            r for r in self.completed_rows
            if (h_s=='all' or r.season==h_s) and (h_m=='all' or r.mode==h_m)
            and (not r.posted or r.posted[:10]>=start_day)
        ]
        if self.h_sim_sort.isChecked() and any(sc.similarity is not None for sc in c_scores.values()):
            self.completed_visible.sort(
                key=lambda r: (
                    (sc:=c_scores.get((r.site,r.id))) is not None and sc.similarity is not None,
                    sc.similarity if (sc and sc.similarity is not None) else -1,
                    r.posted or '',
                ),
                reverse=True,
            )
        else:
            self.completed_visible.sort(key=lambda r: r.posted or '', reverse=True)
        c_cells=[
            [
                r.posted or '-',
                SITES.get(r.site,r.site),
                LABELS[r.season],
                LABELS[r.mode],
                self.listing_title(r,c_scores.get((r.site,r.id))),
                r.price_raw or '-',
                r.currency if r.currency!='unknown' else '-',
                '열기 ↗',
            ]
            for r in self.completed_visible
        ]
        fill(self.completed_table,c_cells)
        for i,r in enumerate(self.completed_visible):
            for c in (0,2,3,4,5,7):
                self.completed_table.item(i,c).setToolTip(r.url if c==7 else str(c_cells[i][c]))
            for col,v in ((2,r.season),(3,r.mode)):
                color={'ladder':'#0044aa','hc':'#b91c1c','sc':'#166534','unknown':'#666666','nonladder':'#333333'}.get(v,'#000000')
                self.completed_table.item(i,col).setForeground(QBrush(QColor(color)))
            self.completed_table.item(i,5).setTextAlignment(Qt.AlignmentFlag.AlignRight | Qt.AlignmentFlag.AlignVCenter)
            pfont=self.completed_table.item(i,5).font(); pfont.setBold(True); self.completed_table.item(i,5).setFont(pfont)
            self.completed_table.item(i,7).setForeground(QBrush(QColor('#0000ee')))
            self.completed_table.item(i,7).setTextAlignment(Qt.AlignmentFlag.AlignCenter)
            sc=c_scores.get((r.site,r.id))
            if sc and sc.similarity is not None:
                if sc.similarity>=80:
                    self.completed_table.item(i,4).setForeground(QBrush(QColor('#0f5132')))
                elif sc.similarity>=65:
                    self.completed_table.item(i,4).setForeground(QBrush(QColor('#000080')))
        total_c=len(self.completed_rows); shown_c=len(self.completed_visible)
        self.completed_hdr.setText(
            f'실제 사이트 거래완료 내역 — 최근 {days}일 {shown_c}건'
            + (f' (전체 조회 {total_c}건 중)' if total_c>shown_c else '')
            + '  ·  더블클릭하면 거래글 열기'
        )
        self.history_rows=self.store.history(item.key,days,sources,h_s,h_m)
        self.history_csv=[[r['day'],SITES[r['site']],LABELS[r['season']],LABELS[r['mode']],LABELS[r['side']],LABELS[r['platform']],r['edition'] or '-', '내 기록' if r['source']=='local' else '사이트 완료',r['variant'] or '-',r['currency'],f'{r["median"]:.2f}',f'{r["avg"]:.2f}',f'{r["min"]:g}',f'{r["max"]:g}',r['n']] for r in self.history_rows]
        fill(self.history_table,[a[:-1]+[str(a[-1])+(' · 표본 부족' if a[-1]<=2 else '')] for a in self.history_csv]); self.chart.data(self.history_rows,self.h_style.currentData(),((today-timedelta(days=days-1)).toordinal(),today.toordinal()))
        if not self.completed_rows and not self.history_rows:
            self.h_msg.setText('위 [실제 거래내역 조회] 버튼을 누르면 카오스큐브의 실제 거래완료 날짜와 가격을 불러옵니다.')
        elif total_c and not shown_c:
            self.h_msg.setText(f'최근 {days}일 내 거래완료는 0건입니다. 기간을 30일 또는 90일로 늘리면 {total_c}건의 실제 거래완료 내역을 볼 수 있습니다.')
        else:
            note = self.completed_note or '실제 거래완료 날짜 기준으로 집계했습니다.'
            self.h_msg.setText(note + '  ·  트레더리 원문은 아래 버튼에서 확인할 수 있습니다.')

    def traderie_history_dialog(self):
        dlg=QDialog(self); dlg.setWindowTitle('트레더리 · 예전 시세 원문'); dlg.resize(1020,450); l=vbox(dlg)
        days=self.period.currentData() or self.days.value()
        sources=[k for k,c in (('local',self.h_local),('site',self.h_site)) if c.isChecked()]
        item=self.read_item(); item=item if item.ko or item.en else (self.last_query.item if self.last_query else item)
        rows=self.store.traderie_history(item.key,days,sources,self.h_season.currentData(),self.h_mode.currentData())
        l.addWidget(wraptext(f'{self.display_name(item)}  ·  최근 {days}일 · {len(rows)}행(최대 500행). 원문 대가이며, 완료글도 확인된 체결가가 아닙니다.'))
        cols=['관측일','구분','래더','모드','기기','판본','변형','수량','룬 가격 원문']
        values=[[r['day'],LABELS[r['side']]+(' · 완료' if r['completed'] else ''),LABELS[r['season']],LABELS[r['mode']],LABELS[r['platform']],r['edition'] or '-',r['variant'] or '-',r['quantity'] if r['quantity'] is not None else '-',r['terms']] for r in rows]
        grid=table(cols); grid.setObjectName('traderie_history'); fill(grid,values); l.addWidget(grid,1)
        grid.horizontalHeader().setSectionResizeMode(len(cols)-1,QHeaderView.ResizeMode.Stretch)
        for idx,r in enumerate(rows): grid.item(idx,len(cols)-1).setToolTip(r['terms'])
        l.addWidget(hbox(button('룬 가격 CSV 내보내기',lambda:export_csv(self,cols,values)),button('닫기',dlg.reject)))
        return dlg

    def show_traderie_history(self):
        dlg=self.traderie_history_dialog(); dlg.exec(); dlg.deleteLater()

    def update_runs(self):
        self.history_runs=self.store.runs(); out=[]
        for id,time,data,count in self.history_runs:
            q=Query.from_dict(data); out.append((time.replace('T',' ')[:16]+' UTC',self.display_name(q.item),', '.join(SITES[s] for s in q.sites),LABELS[q.side],LABELS[q.season],LABELS[q.mode],LABELS[q.platform],count))
        fill(self.runs,out)

    def restore(self):
        idx=self.runs.currentRow()
        if idx<0:return
        self.item_gen += 1
        q=Query.from_dict(self.history_runs[idx][2]); self.set_item(q.item)
        for k,v in self.sites.items():v.setChecked(k in q.sites)
        self.side[q.side].setChecked(True); self.season[q.season].setChecked(True); self.mode[q.mode].setChecked(True)
        for w,key in ((self.platform,'platform'),(self.sort,'sort'),(self.unknown_season,'unknown_season'),(self.unknown_mode,'unknown_mode'),(self.keyword,'keyword_options')):choose(w,getattr(q,key))
        self.limit.setValue(q.limit); self.dedup.setChecked(q.dedup); self.completed.setChecked(q.completed); self.ignore.setChecked(q.ignore_options)
        self.strict_base.setChecked(q.strict_runeword_base); self.strict_traits.setChecked(q.strict_ocr_traits)
        self.filters=q.filters; self.show_filters(); self.tabs.setCurrentWidget(self.search_page)
        self.status.setText('이전 조건 복원 · 자동 검색하지 않았습니다.')

    def delete_runs(self,all_rows=False):
        sel=[self.history_runs[idx.row()][0] for idx in self.runs.selectionModel().selectedRows()]
        if all_rows and QMessageBox.question(self,'기록 삭제','검색 기록 전체를 지울까요? 예전 시세는 유지됩니다.')!=QMessageBox.StandardButton.Yes:return
        if all_rows or sel:self.store.delete_runs(None if all_rows else sel); self.update_runs()

    def settings_dialog(self):
        dlg=QDialog(self); dlg.setWindowTitle('설정'); dlg.resize(620,560); l=vbox(dlg); l.setContentsMargins(16,14,16,14); l.setSpacing(12)
        g1,b1=card('사이트 조회 및 캐시'); l.addWidget(g1)
        gap=spin(3,15,self.settings['site_gap'],'초'); ttl=combo([(0,'사용 안 함'),(5,'5분'),(10,'10분'),(30,'30분'),(60,'60분')],self.settings['ttl'])
        b1.addWidget(hbox(helpwrap(gap,'C-150','요청 간격'),helpwrap(ttl,'C-152','캐시 유지')))
        n1=wraptext('최소 3초 간격으로 안전하게 1건씩 조회합니다. 인벤은 브라우저 열기로 확인합니다.'); n1.setObjectName('muted'); b1.addWidget(n1)
        tr_check=QCheckBox('트레더리 자동 조회 켜기 (검색 버튼 클릭 시)'); tr_check.setObjectName('traderie_enabled'); tr_check.setChecked(self.settings['traderie_enabled'])
        tr_check.setToolTip(TERMS_NOTICE); tr_help=button('ⓘ'); tr_help.setFixedWidth(30); tr_help.setToolTip(TERMS_NOTICE)
        tr_help.setAccessibleName('트레더리 자동 조회 이용약관 도움말')
        tr_help.clicked.connect(lambda:QToolTip.showText(tr_help.mapToGlobal(tr_help.rect().bottomLeft()),TERMS_NOTICE,tr_help))
        b1.addWidget(hbox(tr_check,tr_help))
        n2=wraptext('비공식 JSON 조회 · 기본 꺼짐 (약관 안내 ⓘ 참고)'); n2.setObjectName('muted'); b1.addWidget(n2)
        b1.addWidget(helpwrap(button('캐시 비우기',lambda:self.clear_cache(dlg)),'C-153'))

        g2,b2=card('OCR 인식 · 데이터 · 표시'); l.addWidget(g2)
        ko=QCheckBox('한국어'); en=QCheckBox('영어'); ko.setChecked(self.settings['ko']); en.setChecked(self.settings['en']); b2.addWidget(helpwrap(hbox(ko,en),'C-155','OCR 언어'))
        b2.addWidget(helpwrap(wraptext('PaddleOCR PP-OCRv5 한국어 · 기기에서 처리'),'C-154','OCR 방식'))
        folder=wraptext(str(self.store.home)); folder.setObjectName('muted'); folder.setTextInteractionFlags(Qt.TextInteractionFlag.TextSelectableByMouse); b2.addWidget(helpwrap(folder,'C-156','데이터 폴더'))
        days=combo([(n,f'{n}일') for n in (7,30,90)],self.settings['log_days'])
        names=combo([('both','한/영 병기'),('ko','한글만'),('en','영문만')],self.settings['name_display'])
        b2.addWidget(hbox(helpwrap(days,'C-159','로그 보관'),helpwrap(names,'C-161','아이템명')))
        b2.addWidget(hbox(helpwrap(button('SQLite 백업 저장',lambda:self.backup(dlg)),'C-157'),helpwrap(button('검색 조건 초기화',self.reset_filters),'C-160')))
        def save():
            if not (ko.isChecked() or en.isChecked()):QMessageBox.information(dlg,'OCR 언어','언어를 하나 이상 켜 주세요.'); return
            self.settings.update(site_gap=gap.value(),ttl=ttl.currentData(),ko=ko.isChecked(),en=en.isChecked(),log_days=days.currentData(),name_display=names.currentData(),traderie_enabled=tr_check.isChecked()); self.store.save_settings(self.settings)
            prune_logs(self.store.home,days.currentData())
            self.update_availability()
            self.update_result(); self.update_history(); self.update_runs(); dlg.accept()
        l.addWidget(hbox(button('취소',dlg.reject),button('저장',save,True))); return dlg

    def show_settings(self):
        dlg=self.settings_dialog(); dlg.exec(); dlg.deleteLater()

    def clear_cache(self,parent):
        self.store.clear_cache(); self.status.setText('사이트응답 캐시를 비웠습니다.')

    def backup(self,parent):
        dest,_=QFileDialog.getSaveFileName(parent,'로컬 백업 저장','d2r-backup.db','SQLite (*.db)')
        if dest:
            try:self.store.backup(dest)
            except (OSError,ValueError) as e:QMessageBox.warning(parent,'백업 저장 실패',str(e))

    def reset_filters(self):
        for c in self.sites.values():c.setChecked(True)
        self.side['both'].setChecked(True); self.season['all'].setChecked(True); self.mode['all'].setChecked(True)
        choose(self.platform,'all'); choose(self.sort,'latest'); choose(self.unknown_season,True); choose(self.unknown_mode,True); choose(self.keyword,True)
        self.limit.setValue(30); self.dedup.setChecked(True); self.completed.setChecked(False); self.ignore.setChecked(False); self.filters=[]; self.show_filters()

    def closeEvent(self,event):
        if self.work is not None:
            self.stop_search(); event.ignore(); self.status.setText('진행 중인 작업이 끝난 뒤 창을 닫아 주세요.'); return
        super().closeEvent(event)


def main():
    app=QApplication(sys.argv); app.setApplicationName('D2R Trade Scan'); app.setStyle(CleanStyle())
    store=Store(); log_setup(store.home,store.settings()['log_days']); window=Window(store); window.show()
    if len(sys.argv)>1 and Path(sys.argv[1]).is_file():window.read_image(sys.argv[1])
    if '--check-startup' in sys.argv:
        def check():
            print(f'GUI visible={window.isVisible()} tabs={window.tabs.count()} data={store.path.name}',flush=True)
            app.exit(0 if window.isVisible() and window.tabs.count()==5 else 2)
        QTimer.singleShot(320,check)
    return app.exec()

if __name__=='__main__':raise SystemExit(main())
