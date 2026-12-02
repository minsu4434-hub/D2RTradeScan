"""Check help attached to instantiated Qt controls, not just tooltips.json."""
import csv
import json
import re
from html import escape
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QTabBar, QTableWidget, QWidget

from widgets import HEADER_HELP_ROLE, Help, SPEC

ABSENT = {
    'C-22': '로컬 교정 학습 미구현: 현재 편집은 이번 검색에만 적용. 학습용 원문-수정 대응 및 저장·오학습 방지 정책이 없음.',
    'C-94': '행별 원본 위치 강조 미구현: OCR에서 텍스트만 보관하며 편집 행에 대응하는 원본 좌표가 없음. 나란히 대조/원문 보기는 지원.',
    'C-111': '매물 즐겨찾기 미구현: 매물 별표 상태 및 지속 저장소가 없음.',
    'C-144': '즐겨찾기만 보기 미구현: 매물 즐겨찾기 저장·조회(C-111)가 선행되어야 함. 검색 기록은 별도 지원.',
    'C-151': '사이트 간 자동 요청 간격 적용 대상 없음: 카오스큐브만 자동 요청. 트레더리·인벤은 링크 전용. C-150 사이트 내 최소 3초 유지.',
    'C-158': '룬 환산표 편집 미구현: 검증된 자동 수집은 CP 위주이며 원문 통화별 집계를 유지. 환산 정책·복합 가격 검증 선행 필요.',
    'C-162': '범위 제외: 예기치 않은 카오스큐브 네트워크 조회를 피하기 위해 OCR 뒤에도 사용자가 명시적으로 검색을 실행해야 함.',
}
PARTIAL = {
    'C-134': '동작 중인 원문 통화 기준은 표시/도움말 적용. 룬 환산 선택은 미구현.',
    'C-154': 'PaddleOCR 한국어 단일 엔진 표시/도움말 적용.',
}
ID_PATTERN = re.compile(r'C-\d+')
DIRECT = Qt.FindChildOption.FindDirectChildrenOnly


def inspect_screen(root, screen):
    """Capture actual controls, sibling help icons, tab buttons and table headers."""
    checks = []
    icon_links = set()

    def observe(cid, where, issues):
        checks.append({'id': cid, 'where': f'{screen}/{where}', 'issues': issues})

    def check_icon(cid, icon):
        if icon is None:
            return ['missing ⓘ']
        icon_links.add(icon)
        issues = []
        if icon.text() != 'ⓘ' or icon.isHidden():
            issues.append('ⓘ not shown')
        if cid not in SPEC or icon.accessibleDescription() != SPEC[cid][2] or f'>{escape(SPEC[cid][2])}</div>' not in icon.text_tip:
            issues.append('help text mismatch')
        if icon.focusPolicy() == Qt.FocusPolicy.NoFocus:
            issues.append('ⓘ not keyboard focusable')
        return issues

    widgets = [w for w in root.findChildren(QWidget) if w.window() is root.window()]
    for w in widgets:
        cid = w.objectName()
        if ID_PATTERN.fullmatch(cid) and not isinstance(w, Help):
            icon = w.parentWidget().findChild(Help, 'help_'+cid, DIRECT)
            where = f'{type(w).__name__}:{cid}'
            issues = check_icon(cid, icon)
            if not w.parentWidget().layout() or w.parentWidget().layout().indexOf(w) < 0:
                issues.append('control not in layout')
            if icon and w.parentWidget().layout() and w.parentWidget().layout().indexOf(icon) < 0:
                issues.append('ⓘ not in layout')
            observe(cid, where, issues)
        if isinstance(w, QTabBar):
            for i in range(w.count()):
                icon = w.tabButton(i, QTabBar.ButtonPosition.RightSide)
                if isinstance(icon, Help):
                    cid = icon.objectName().removeprefix('help_')
                    observe(cid, f'tab:{w.tabText(i)}', check_icon(cid, icon))
        if isinstance(w, QTableWidget):
            for col in range(w.columnCount()):
                item = w.horizontalHeaderItem(col)
                cid = item.data(HEADER_HELP_ROLE) if item else None
                if cid:
                    issues = []
                    if cid not in SPEC or item.toolTip() != SPEC[cid][2]:
                        issues.append('header help text missing or mismatched')
                    if not item.text().endswith((' ⓘ', ' ?')):
                        issues.append('header help mark missing')
                    observe(cid, f'header:{w.objectName()}[{col}] {item.text()}', issues)
    for icon in (w for w in widgets if isinstance(w, Help) and w not in icon_links):
        observe(icon.objectName().removeprefix('help_'), 'orphan:' + icon.objectName(), ['ⓘ has no matching control'])
    return checks


def assemble(checks):
    definitions = set(SPEC)
    records = []
    for cid in sorted(definitions):
        matches = [c for c in checks if c['id'] == cid]
        if cid in ABSENT:
            status = 'unexpected_control' if matches else 'unimplemented'
            reason = ABSENT[cid]
        elif not matches:
            status, reason = 'missing_control', '구현 예정/정상 배치 대상이나 런타임에서 위젯/헤더가 관측되지 않음.'
        elif any(c['issues'] for c in matches):
            status, reason = 'binding_missing_or_invalid', '컨트롤은 존재하나 도움말 누락·연결 이상·문구 불일치.'
        else:
            status = 'bound_partial' if cid in PARTIAL else 'bound'
            reason = PARTIAL.get(cid, '')
        records.append({'id': cid, 'label': SPEC[cid][0], 'priority': SPEC[cid][1], 'status': status,
                        'reason': reason, 'bindings': matches})
    bound = ('bound', 'bound_partial')
    unexpected = sorted({c['id'] for c in checks} - definitions)
    problems = [r['id'] for r in records if r['status'] not in (*bound, 'unimplemented')]
    must = [r for r in records if r['priority'] == 'MUST']
    missing_must = [r['id'] for r in must if r['status'] != 'bound']
    assert not ((set(ABSENT) | set(PARTIAL)) - definitions or set(ABSENT) & set(PARTIAL)), 'invalid exception IDs'
    return {'defined': len(records), 'bound': sum(r['status'] in bound for r in records),
            'full': sum(r['status'] == 'bound' for r in records),
            'partial': [r['id'] for r in records if r['status'] == 'bound_partial'],
            'unimplemented': [r['id'] for r in records if r['status'] == 'unimplemented'],
            'missing_control': [r['id'] for r in records if r['status'] == 'missing_control'],
            'binding_missing_or_invalid': [r['id'] for r in records if r['status'] == 'binding_missing_or_invalid'],
            'unexpected': problems+unexpected, 'must': len(must), 'missing_must': missing_must,
            't22_strict': not missing_must and not unexpected and all(r['status'] == 'bound' for r in records),
            'records': records}


def write_report(report, folder):
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    (folder/'runtime-tooltips.json').write_text(json.dumps(report, ensure_ascii=False, indent=2)+'\n', encoding='utf-8')
    with (folder/'runtime-tooltips.csv').open('w', encoding='utf-8-sig', newline='') as out:
        fields = ['id','label','priority','status','reason','locations','issues']
        writer = csv.DictWriter(out, fieldnames=fields)
        writer.writeheader()
        for row in report['records']:
            data = {k:row[k] for k in fields[:5]}
            data['locations'] = ' | '.join(c['where'] for c in row['bindings'])
            data['issues'] = ' | '.join(f"{c['where']}: {', '.join(c['issues'])}" for c in row['bindings'] if c['issues'])
            writer.writerow(data)
