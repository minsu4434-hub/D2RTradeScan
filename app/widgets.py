from collections import defaultdict
from datetime import date
from html import escape
import csv
import io
import json
from pathlib import Path

from PySide6.QtCore import Qt, QTimer, QPoint, QRectF
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen, QFont
from PySide6.QtWidgets import (QWidget, QLabel, QHBoxLayout, QVBoxLayout, QToolButton,
    QToolTip, QApplication, QComboBox, QTableWidget, QTableWidgetItem, QHeaderView,
    QFileDialog, QAbstractItemView, QRadioButton, QCheckBox, QProxyStyle, QStyle, QFrame)

from model import ROOT, LABELS

SPEC=json.loads((ROOT/'tooltips.json').read_text(encoding='utf-8'))
HEADER_HELP_ROLE=Qt.ItemDataRole.UserRole+1


class CleanStyle(QProxyStyle):
    """Authentic crisp Windows 98 Classic 3D sunken checkboxes and radio buttons."""

    def __init__(self):
        super().__init__('Fusion')

    def pixelMetric(self, metric, option=None, widget=None):
        if metric in (QStyle.PixelMetric.PM_IndicatorWidth, QStyle.PixelMetric.PM_IndicatorHeight,
                      QStyle.PixelMetric.PM_ExclusiveIndicatorWidth, QStyle.PixelMetric.PM_ExclusiveIndicatorHeight):
            return 16
        if metric in (QStyle.PixelMetric.PM_CheckBoxLabelSpacing, QStyle.PixelMetric.PM_RadioButtonLabelSpacing):
            return 7
        return super().pixelMetric(metric, option, widget)

    def drawPrimitive(self, element, option, painter, widget=None):
        if element == QStyle.PrimitiveElement.PE_IndicatorCheckBox:
            painter.save()
            r = option.rect
            side = min(r.width(), r.height(), 16)
            x = r.center().x() - side // 2
            y = r.center().y() - side // 2
            checked = bool(option.state & QStyle.StateFlag.State_On)
            enabled = bool(option.state & QStyle.StateFlag.State_Enabled)
            hovered = bool(option.state & QStyle.StateFlag.State_MouseOver)
            # Sunken Win98 3D checkbox face
            bg = QColor('#e6e3dc') if not enabled else (QColor('#f4f8ff') if hovered else QColor('#ffffff'))
            painter.fillRect(x, y, side, side, bg)
            # Outer top/left shadow (#808080) & bottom/right highlight (#ffffff)
            painter.setPen(QPen(QColor('#808080'), 1))
            painter.drawLine(x, y, x + side - 1, y)
            painter.drawLine(x, y, x, y + side - 1)
            painter.setPen(QPen(QColor('#ffffff'), 1))
            painter.drawLine(x, y + side - 1, x + side - 1, y + side - 1)
            painter.drawLine(x + side - 1, y, x + side - 1, y + side - 1)
            # Inner top/left dark shadow (#404040) & bottom/right face (#d4d0c8)
            painter.setPen(QPen(QColor('#404040'), 1))
            painter.drawLine(x + 1, y + 1, x + side - 2, y + 1)
            painter.drawLine(x + 1, y + 1, x + 1, y + side - 2)
            painter.setPen(QPen(QColor('#d4d0c8'), 1))
            painter.drawLine(x + 1, y + side - 2, x + side - 2, y + side - 2)
            painter.drawLine(x + side - 2, y + 1, x + side - 2, y + side - 2)
            if checked:
                painter.setRenderHint(QPainter.RenderHint.Antialiasing)
                path = QPainterPath()
                path.moveTo(x + side * 0.24, y + side * 0.52)
                path.lineTo(x + side * 0.44, y + side * 0.74)
                path.lineTo(x + side * 0.78, y + side * 0.28)
                tick = QColor('#808080') if not enabled else QColor('#000000')
                painter.setPen(QPen(tick, 2.2, Qt.PenStyle.SolidLine, Qt.PenCapStyle.RoundCap, Qt.PenJoinStyle.RoundJoin))
                painter.setBrush(Qt.BrushStyle.NoBrush)
                painter.drawPath(path)
            painter.restore()
            return
        if element == QStyle.PrimitiveElement.PE_IndicatorRadioButton:
            painter.save()
            painter.setRenderHint(QPainter.RenderHint.Antialiasing)
            r = QRectF(option.rect)
            side = min(r.width(), r.height(), 16.0)
            circ = QRectF(r.center().x() - side / 2 + 0.5, r.center().y() - side / 2 + 0.5, side - 1.0, side - 1.0)
            checked = bool(option.state & QStyle.StateFlag.State_On)
            enabled = bool(option.state & QStyle.StateFlag.State_Enabled)
            hovered = bool(option.state & QStyle.StateFlag.State_MouseOver)
            bg = QColor('#e6e3dc') if not enabled else (QColor('#f4f8ff') if hovered else QColor('#ffffff'))
            border = QColor('#000080') if hovered and enabled else QColor('#404040')
            painter.setPen(QPen(border, 1.5))
            painter.setBrush(bg)
            painter.drawEllipse(circ)
            if checked:
                dot = QColor('#808080') if not enabled else QColor('#000000')
                painter.setPen(Qt.PenStyle.NoPen)
                painter.setBrush(dot)
                painter.drawEllipse(circ.center(), side * 0.22, side * 0.22)
            painter.restore()
            return
        super().drawPrimitive(element, option, painter, widget)


