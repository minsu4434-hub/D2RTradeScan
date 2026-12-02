from dataclasses import dataclass, field, asdict, replace
import csv
import difflib
import math
from pathlib import Path
import re
import unicodedata
from game_data import NAMED, load_game

ROOT = Path(__file__).resolve().parent
LABELS = dict(ladder='래더', nonladder='비래더', sc='스탠', hc='하드', unknown='미표기', all='전체', buy='구매', sell='판매', both='둘 다', pc='PC', ps='플레이스테이션', xbox='엑스박스', switch='스위치',multi='복수 기기')
SITES = dict(traderie='트레더리', chaoscube='카오스큐브', inven='인벤')
KINDS = dict(unique='유니크', set='세트', runeword='룬워드', rune='룬', base='베이스', charm='참', jewel='주얼', rare='레어', magic='매직', other='기타')
OPTIONS = {
    'max_res': ('최대 저항', 'maximum resist'), 'ed': ('증가 피해', 'enhanced damage', '피해 증가'),
    'edef': ('방어력 증가', '증가 방어', 'enhanced defense'), 'ias': ('공격 속도', 'increased attack speed'),
    'fcr': ('시전 속도', 'faster cast rate', '패캐', '시킨 속도', '시진해 속도'), '@res': ('모든 저항', 'all resistances', 'all resist', '올레'),
    'life': ('생명력', '생명', 'life'), 'mana_regen': ('마나 재생', 'regenerate mana'), 'mana': ('마나', 'mana'), 'dex': ('민첩', 'dexterity'),
    'str': ('힘', 'strength'), 'vit': ('활력', 'vitality'), 'energy': ('마력', 'energy'),
    'mf': ('매직 아이템 발견', '마법 아이템 발견', 'magic items', 'magic ltems', '매찬'), 'gf': ('골드 발견', 'extra gold', '금화 획득', '괴물에게서 얻는 금화'),
    'def': ('방어력', 'defense'), 'max_dmg': ('최대 피해', 'maximum damage', '맥뎀'), 'min_dmg': ('최소 피해', 'minimum damage', '민뎀'),
    'dmg': ('피해', 'damage'), 'cb': ('강타 확률', 'crushing blow'), 'sockets': ('소켓', '홈', 'socket', 'socketed'),
    'skills': ('모든 기술', 'all skills', 'aii skills'), 'class_skills': ('직업 기술', 'class skills'), 'aura': ('오라', 'aura'),
    'level': ('요구 레벨', '필요 레벨', 'required level', 'level required', 'required levei'), 'durability': ('내구도', 'durability'),
    'qty': ('수량', 'quantity', 'stack size'), 'dr': ('피해 감소', 'damage reduced'),
    'fhr': ('타격 회복 속도', 'faster hit recovery'), 'frw': ('달리기/걷기 속도', 'faster run/walk', '달리기'),
    'ar': ('명중률', 'attack rating'), 'cold_res': ('냉기 저항', 'cold resist'),
    'fire_res': ('화염 저항', 'fire resist'), 'light_res': ('번개 저항', 'lightning resist'),
    'poison_res': ('독 저항', 'poison resist'),
    'bonus_def': ('추가 방어력',), 'flat_dr': ('물리 피해 감소 (수치)',),
    'heal_kill': ('적 처치 시 생명력',), 'mana_kill': ('적 처치 시 마나',),
}
OPTION_ALIASES = [(alias, key) for key, aliases in OPTIONS.items() for alias in aliases]
NUM = re.compile(r'(?<![\d.,])([+\-−]?\s*\d+(?:[.,]\d+)?)\s*(%)?')