class Help(QToolButton):
    def __init__(self,id):
        super().__init__()
        self.setText('ⓘ'); self.setObjectName('help_'+id); self.setProperty('help',True)
        self.setAccessibleName(SPEC[id][0]+' 도움말'); self.setAccessibleDescription(SPEC[id][2])
        self.setFixedSize(16,16)
        self.setCursor(Qt.CursorShape.PointingHandCursor)
        self.setFocusPolicy(Qt.FocusPolicy.StrongFocus)
        self.timer=QTimer(self); self.timer.setSingleShot(True); self.timer.timeout.connect(self.show_tip)
        self.clicked.connect(self.show_tip)
        self.text_tip=f'<div style="width:330px; white-space:normal">{escape(SPEC[id][2])}</div>'

    def show_tip(self):
        corner=self.window().mapToGlobal(QPoint(0,0)); local=self.mapTo(self.window(),QPoint(0,self.height()+2))
        x=min(local.x(),max(0,self.window().width()-375))
        y=local.y() if local.y()+120<self.window().height() else max(0,local.y()-114)
        QToolTip.showText(corner+QPoint(x,y),self.text_tip,self,self.rect(),12000)

    def enterEvent(self,e):
        super().enterEvent(e); self.timer.start(350)

    def leaveEvent(self,e):
        super().leaveEvent(e); self.timer.stop(); QToolTip.hideText()

    def focusInEvent(self,e):
        super().focusInEvent(e)
        if e.reason() in (Qt.FocusReason.TabFocusReason,Qt.FocusReason.BacktabFocusReason): self.timer.start(350)

    def focusOutEvent(self,e):
        super().focusOutEvent(e); self.timer.stop(); QToolTip.hideText()


def helpwrap(widget,id,title=None):
    holder=QWidget(); line=QHBoxLayout(holder); line.setContentsMargins(0,0,0,0); line.setSpacing(4)
    widget.setObjectName(id)
    if id in SPEC and not widget.toolTip():
        widget.setToolTip(SPEC[id][2])
    if title:
        label=QLabel(title); label.setObjectName('field_label'); label.setBuddy(widget); line.addWidget(label)
        line.addWidget(Help(id)); line.addWidget(widget,1)
    elif isinstance(widget,(QRadioButton,QCheckBox)):
        line.addWidget(widget,0); line.addWidget(Help(id),0); line.addStretch()
    else:
        line.addWidget(widget,1); line.addWidget(Help(id),0,Qt.AlignmentFlag.AlignVCenter)
    return holder


def help_header(item,id):
    item.setData(HEADER_HELP_ROLE,id)
    item.setToolTip(SPEC[id][2]); item.setText(item.text()+' ⓘ')


def card(title, subtitle=''):
    """Clean Windows 98 Classic etched panel with crisp bold black header."""
    box=QFrame(); box.setProperty('card',True)
    lay=QVBoxLayout(box); lay.setContentsMargins(12,10,12,11); lay.setSpacing(8)
    head=QWidget(); hl=QHBoxLayout(head); hl.setContentsMargins(0,0,0,2); hl.setSpacing(8)
    t=QLabel(title); t.setProperty('card_title',True); hl.addWidget(t)
    if subtitle:
        s=QLabel(subtitle); s.setProperty('muted',True); hl.addWidget(s)
    hl.addStretch()
    lay.addWidget(head)
    return box, lay


def combo(entries, default=None):
    w=QComboBox()
    for key,title in entries: w.addItem(title,key)
    if default is not None: choose(w,default)
    return w


def choose(w,val):
    idx=w.findData(val)
    if idx>=0:w.setCurrentIndex(idx)


def choices(values):return [(v,LABELS.get(v,v)) for v in values]


def table(headers,editable=False):
    w=QTableWidget(0,len(headers)); w.setHorizontalHeaderLabels(headers)
    w.verticalHeader().setVisible(False); w.setAlternatingRowColors(True)
    w.setShowGrid(True)
    w.setSelectionBehavior(QAbstractItemView.SelectionBehavior.SelectRows)
    w.setSelectionMode(QAbstractItemView.SelectionMode.SingleSelection)
    if not editable:w.setEditTriggers(QAbstractItemView.EditTrigger.NoEditTriggers)
    w.horizontalHeader().setStretchLastSection(True)
    w.horizontalHeader().setSectionsMovable(not editable)
    w.horizontalHeader().setHighlightSections(False)
    w.verticalHeader().setDefaultSectionSize(29 if not editable else 27)
    return w


def fill(w,rows):
    w.setRowCount(0); w.setRowCount(len(rows))
    for i,row in enumerate(rows):
        for j,v in enumerate(row):
            c=QTableWidgetItem(str(v) if v is not None else ''); w.setItem(i,j,c)


def wraptext(text=''):
    label=QLabel(text); label.setTextFormat(Qt.TextFormat.PlainText); label.setWordWrap(True); return label


def export_csv(parent,headers,rows,clipboard=None):
    def safe(x):
        s=str(x) if x is not None else ''
        return "'"+s if s.lstrip().startswith(('=','+','-','@')) and not _numeric(s) or s.startswith(('\t','\r','\n')) else s
    buf=io.StringIO(newline=''); output=csv.writer(buf); output.writerow(headers)
    output.writerows([safe(x) for x in row] for row in rows)
    if clipboard: QApplication.clipboard().setText(buf.getvalue()); return True
    path,_=QFileDialog.getSaveFileName(parent,'CSV 저장','d2r.csv','CSV (*.csv)')
    if path:
        Path(path).write_bytes(buf.getvalue().encode('utf-8-sig')); return True
    return False


def _numeric(s):
    from model import number
    return number(s) is not None