def normalize_d2r_stat(text):
    """Fix D2R font-specific OCR confusions before NFKC turns ② into 2."""
    s = str(text)
    # D2R slashed zero (0) is frequently read as ② or Ø/ø inside numbers.
    # Only replace ② when adjacent to digits or numeric | / I, never standalone badges.
    s = re.sub(r'(?<=[+−-])\s*[|I]\s*②', '10', s)
    s = re.sub(r'(?<=\d)②', '0', s)
    s = re.sub(r'②(?=\d)', '0', s)
    s = re.sub(r'(?<=[+−\-\d:])[Øø]|[Øø](?=[\d%])', '0', s)
    # D2R ornate '+' confusions (†, ≠, ±) right before numeric tokens.
    s = re.sub(r'(?<=[가-힣A-Za-z\s])[†≠±](?=\s*[0-9|I])', '+', s)
    if '내구도' in s:
        s = re.sub(r'(?<=\d)[|I](?=/\d)', '1', s)
    else:
        s = re.sub(r'(?<=[+−-])\s*[|I]\s*[|I](?=\s*(?:%|$|증가|감소|[^\w가-힣]))', '11', s)
        s = re.sub(r'(?<=[+−-])\s*[|I](?=\d)', '1', s)
        s = re.sub(r'(?<=\d)[|I](?=\d|\s*(?:%|$|증가|감소))', '1', s)
        s = re.sub(r'(?<=[가-힣\s])[|I](?=-\d)', '1', s)
    return s


def normalized(text):
    return ' '.join(unicodedata.normalize('NFKC', re.sub(r'ÿc.', '', str(text))).translate(str.maketrans('’‘−–', "''--")).casefold().split())


def compact(text):
    return re.sub(r'[^\w]', '', normalized(text)).replace('_', '')


OPTION_TOKENS = [(compact(alias), key) for alias, key in OPTION_ALIASES]
CHARM_SUFFIX = re.compile(r'(작은\s*부적|큰\s*부적|거대\s*부적)\W*$')
GEAR_HEADER = re.compile(r'^[\W\d]*(?:(?:[1-6]\s*(?:홈|소켓)|ethereal|superior|에테리얼|고급)\W+)+', re.I)


def header_candidates(line):
    text = unicodedata.normalize('NFKC', line).translate(str.maketrans('〔〕【】〈〉', '[][]()')).strip()
    text = re.sub(r'^\s*[\[(]\s*(고급|무형|에테리얼)\s*[\])]\s*', '', text)
    text = GEAR_HEADER.sub('', text)
    yield text
    # Only remove a filter's bracketed stat/TC annotation, not parenthesized names.
    if suffix := re.search(r'\[\s*\d{2,}[^]]*', text):
        yield text[:suffix.start()].strip()
    # A leading rune number only has meaning on a line ending in 룬.
    if re.search(r'룬\W*$', text):
        yield re.sub(r'^\s*[\[(]?\s*\d{1,2}\s*[\])]?[\s.:\-]*', '', text)


def title_body(line):
    """Tooltip instructions and stat headers are never independent titles."""
    text = normalized(line)
    return bool(re.search(r'삽입\s*가능|홈이\s*있는\s*아이템|소지품에\s*보관|보너스\s*획득|클릭|길게\s*눌러|\b(?:shift|ctrl|alt|insert into|keep in inventory)\b|(?:비교|판매|구매)\s*(?:가격|비용)|(?:계열|공격)\s*-?\s*(?:매우\s*)?(?:느린|빠른|보통)|수리\s*불가|(?:요구|필요)\s*(?:레벨|힘|민첩)|^(?:\W)*(?:방어력|내구도|양손 피해|한손 피해|막기 확률)(?:\W|$)|(?:전용|미확인)\W*$', text))


def option_key(name):
    x = normalized(name)
    if x in OPTIONS:
        return x
    # The Korean SD tooltip uses a different required-level label. Scope
    # the WinRT '레를' misspelling to that exact label plus a numeric value.
    if re.match(r'^착용\s*가능한\s*레(?:벨|를)\s*[:.·•]?\s*\d', x):
        return 'level'
    if re.search(r'필요\s*힘|필요\s*민첩|required strength|required dexterity|requirements', x):
        return compact(x)
    c = compact(x)
    if c.startswith(('적의','대상의','악마에게주는','언데드에게주는')) or '캐릭터레벨에비례' in c or 'basedoncharacterlevel' in c or re.fullmatch(r'(?:한손|양손|화염|냉기|번개|마법)피해(?:추가)?', c) or re.search(r'(?:최소|최대)(?:화염|냉기|번개|독)피해|(?:minimum|maximum)(?:fire|cold|lightning|poison)damage', c):
        return c
    if re.search(r'피해\s*[+−-]?\s*\d+\s*%\s*증가', x):
        return 'ed'
    if re.search(r'방어력\s*[+−-]?\s*\d+\s*%\s*증가', x):
        return 'edef'
    if re.search(r'피해\s*\d+\s*%\s*감소', x):
        return 'dr'
    hits = [(len(token), key) for token, key in OPTION_TOKENS if token in c]
    return max(hits)[1] if hits else compact(x)