class Chart(QWidget):
    colors=['#000080','#0f6b3a','#b45309','#7c2d92','#b91c1c','#0e7490']
    def __init__(self):
        super().__init__(); self.setMinimumHeight(190); self.setMouseTracking(True); self.rows=[]; self.points=[]; self.style='line'; self.range=None

    def data(self, rows, style, span=None):
        self.rows=rows; self.style=style; self.range=span; self.setVisible(style!='table'); self.update()

    def paintEvent(self,event):
        from PySide6.QtCore import QPointF, QRectF
        p=QPainter(self); p.setRenderHint(QPainter.RenderHint.Antialiasing)
        p.fillRect(self.rect(),QColor('#ffffff')); p.setPen(QColor('#404040')); self.points=[]
        p.drawRect(0,0,self.width()-1,self.height()-1)
        if not self.rows:
            p.drawText(self.rect(),Qt.AlignmentFlag.AlignCenter,'선택한 조건의 시세 기록이 아직 없습니다.'); return
        groups=defaultdict(list)
        for r in self.rows:
            key=tuple(r[k] for k in ('currency','site','season','mode','side','platform','edition','source','variant'))
            groups[key].append(r)
        groups_by_currency=defaultdict(list)
        for key,points in groups.items():groups_by_currency[key[0]].append((key,points))
        if len(groups_by_currency)>1:
            p.drawText(self.rect(),Qt.AlignmentFlag.AlignCenter,'통화가 여러 개입니다. 아래 표에서 통화별로 비교하세요.'); return
        left=75; width=max(1,self.width()-103); top=19; h=self.height()-56
        days=[date.fromisoformat(r['day']).toordinal() for r in self.rows]
        x0,x1=self.range or (min(days),max(days)); maxv=max(r['median'] for r in self.rows) or 1
        p.setFont(QFont('Malgun Gothic',9)); currency=self.rows[0]['currency']
        for i in range(4):
            y=top+h-h*i/3; p.setPen(QColor('#d4d0c8')); p.drawLine(QPointF(left,y),QPointF(left+width,y))
            p.setPen(QColor('#000000')); p.drawText(QRectF(2,y-9,left-8,18),Qt.AlignmentFlag.AlignRight, f'{maxv*i/3:,.0f}')
        p.drawText(8,13,currency)
        p.drawText(left,top+h+20,date.fromordinal(x0).strftime('%m-%d'))
        p.drawText(left+width-36,top+h+20,date.fromordinal(x1).strftime('%m-%d'))
        for i,(key,rows) in enumerate(groups.items()):
            color=QColor(self.colors[i%len(self.colors)]); previous=None
            for r in sorted(rows,key=lambda x:x['day']):
                x=left+(width*(date.fromisoformat(r['day']).toordinal()-x0)/(x1-x0) if x1>x0 else width/2)
                y=top+h-h*r['median']/maxv
                point=QPointF(x,y)
                if self.style=='bar':
                    rect=QRectF(x-3 + (i%5-2)*3,y,5,top+h-y)
                    p.fillRect(rect,color if r['n']>2 else QColor('#808080'))
                else:
                    if previous:
                        p.setPen(QPen(color,1.6,Qt.PenStyle.DashLine if r['n']<=2 or previous[1]<=2 else Qt.PenStyle.SolidLine)); p.drawLine(previous[0],point)
                    p.setPen(Qt.PenStyle.NoPen); p.setBrush(color if r['n']>2 else QColor('#666666')); p.drawEllipse(point,4,4)
                self.points.append((point,r)); previous=point,r['n']

    def mouseMoveEvent(self,event):
        if not self.points:return
        pos,r=min(self.points,key=lambda t:(t[0]-event.position()).manhattanLength())
        if (pos-event.position()).manhattanLength()<16:
            QToolTip.showText(event.globalPosition().toPoint(),f"{r['day']} · {LABELS[r['season']]} / {LABELS[r['mode']]} · 중앙값 {r['median']:,.2f} {r['currency']} · 표본 {r['n']}건")
        else: QToolTip.hideText()