def parse_option(text):
    text = unicodedata.normalize('NFKC', normalize_d2r_stat(text)).replace('−', '-')
    if re.search(r'홈이\s*있는\s*아이템|왼쪽\s*클릭|길게\s*눌러|^\s*\(?(?:고급|superior)\b', text, re.I):
        return None
    key = option_key(text)
    if key != 'durability':
        text = re.sub(r'(?<=\d)[Øø](?=\s*0\s*/\s*0)', '0', text)
        text = re.sub(r'(?<=\d)\s*0\s*/\s*0(?=\s*(?:$|증가|감소))', '%', text)
        key = option_key(text)
    if (key=='sockets' or re.search(r'호\s*이음\s*\(',text)) and (socket_count := re.search(r'(?:홈\s*(?:있음)?|소켓|호\s*이음)\s*[:\[(]?\s*([1-6])\s*[\])]?(?!\d)',text)):
        return ['소켓', socket_count[1], '']
    matches = list(NUM.finditer(text))
    m = next((x for x in matches if x[2] and key!='def'), matches[0] if matches else None)
    if not m or not re.search(r'[^\W\d_]', text):
        return None
    val = float(re.sub(r'\s', '', m[1]).replace(',', ''))
    return [OPTIONS.get(key, (text.strip(),))[0], f'{val:g}', m[2] or '']


def number(x):
    try:
        result = float(x)
        return result if math.isfinite(result) else None
    except (TypeError, ValueError):
        return None


@dataclass
class Item:
    ko: str = ''
    en: str = ''
    kind: str = 'other'
    base: str = ''
    sockets: int = 0
    ethereal: bool = False
    options: list = field(default_factory=list)
    raw: str = ''
    confidence: str = '미확인'
    tier: str = ''
    quantity: int | None = None
    superior: bool = False
    level: int | None = None
    durability: str = ''
    option_checks: dict = field(default_factory=dict)

    annotations: list = field(default_factory=list)
    roll_state: dict = field(default_factory=dict)

    @property
    def key(self):
        return f'{self.kind}:' + re.sub(r'[^\w]+', '_', normalized(self.en or self.ko)).strip('_')


class Dictionary:
    def __init__(self, extra=None):
        self.game = load_game()
        self.entries = []
        for path in (ROOT / 'items.csv', extra):
            if path and path.is_file():
                with path.open(encoding='utf-8-sig', newline='') as stream:
                    for r in csv.DictReader(stream):
                        if r.get('kind') in KINDS and r.get('ko') and r.get('en'):
                            self.entries.append((r['kind'], r['ko'], r['en'], r.get('aliases','').split('|'), r.get('tier','')))
        en = 'El Eld Tir Nef Eth Ith Tal Ral Ort Thul Amn Sol Shael Dol Hel Io Lum Ko Fal Lem Pul Um Mal Ist Gul Vex Ohm Lo Sur Ber Jah Cham Zod'.split()
        ko = '엘 엘드 티르 네프 에드 아이드 탈 랄 오르트 주울 앰 솔 샤엘 돌 헬 이오 룸 코 팔 렘 풀 우움 말 이스트 굴 벡스 오움 로 수르 베르 자 참 조드'.split()
        self.entries += [('rune', k+' 룬', e+' Rune', [k, e, k+'룬'], '') for k, e in zip(ko,en)]
        self.index = {}
        for row in self.entries:
            for name in [row[1], row[2], *row[3]]:
                if compact(name):
                    matches = self.index.setdefault(compact(name), [])
                    if row not in matches:
                        matches.append(row)
        self.fuzzy_index = {k:v for k,v in self.index.items() if len(v)==1 and
                            k in {compact(v[0][1]),compact(v[0][2])}}
        self.game_exact = {}
        existing = {(r[0],compact(r[2])):r for r in self.entries}
        for kind,ko,en in self.game.named:
            row = existing.get((kind,compact(en)), (kind,ko,en,[],''))
            for text in (ko,en):
                known = self.game_exact.setdefault(compact(text),[])
                if row not in known: known.append(row)
        # Include all official equipment and runes for explicit/manual lookups;
        # don't widen the legacy unguided fuzzy header scan to hundreds of bases.
        for kind,ko,en,alt,tier,*_ in self.game.all_bases.values():
            row = existing.get((kind,compact(en)), (kind,ko,en,alt,tier))
            for text in (ko,en,*alt):
                known = self.game_exact.setdefault(compact(text),[])
                if row not in known: known.append(row)

    def find(self, text, fuzzy=False, kind=None, *, expanded=True):
        text = compact(text)
        rows = self.index.get(text, [])
        if expanded and (not rows or (kind and all(r[0]!=kind for r in rows))):
            rows = self.game_exact.get(text,rows)
        if kind and (filtered := [r for r in rows if r[0] == kind]):
            rows = filtered
        if rows:
            return rows, '높음' if len(rows)==1 else '낮음'
        if fuzzy and len(text) >= 4:
            # Compose Hangul errors as jamo, so a misread 받침 need not lose a whole syllable.
            val = unicodedata.normalize('NFD',text)
            scored = {}
            for key, rows in self.fuzzy_index.items():
                row = rows[0]
                if kind and row[0] != kind or abs(len(key)-len(text)) > max(1,len(text)//5):
                    continue
                score = max(difflib.SequenceMatcher(None,text,key).ratio(),
                            difflib.SequenceMatcher(None,val,unicodedata.normalize('NFD',key)).ratio())
                if score >= .83:
                    scored[row[:3]] = max(score,scored.get(row[:3],0))
            ranked = sorted((score, ident) for ident,score in scored.items())
            if ranked and (len(ranked)==1 or ranked[-1][0]-ranked[-2][0] >= .055):
                ident = ranked[-1][1]
                return [next(row for row in self.entries if row[:3]==ident)], '보통'
        return [], '낮음'

    def parse(self, raw, title_tones=None, *, title_limit=None):
        lines = [s.strip(' \t\"') for s in raw.splitlines() if s.strip()]
        result = Item(raw=raw)
        if not lines:
            return result
        headers = lines if title_limit is None else lines[:title_limit]
        def lookup(line, fuzzy=False, kind=None):
            for candidate in header_candidates(line):
                rows, quality = self.find(candidate,fuzzy=fuzzy,kind=kind,expanded=False)
                if rows and (kind is None or rows[0][0]==kind):
                    return rows,quality
            return [],'낮음'
        matches = [(i, lookup(line)) for i, line in enumerate(headers[:10])]
        gear_stats = bool(re.search(r'(?:양손\s*피해|한손\s*피해|내구도|홈\s*있음)',raw))
        hits = [(i, rows, quality) for i, (rows, quality) in matches if rows and not
                (rows[0][0]=='rune' and (gear_stats or i>2 or (len(compact(lines[i]))<=3 and i>0))) and not
                (i>0 and len(compact(lines[i]))<=3 and len(rows)==1 and compact(lines[i]) not in (compact(rows[0][1]),compact(rows[0][2])))]
        # Prefer full formal tooltip headers to a bare ambiguous alias or a base subtitle.
        hit = hits[0] if hits else None
        if hit and (len(hit[1])>1 or hit[1][0][0]=='base'):
            hit = next((p for p in hits if hit[0]<p[0]<=hit[0]+2 and len(p[1])==1 and p[1][0][0] in ('unique','set','runeword')),hit)
        if hit and len(hit[1])==1 and hit[1][0][0] in ('base','charm') and 0 < hit[0] <= 2:
            previous = lines[hit[0]-1]
            if re.search(r'면역[이을]?\s*파',raw) and hit[1][0][0]=='charm':
                rows, confidence = lookup(previous,True,'unique')
                if rows: hit=(hit[0]-1,rows,confidence)
            elif hit[1][0][0]=='base' and hit[0]+1<len(lines) and re.fullmatch(r"['‘’\"]?[가-힣]{4,14}['‘’\"]?",lines[hit[0]+1]):
                rows, confidence = lookup(previous,True,'runeword')
                if not rows and compact(lines[hit[0]+1])=='자아이드베르' and '순간이동' in raw and re.search(r'홈\s*있음\W*3\W*$',raw,re.M):
                    rows, _ = self.find('Enigma',kind='runeword')
                    confidence = '보통'
                if rows: hit=(hit[0]-1,rows,confidence)
            if hit[1][0][0]=='base' and hit[0]==1:
                rows, confidence = lookup(previous,True,'set')
                if rows: hit=(0,rows,confidence)
        if not hit:
            for i,line in enumerate(headers[:4]):
                rows, confidence = lookup(line, True)
                if (rows and not (gear_stats and rows[0][0]=='rune')
                        and not (i>0 and len(compact(line))<=3 and len(rows)==1 and compact(line) not in (compact(rows[0][1]),compact(rows[0][2])))
                        and any(not parse_option(candidate) for candidate in header_candidates(line))):
                    hit = (i,rows,confidence)
                    break
        # A unique item can have a tiny, faint title. Require all its distinctive
        # tooltip traits before inferring a name when the header OCR misses it.
        if (not hit or hit[1][0][0]=='base') and any(compact(line)=='스월링크리스탈' for line in lines[:3]):
            body = compact(raw)
            if re.search(r'원소술사.{0,5}레벨3',body) and '모든저항20' in body and '마법아이템발견확률50' in body:
                rows,_ = self.find('The Oculus')
                if rows: hit=(0,rows,'보통')
        game_title = self.game.title(lines,title_tones,title_limit=title_limit)
        if title_limit and not game_title and not hit and not title_body(lines[0]):
            # Base names can legitimately be missing from the small legacy CSV.
            # Only admit the exact, undecorated first title, never a fuzzy subtitle.
            for txt in header_candidates(lines[0]):
                rows, quality = self.find(txt,kind='base')
                if len(rows)==1 and rows[0][0]=='base':
                    hit = (0,rows,quality)
                    break
        if not game_title and len(lines) >= 2 and (not hit or (len(hit[1])==1 and hit[1][0][0]=='base' and hit[0]==1)):
            bcode = self.game.base_code(lines[1])
            prev = lines[0].strip()
            # Preserve a rare item's Hangul title above its base subtitle instead of discarding it as a white base.
            if (bcode and self.game.all_bases[bcode][0] == 'base'
                    and re.fullmatch(r'[가-힣\s]{3,16}', prev) and not title_body(prev)
                    and parse_option(prev) is None and not re.search(r'룬\s*$', prev)
                    and not self.find(prev, expanded=True)[0]):
                stat_lines = sum(1 for ln in lines[2:] if (po := parse_option(ln)) and option_key(po[0]) not in ('def','durability','level','sockets','qty'))
                if stat_lines >= 2:
                    game_title = (0, 'rare', prev, '', bcode, '보통')
        base_code = None
        if game_title:
            idx, kind, ko, en, base_code, result.confidence = game_title
            result.ko,result.en,result.kind=ko,en,kind
            if kind=='runeword' and idx+1<len(lines):
                base_code=self.game.base_code(lines[idx+1])
        elif hit:
            idx, rows, result.confidence = hit
            kind, ko, en, _, result.tier = rows[0]
            if len(rows)>1:
                result.ko = lines[idx] if re.search('[가-힣]',lines[idx]) else ''
                result.en = lines[idx] if not result.ko else ''
            else:
                result.ko, result.en, result.kind = ko, en, kind
        else:
            idx = next((i for i,s in enumerate(headers) if not title_body(s) and parse_option(s) is None and len(s)>1), -1 if title_limit is not None else 0)
            name = lines[idx] if idx >= 0 and not title_body(lines[idx]) else ''
            if re.search('[가-힣]', name):
                result.ko = name
                if idx<=1 and any(re.search(r'홈이\s*있는\s*아이템에\s*삽입', line) for line in lines[idx+1:idx+3]):
                    result.kind = 'jewel'
                elif charm := CHARM_SUFFIX.search(name):
                    rows,_ = lookup(charm[1],kind='charm')
                    if rows:
                        result.kind, _, result.en, _, _ = rows[0]
                        result.ko = re.sub(r'\W+$','',name)
                elif idx+1<len(lines) and compact(lines[idx+1]) in ('주얼','쥬얼','jewel'):
                    result.kind = 'jewel'
                elif title_tones and title_tones.get(name)=='yellow' and idx<=1 and idx+1<len(lines) and not parse_option(lines[idx+1]):
                    # Color is a hint, not a searchable identity: keep English blank.
                    result.kind = 'rare'
                    if any('홈이 있는 아이템에 삽입' in line for line in lines[idx+1:]) and any(
                        row and option_key(row[0])=='ed' for row in map(parse_option,lines[idx+1:])):
                        result.kind = 'jewel'
            else:
                result.en = name
            result.confidence = '낮음'
        if base_code:
            _,bko,ben,_,result.tier,*_=self.game.all_bases[base_code]
            if result.kind in NAMED|{'rare','magic'}:
                result.base=f'{bko} / {ben}'
        for i, rows, _ in hits:
            if result.base: break
            if i != idx and rows[0][0]=='base':
                _, bko, ben, _, tier = rows[0]
                result.base = f'{bko} / {ben}'
                result.tier = tier
                break
        if not result.base and result.kind in ('unique','set','runeword') and idx+1<len(lines):
            sub = lines[idx+1]
            if parse_option(sub) is None and not re.search(r'룬|Rune|고유|Unique', sub, re.I):
                result.base = sub
        result.ethereal = bool(re.search(r'\bethereal\b|에테리얼|무[형명]\s*\(\s*수리', raw, re.I))
        result.superior = bool(re.search(r'\bsuperior\b|(?:^|\n)[\W\d]*고급\W', raw, re.I))
        parsed = {i:row for i,s in enumerate(lines) if i!=idx and not (base_code and i==idx+1 and
                  self.game.base_code(s)==base_code) and (row:=parse_option(s))}
        sockets = max((int(float(row[1])) for row in parsed.values() if option_key(row[0])=='sockets'),default=0)
        identity = self.game.identity_for(result.kind,result.ko,result.en)
        if identity:
            base_code = base_code or self.game.base_code(result.base.split('/')[0].strip())
            corrected, result.option_checks = self.game.options(lines,identity,base_code,sockets)
            for i,value in corrected.items():
                if i==idx: continue
                if value is None:
                    parsed.pop(i,None)
                else:
                    key,n,unit=value
                    label=OPTIONS.get(key,(result.option_checks[key]['label'],))[0]
                    parsed[i]=[label,str(n),unit]
        for i,line in enumerate(lines):
            if i == idx:
                continue
            if row := parsed.get(i):
                result.options.append(row)
                key = option_key(row[0]); value = int(float(row[1]))
                if key=='sockets' and 0 <= value <= 6: result.sockets = value
                if key=='qty' and value > 0: result.quantity = value
                if key=='level': result.level = value
                if key=='durability': result.durability = line
        if result.confidence=='높음' and re.search(r'AII Skills|Required LeveI|Magic ltems|\d0/0\s*(?:$|\n)',raw):
            result.confidence='보통'
        if result.kind=='rune' and result.quantity is None:
            result.quantity = 1
        return result

    def parse_skin(self, raw, title_tones=None, *, title_limit=None):
        from skin_grammar import structure
        return structure(self, raw, title_tones, title_limit=title_limit)

    def terms(self, item):
        terms = {item.ko, item.en} - {''}
        for name in list(terms):
            candidates, _ = self.find(name, kind=item.kind)
            if len(candidates)==1 and candidates[0][0]==item.kind:
                _, ko,en,alias,_ = candidates[0]
                terms.update(s for s in [ko,en,*alias] if len(compact(s))>=2)
        if item.kind in ('rare', 'magic', 'jewel', 'charm', 'other') and item.base:
            base_parts = [p.strip() for p in item.base.split('/') if p.strip()]
            terms.update(base_parts)
            circlet_family = ('써클릿', '코로니트', '티아라', '다이어뎀', 'Circlet', 'Coronet', 'Tiara', 'Diadem')
            if any(compact(p) in {compact(c) for c in circlet_family} for p in base_parts):
                terms.update(circlet_family)
        return sorted(terms, key=lambda x: (-len(x), x))


def item_rolls(item):
    """Return known variable specs, or None for items outside the named template policy."""
    if item.kind not in NAMED:
        return None
    if item.roll_state:
        from variable_only import roll_specs
        return roll_specs(item)
    game = load_game()
    ident = game.identity_for(item.kind,item.ko,item.en)
    base = game.base_code(item.base.split('/')[0].strip())
    return {s.key:s for s in game.specs(ident,base,item.sockets) if not s.fixed}


def data_warnings(item):
    rows=[]
    for r in item.option_checks.values():
        status=r['status']
        if status in ('out_of_range','unreadable','ambiguous'):
            unit=r['unit']
            observed=f"{r['observed']}{unit}" if r.get('observed') is not None else '읽기 불확실'
            candidates=', '.join(f'{n}{unit}' for n in r.get('candidates',()))
            if status=='ambiguous':
                rows.append(f"{r['label']}: OCR 후보 충돌 · 수치 확인 필요")
            else:
                rows.append(f"{r['label']}: {observed} (허용 {r['min']}~{r['max']}{unit})"+
                            (f' · 후보 {candidates}' if candidates else '')+f" · 원문: {r['raw']}")
    return rows


@dataclass
class Query:
    item: Item
    sites: list = field(default_factory=lambda:list(SITES))
    side: str = 'both'
    season: str = 'all'
    mode: str = 'all'
    platform: str = 'all'
    unknown_season: bool = True
    unknown_mode: bool = True
    sort: str = 'latest'
    limit: int = 30
    dedup: bool = True
    filters: list = field(default_factory=list)
    ignore_options: bool = False
    completed: bool = False
    keyword_options: bool = True
    strict_runeword_base: bool = False
    strict_ocr_traits: bool = False

    @classmethod
    def from_dict(cls, d):
        d = dict(d)
        d['item'] = Item(**d['item'])
        return cls(**d)


@dataclass
class Listing:
    id: str
    title: str
    url: str
    site: str = 'chaoscube'
    side: str = 'unknown'
    season: str = 'unknown'
    mode: str = 'unknown'
    platform: str = 'unknown'
    price_raw: str = ''
    currency: str = 'unknown'
    price: float | None = None
    posted: str = ''
    observed: str = ''
    completed: bool = False
    names: list = field(default_factory=list)
    options: dict = field(default_factory=dict)
    kind: str = ''
    season_src: str = ''
    mode_src: str = ''
    edition: str = ''
    quantity: int | None = None
    updated: str = ''
    base: str = ''
    rarity: str = ''
    match_note: str = ''


TRAIT_LABELS = {'sockets':'홈', 'ethereal':'무형', 'superior':'고급'}


def ocr_traits(item):
    return {key: value for key,value in (('sockets',item.sockets),
            ('ethereal',int(item.ethereal)), ('superior',int(item.superior))) if value}


def match_traits(row, wanted):
    return {key: ('미표기' if key not in row.options else '일치' if row.options[key]==value else '다름')
            for key,value in wanted.items()}


def sort_rows(rows, q):
    if q.sort=='latest':
        wanted = ocr_traits(q.item) if q.item.kind in ('base','runeword') else {}
        bases = {compact(s) for s in q.item.base.split('/') if compact(s)} if q.item.kind=='runeword' else set()
        def latest(r):
            base_hit = int(bool(bases and (compact(r.base) in bases or any(x in {compact(n) for n in r.names} for x in bases))))
            states = list(match_traits(r,wanted).values()) if wanted else []
            stamp = r.updated or r.posted
            return base_hit, states.count('일치'), -states.count('다름'), bool(stamp), stamp.replace('.','-')
        rows.sort(key=latest,reverse=True)
    else:
        direction = -1 if q.sort=='high' else 1
        rows.sort(key=lambda r:(r.price is None, r.currency, direction*(r.price or 0)))


def filter_rows(rows, q, terms, *, excluded=None, base_names=()):
    results, seen = [], set()
    bases = {compact(s) for s in [*q.item.base.split('/'),*base_names] if compact(s)}
    terms = [(compact(t), normalized(t)) for t in terms]
    wanted = ocr_traits(q.item)
    def drop(stage):
        if excluded is not None: excluded[stage] += 1
    for r in rows:
        if r.completed and not q.completed or q.side != 'both' and r.side != q.side:
            drop('state_or_side'); continue
        if r.season == 'unknown' and not q.unknown_season or r.mode == 'unknown' and not q.unknown_mode:
            drop('unmarked_market'); continue
        if ((q.season != 'all' and r.season not in ('unknown',q.season)) or
            (q.mode != 'all' and r.mode not in ('unknown',q.mode)) or
            (q.platform != 'all' and r.platform != q.platform)):
            drop('market'); continue
        if q.item.kind in ('base','unique','set','runeword','rune','charm','rare','jewel','magic') and r.kind and r.kind != q.item.kind:
            drop('kind'); continue
        is_tr = r.site=='traderie'
        if is_tr and q.item.kind=='base' and r.rarity in ('magic','rare','set','unique','crafted','runeword'):
            drop('kind'); continue
        if is_tr and q.item.kind in ('rare','magic') and r.rarity and r.rarity != q.item.kind:
            drop('kind'); continue
        exact = {compact(s) for s in r.names if s}
        title = normalized(r.title)
        if not any(t in exact or (len(t) >= 2 and re.search(r'(?<!\w)'+re.escape(label)+r'(?!\w)',title)) for t,label in terms):
            drop('name'); continue
        if r.kind and q.item.kind=='runeword' and bases and q.strict_runeword_base:
            if is_tr and compact(r.base) not in bases:
                drop('runeword_base'); continue
            if not is_tr and compact(r.base) not in bases and not any(x in exact or x in compact(title) for x in bases):
                drop('runeword_base'); continue
        if r.kind and q.item.kind in ('base','runeword'):
            states = match_traits(r,wanted)
            failed = next((k for k,v in states.items() if v!='일치'),None)
            if q.strict_ocr_traits and failed:
                drop(failed); continue
            if is_tr and states:
                details = [f'{wanted[k]}홈' if k=='sockets' else TRAIT_LABELS[k] for k in states]
                r = replace(r,match_note=' · '.join(f'{label} {state}' for label,state in zip(details,states.values())))
        if not q.ignore_options and any((v := r.options.get(key)) is None or
                                        (lo is not None and v < lo) or (hi is not None and v > hi)
                                        for key,lo,hi in q.filters):
            drop('ranges'); continue
        key = (r.site,r.id)
        if q.dedup and key in seen:
            drop('duplicate'); continue
        seen.add(key)
        results.append(r)
    sort_rows(results,q)
    # Keep each requested Traderie bucket represented when a full first page
    # would otherwise crowd out buys or completed listings. Preserve sort order
    # within the selected sample and do not change the other sites' limits.
    buckets = {k:[] for k in ('sell','buy','completed')}
    for index,r in enumerate(results):
        if r.site=='traderie' and (r.completed or r.side in ('sell','buy')):
            buckets['completed' if r.completed else r.side].append(index)
    traderie_selected=set()
    for idx in range(max(map(len,buckets.values()))):
        for group in buckets.values():
            if idx < len(group) and len(traderie_selected) < q.limit:
                traderie_selected.add(group[idx])
    counts = {}
    kept = []
    for index,r in enumerate(results):
        if r.site=='traderie':
            if index in traderie_selected: kept.append(r)
            else: drop('limit')
            continue
        counts[r.site] = counts.get(r.site,0)+1
        if counts[r.site]<=q.limit: kept.append(r)
        else: drop('limit')
    return kept