STYLE='''
/* Windows 98 Classic — Maximum Legibility, High Contrast */
QWidget { background:#d4d0c8; color:#000000; font-family:"Malgun Gothic","Noto Sans KR","Segoe UI"; font-size:13px; }
QMainWindow, QDialog { background:#d4d0c8; }
QScrollArea { background:#d4d0c8; border:0; }
QScrollArea > QWidget > QWidget { background:#d4d0c8; }

/* Iconic Windows 98 Navy Gradient Title Banner */
QWidget#header {
    background:qlineargradient(x1:0, y1:0, x2:1, y2:0, stop:0 #000080, stop:1 #1084d0);
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #404040;
    border-bottom:2px solid #404040;
    padding:4px 8px;
}
QLabel#hero { background:transparent; font-size:16px; font-weight:bold; color:#ffffff; }
QLabel#sub { background:transparent; color:#e6f0ff; font-size:12px; }
QLabel#muted, QLabel[muted="true"] { color:#333333; font-size:12px; }
QLabel#field_label { color:#000000; font-size:12px; font-weight:bold; }

/* Confidence Badges (High-contrast crisp borders) */
QLabel[badge="true"] { border-radius:0px; padding:3px 9px; font-size:12px; font-weight:bold; }
QLabel[badge="true"][level="high"] { background:#dff5e4; color:#0f5132; border:1px solid #0f5132; }
QLabel[badge="true"][level="mid"]  { background:#fff6cc; color:#664d03; border:1px solid #997404; }
QLabel[badge="true"][level="low"]  { background:#fde2e2; color:#842029; border:1px solid #b02a37; }
QLabel[badge="true"][level="none"] { background:#e4e1da; color:#222222; border:1px solid #808080; }

/* Classic Win98 Etched Panels */
QFrame[card="true"] {
    background:#d4d0c8;
    border-top:1px solid #808080;
    border-left:1px solid #808080;
    border-right:1px solid #ffffff;
    border-bottom:1px solid #ffffff;
    border-radius:0px;
}
QLabel[card_title="true"] { color:#000080; font-size:13px; font-weight:bold; }

QGroupBox {
    background:#d4d0c8;
    margin-top:10px;
    padding:12px 10px 10px 10px;
    border-top:1px solid #808080;
    border-left:1px solid #808080;
    border-right:1px solid #ffffff;
    border-bottom:1px solid #ffffff;
    font-weight:bold;
}
QGroupBox::title { subcontrol-origin:margin; left:10px; padding:0 4px; color:#000080; font-size:13px; }

QFrame#divider { background:#808080; max-height:1px; min-height:1px; }
QWidget#action_bar {
    background:#d4d0c8;
    border-top:1px solid #808080;
    border-left:1px solid #808080;
    border-right:1px solid #ffffff;
    border-bottom:1px solid #ffffff;
}

/* Price Summary Box (Crisp cream-white sunken Win98 panel) */
QFrame#price_card {
    background:#fffff5;
    border-top:2px solid #808080;
    border-left:2px solid #808080;
    border-right:2px solid #ffffff;
    border-bottom:2px solid #ffffff;
}
QFrame#price_card QLabel { background:transparent; }
QLabel#price_my { color:#000000; font-size:13px; font-weight:bold; }
QLabel#price_est { color:#000080; font-size:13px; font-weight:bold; }

/* Checkboxes & Radio Buttons */
QCheckBox, QRadioButton {
    color:#000000;
    spacing:7px;
    padding:2px 4px;
    font-size:13px;
}
QCheckBox:disabled, QRadioButton:disabled { color:#707070; }

/* Classic Win98 Raised Buttons */
QPushButton {
    background:#d4d0c8;
    color:#000000;
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #404040;
    border-bottom:2px solid #404040;
    border-radius:0px;
    padding:4px 12px;
    min-height:22px;
}
QPushButton:hover { background:#e2dfd9; }
QPushButton:pressed {
    background:#c8c4bc;
    border-top:2px solid #404040;
    border-left:2px solid #404040;
    border-right:2px solid #ffffff;
    border-bottom:2px solid #ffffff;
}
QPushButton:focus { outline:1px dotted #000000; }
QPushButton:disabled { color:#7a7a7a; }

/* Primary CTA Button (Win98 Classic Navy Raised) */
QPushButton[primary="true"] {
    background:#000080;
    color:#ffffff;
    font-weight:bold;
    font-size:13px;
    border-top:2px solid #6b88d6;
    border-left:2px solid #6b88d6;
    border-right:2px solid #000033;
    border-bottom:2px solid #000033;
    padding:5px 16px;
}
QPushButton[primary="true"]:hover { background:#1044a8; }
QPushButton[primary="true"]:pressed {
    background:#000066;
    border-top:2px solid #000033;
    border-left:2px solid #000033;
    border-right:2px solid #6b88d6;
    border-bottom:2px solid #6b88d6;
}
QPushButton[primary="true"]:disabled {
    background:#a8a49c;
    color:#555555;
    border-top:2px solid #d4d0c8;
    border-left:2px solid #d4d0c8;
    border-right:2px solid #808080;
    border-bottom:2px solid #808080;
}

/* Collapsible Toggle Button */
QPushButton[toggle="true"] {
    background:#e0ddd6;
    color:#000000;
    border-top:1px solid #ffffff;
    border-left:1px solid #ffffff;
    border-right:1px solid #808080;
    border-bottom:1px solid #808080;
    text-align:left;
    padding:5px 10px;
    font-size:12px;
    font-weight:bold;
}
QPushButton[toggle="true"]:hover { background:#eceae4; }

/* Crisp High-Visibility Help Icon (ⓘ) */
QToolButton[help="true"] {
    padding:0;
    margin:0;
    min-height:0;
    border:0;
    border-radius:0px;
    background:transparent;
    color:#000080;
    font-size:12px;
    font-weight:bold;
}
QToolButton[help="true"]:hover, QToolButton[help="true"]:focus {
    background:#ffffff;
    color:#0000cc;
    border-top:1px solid #ffffff;
    border-left:1px solid #ffffff;
    border-right:1px solid #404040;
    border-bottom:1px solid #404040;
}

/* Sunken White Inputs & Combos */
QLineEdit, QSpinBox, QComboBox {
    background:#ffffff;
    color:#000000;
    border-top:2px solid #808080;
    border-left:2px solid #808080;
    border-right:2px solid #ffffff;
    border-bottom:2px solid #ffffff;
    border-radius:0px;
    padding:3px 7px;
    min-height:22px;
}
QLineEdit:focus, QSpinBox:focus, QComboBox:focus {
    border-top:2px solid #000080;
    border-left:2px solid #000080;
}
QComboBox QAbstractItemView {
    background:#ffffff;
    color:#000000;
    border:1px solid #404040;
    selection-background-color:#000080;
    selection-color:#ffffff;
    outline:0;
}

/* Classic Windows 98 3D Tabs */
QTabWidget::pane {
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #404040;
    border-bottom:2px solid #404040;
    background:#d4d0c8;
    top:-2px;
    padding:4px 8px;
}
QTabBar::tab {
    padding:6px 14px;
    margin-right:2px;
    margin-top:3px;
    background:#c6c2ba;
    color:#000000;
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #404040;
    border-bottom:0;
    border-top-left-radius:2px;
    border-top-right-radius:2px;
    font-weight:normal;
}
QTabBar::tab:hover { background:#dcd9d2; }
QTabBar::tab:selected {
    margin-top:0px;
    padding-bottom:8px;
    background:#d4d0c8;
    color:#000080;
    font-weight:bold;
}

/* Crisp White Sunken Tables & Lists */
QTableWidget {
    background:#ffffff;
    alternate-background-color:#f4f3ef;
    gridline-color:#d8d5ce;
    color:#000000;
    border-top:2px solid #808080;
    border-left:2px solid #808080;
    border-right:2px solid #ffffff;
    border-bottom:2px solid #ffffff;
    selection-background-color:#000080;
    selection-color:#ffffff;
    outline:0;
}
QTableWidget::item { padding:3px 6px; }
QHeaderView::section {
    background:#d4d0c8;
    color:#000000;
    padding:5px 7px;
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #808080;
    border-bottom:2px solid #808080;
    font-weight:bold;
    font-size:12px;
}
QListWidget, QPlainTextEdit {
    background:#ffffff;
    color:#000000;
    border-top:2px solid #808080;
    border-left:2px solid #808080;
    border-right:2px solid #ffffff;
    border-bottom:2px solid #ffffff;
    padding:4px;
}
QListWidget::item { padding:3px 5px; }
QListWidget::item:selected { background:#000080; color:#ffffff; }

/* Drop Zone */
QLabel#drop {
    background:#ffffff;
    border-top:2px solid #808080;
    border-left:2px solid #808080;
    border-right:2px solid #ffffff;
    border-bottom:2px solid #ffffff;
    color:#222222;
    font-size:13px;
    padding:8px;
}

/* Slider */
QSlider::groove:horizontal {
    height:4px;
    background:#ffffff;
    border-top:1px solid #808080;
    border-left:1px solid #808080;
    border-right:1px solid #ffffff;
    border-bottom:1px solid #ffffff;
}
QSlider::sub-page:horizontal { background:#000080; }
QSlider::handle:horizontal {
    width:11px;
    height:18px;
    margin:-7px 0;
    background:#d4d0c8;
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #404040;
    border-bottom:2px solid #404040;
}

/* Classic Win98 Yellow Tooltip & Chunky Navy Progress */
QToolTip {
    color:#000000;
    background:#ffffe1;
    border:1px solid #000000;
    padding:6px 8px;
    font-size:12px;
}
QProgressBar {
    background:#ffffff;
    border-top:2px solid #808080;
    border-left:2px solid #808080;
    border-right:2px solid #ffffff;
    border-bottom:2px solid #ffffff;
    min-height:12px;
    max-height:12px;
}
QProgressBar::chunk { background:#000080; width:10px; margin:1px; }

/* Classic Win98 Scrollbars */
QScrollBar:vertical { background:#e4e2dc; width:15px; margin:0; }
QScrollBar::handle:vertical {
    background:#d4d0c8;
    min-height:24px;
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #404040;
    border-bottom:2px solid #404040;
}
QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height:0; }
QScrollBar:horizontal { background:#e4e2dc; height:15px; margin:0; }
QScrollBar::handle:horizontal {
    background:#d4d0c8;
    min-width:24px;
    border-top:2px solid #ffffff;
    border-left:2px solid #ffffff;
    border-right:2px solid #404040;
    border-bottom:2px solid #404040;
}
QScrollBar::add-line:horizontal, QScrollBar::sub-line:horizontal { width:0; }
'''
