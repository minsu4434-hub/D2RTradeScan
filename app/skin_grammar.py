"""Match original tooltip text without treating a skin's added text as a roll."""
from collections import defaultdict
from dataclasses import dataclass
from functools import lru_cache
import json
from pathlib import Path
import re
import unicodedata
from game_data import token, NAMED

COLOR=re.compile(r'ÿ[cC][^\s]')
BRACKETS=re.compile(r'\([^()]*\)|\[[^\[\]]*\]|\{[^{}]*\}|<[^<>]*>')
RANGE_NOTE=re.compile(r'\d\s*%?\s*[~∼〜～]\s*[+−-]?\s*\d')
WORD=re.compile(r'[A-Za-z\d]+|[가-힣]+|[^\s\w]',re.UNICODE)
PRINTF=re.compile(r'%(\+?[di]|s|%)')
DASH=str.maketrans('−–—→〜∼～〔〕【】〈〉','----~~~[][]<>')


def norm(s):
    return unicodedata.normalize('NFKC',COLOR.sub('',s)).translate(DASH).casefold()


def lex(s):
    return re.sub(r'\s+','',norm(s))


def enclosed(s):
    return any(m.span()==(0,len(s)) for m in BRACKETS.finditer(s))


@lru_cache(maxsize=4)
def names(game):
    out=defaultdict(set)
    for kind,ko,en in game.named:
        for s in (ko,en): out[lex(s)].add(s)
    for _,ko,en,_,*tail in game.all_bases.values():
        for s in (ko,en): out[lex(s)].add(s)
    return out


@dataclass(frozen=True)
class Anchor:
    core: str
    start: int
    end: int
    text: str

    @property
    def notes(self):
        text=self.text
        return tuple(x for part in (text[:self.start],text[self.end:]) if (x:=part.strip()))


def title_anchor(line,game):
    """Exact canonical name bounded by tokens, with a unique longest span.

    Hangul and Latin runs are indivisible unless word boundaries are present;
    don't pick short dictionary words out of arbitrary prose. Arbitrary text
    outside the anchor needs a structural separator, not just whitespace.
    """
    text=norm(line).strip()
    text=re.sub(r"(?<=[가-힣a-z])['’](?=[가-힣a-z])",' ',text)
    if len(text)>160 or RANGE_NOTE.search(text) and not BRACKETS.search(text): return None
    index=names(game)
    spans=list(WORD.finditer(text)); found=[]
    if len(spans)>42: return None
    for i,m in enumerate(spans):
        if not m.group()[0].isalnum(): continue
        a=m.start()
        for end in spans[i:]:
            if not end.group()[-1].isalnum(): continue
            b=end.end(); core=index.get(lex(text[a:b]))
            if not core: continue
            left=text[:a].strip(); right=text[b:].strip()
            # Plain prose outside the span is not a label. Bracketed or
            # symbol-delimited comments and attached numeric badges are.
            def edge(s,prefix):
                if not s: return True
                near=s[-1] if prefix else s[0]
                if not near.isalnum(): return True
                return not re.search('[가-힣]',s) and any(c.isdigit() for c in s) and bool(re.fullmatch(r'[a-z\d\W]+',s))
            if not edge(left,True) or not edge(right,False): continue
            # A bracketed standalone canonical title is allowed, but a name
            # nested inside a note with other content is not.
            if any(p.start()<a and b<p.end() and (p.start()+1!=a or p.end()-1!=b)
                   for p in BRACKETS.finditer(text)): continue
            found += [Anchor(x,a,b,text) for x in sorted(core)]
    if not found: return None
    best=max(v.end-v.start for v in found)
    winners=[a for a in found if a.end-a.start==best]
    return winners[0] if len(winners)==1 else None


def magic_title_core(line, game):
    """Detect a valid magic affix + base title before title_anchor strips it to bare base."""
    text = COLOR.sub('', line).strip()
    # Strip trailing skin badges like [148e222④]④, ③, *, «...»
    text = re.sub(r'\s*[\[(][^\]()]*[\])]\s*[①②③④⑤⑥*☆◆◇]*\s*$', '', text)
    text = re.sub(r'^[\s*★☆◆◇▶▷●◀•$]+|[\s*★☆◆◇▶▷●◀•$①②③④⑤⑥]+$', '', text)
    text = re.sub(r'(?<=[가-힣])[$*•]+(?=[가-힣])', ' ', text).strip()
    key = token(text)
    if not key or not re.search('[가-힣]', text):
        return None
    for code in game.possible_magic_bases(key, allow_gear=True):
        if fixed := game.magic_title(text, code):
            return fixed
    return None


def title_core(line,game):
    a=title_anchor(line,game)
    return a.core if a else None


@dataclass(frozen=True)
class Stat:
    key: str
    label: str
    value: str
    unit: str
    simple: bool

    def option(self): return [self.label,self.value,self.unit]


# Display distinct concepts, never let substring aliases turn these into
# generic damage, defence or player resistance. Numeric roll checks stay on
# their existing table keys and use absolute magnitudes for literal minus.
SPECIAL={'ModStr5o':('target_defense','대상의 방어력'), 'ModStr4e':('damage_to_demons','악마에게 주는 피해'),
         'ModStr4f':('damage_to_undead','언데드에게 주는 피해')}


def compile_form(form):
    text=lex(form)
    parts=[]; tail=0; fields=[]
    for m in PRINTF.finditer(text):
        literal=text[tail:m.start()]
        # A colon is sometimes faint; no other label punctuation is removed.
        parts.append(re.escape(literal).replace(':',':?'))
        fmt=m[1]; tail=m.end()
        if fmt=='%': parts.append('%')
        elif fmt=='s': parts.append(r'[가-힣a-z][가-힣a-z\-]{0,35}')
        else:
            fields.append(literal.endswith('-'))
            parts.append(r'(\d{1,8})' if literal.endswith('-') or fmt in ('d','i') else r'([+-]?\d{1,8})')
    parts.append(re.escape(text[tail:]).replace(':',':?'))
    return re.compile(''.join(parts)),fields


def signature(s):
    return token(re.sub(r'%\+?[dis]|\d+','',s))


@lru_cache(maxsize=1)
def forms():
    payload=json.loads(Path(__file__).with_name('tooltip_grammar.json').read_bytes())
    from model import OPTIONS
    index=defaultdict(list); dynamic=[]
    entries=[(key,form) for key,lang in payload['templates'] for form in lang]
    # Compatibility strings already used by the app. These are entire labels,
    # never substring matches, and must have a single observed numeric field.
    for key, aliases in OPTIONS.items():
        for a in aliases:
            entries.extend(('@'+key, f) for f in (f'{a} %+d', f'{a} %+d%%',f'%+d%% {a}',f'%+d {a}'))

    entries += [('@level',f'{label}: %d') for label in ('착용 가능한 레벨','착용 가능한 레를','구 레벨','요 레벨','요구 레를','레벨')]
    entries += [('@sockets','호 이음 (%d)'),('@sockets','소켓 %d'),('@qty','수량: %d'),('@frw','달리기/걸기 속도 %+d%%'),
                ('@edef','방력 %+d%% 증가'),('@edef','방이력 %+d%% 증가'),('@def','방력: %d'),('@def','방이력: %d'),
                ('@ar','명중 %+d'),('@ar','명중를 %+d'),('@life','생명 %+d'),
                ('@dr','피해 %d%% 감소'),('@dr','받는 물리 피해 %d%% 감소'),
                ('@mf','마법 아템 발견 확률 %d%% 증가'),('@mf','마법 템 발견 확률 %d%% 증가'),
                ('@mf','마법 아이템 발견 확를 %d%% 증가'),('@mf','마법 아템 발견 확를 %d%% 증가'),
                ('@mf','마법 템 발견 확를 %d%% 증가'),('@mf','법 아이템 발견 확률 %d%% 증'),
                ('@mf','법 아이템 발견 확률 %d%% 증가'),
                ('lifedrainmindam','적중당 생명력 %d%% 홈침'),('lifedrainmindam','적중당 생명력 %d%% 흥침'),
                ('manadrainmindam','적중당 마나 %d%% 홈침'),('manadrainmindam','적중당 마나 %d%% 흥침')]
    for key, form in entries:
        if re.search(r'%(?!\+?[dis]|%)',form.replace('%%','')): continue
        p,fields=compile_form(form)
        if '%s' in form:
            if fields: dynamic.append((key,form,p,fields))
        elif signature(form): index[signature(form)].append((key,form,p,fields))
    return index, dynamic


@lru_cache(maxsize=8192)
def stat(line):
    from model import normalize_d2r_stat
    if len(line)>170 or RANGE_NOTE.search(line): return None
    text=lex(normalize_d2r_stat(line)).lstrip('·•')
    if not text: return None
    text=re.sub(r"(?<=[가-힣])['’](?=[가-힣])",'',text)
    text=re.sub(r'(?<=[가-힣])[†±*](?=\d)','+',text)
    # The printed label, not a naked number or a title badge, anchors sockets.
    if m:=re.fullmatch(r'(?:무형\(수리불가\),)?(?:홈있음|호이음|소켓|socketed):?[\[(]?([1-6])[\])]?',text):
        return Stat('sockets','소켓',m[1],'',True)
    # Existing engine confusions reinterpreted only when the entire template fits.
    text=re.sub(r'(?<=[0-9Øø])0/0(?=\D|$)','%',text).replace('ø','0') if '내구도' not in text and '수량' not in text else text
    index,dynamic=forms()
    candidates=index.get(signature(text),())
    for key,form,rx,signs in (*candidates,*dynamic):
        if not (m:=rx.fullmatch(text)): continue
        fields=list(m.groups()); unit='%' if '%%' in form else ''
        label=' '.join(PRINTF.sub('',form).strip(' :()+-/,').split())
        lab=' '.join(re.split(r'[%/]',form,maxsplit=1)[0].strip(' :()+-').split())
        if key in ('ItemStats1p','@level'): return Stat('level','요구 레벨',str(int(fields[0])),'',True)
        if key=='@frw': return Stat('frw','달리기/걷기 속도',str(int(fields[0])),'%',True)
        if key=='@edef': return Stat('edef','방어력 증가',str(int(fields[0])),'%',True)
        if key=='@def': return Stat('def','방어력',str(int(fields[0])),'',True)
        if key=='@ar': return Stat('ar','명중률',str(int(fields[0])),'',True)
        if key=='@life': return Stat('life','생명력',str(int(fields[0])),'',True)
        if key=='@dr': return Stat('dr','피해 감소',str(int(fields[0])),'%',True)
        if key=='@mf': return Stat('mf','매직 아이템 발견',str(int(fields[0])),'%',True)
        if key.startswith('WeaponAttack'): return Stat(key,form,'','',False)
        if key in ('Socketable','@sockets') or '홈있음(' in text or 'socketed(' in text:
            if not fields or int(fields[-1]) not in range(1,7): return None
            return Stat('sockets','소켓',fields[-1],'',True)
        if key in ('ItemStats1i','@qty'):
            return Stat('qty','수량',str(int(fields[0])),'',True)
        if key=='ItemStats1d': return Stat('durability','내구도','/'.join(fields),'',False)
        if len(fields)>1 and re.search(r'%[di]\s*-\s*%[di]',form):
            label=' '.join(re.sub(r'%[di]\s*-\s*%[di]','',form).strip(' :').split())
            return Stat(key,label,'–'.join(fields),unit,False)
        if key.endswith(':level'):
            tail=re.search(r'\([^()]+\)$',form)
            return Stat(key,f'{lab} {tail[0]}' if tail else label,str(int(fields[0])),unit,False)
        if key in SPECIAL or form.startswith(('적의 ','Enemy ')) and any(signs):
            search,label=SPECIAL.get(key,(key,lab)); return Stat(search,label,str(-int(fields[0]) if signs[0] else int(fields[0])),unit,False)
        if len(fields)==1:
            return Stat(key,label,str(-int(fields[0]) if signs[0] else int(fields[0])),unit,True)
        if fields or key.startswith(('ModStr','ItemExpansive')):
            return Stat(key,line.strip(),'',unit,False)
    return None


def body(line):
    """Try exact first; only peel a structurally separated edge annotation."""
    if st:=stat(line): return line,st,()
    base=COLOR.sub('',line).strip()
    if m:=re.fullmatch(r'(무기|방패|투구|방어구|weapon|shield|helm|armor)\s*:\s*(.+)',base,re.I):
        if st:=stat(m[2]): return line,st,()
    for _ in range(3):
        notes=[]
        for m in BRACKETS.finditer(base):
            a,b=m.span()
            if a==0 and b<len(base): notes.append(base[b:].strip())
            elif b==len(base) and a: notes.append(base[:a].strip())
        for cleaned in notes:
            if st:=stat(cleaned): return cleaned,st,(line,)
        # Two following annotations are also possible; never remove a middle part.
        if notes: base=max(notes,key=len)
        else: break
    return line,None,()


SAFE_LEGACY_KEYS = frozenset((
    'fcr','ias','fhr','gf','ed','str','dex','vit','energy','mana',
    '@res','cold_res','fire_res','light_res','poison_res','max_res',
    'skills','dmg','bonus_def','heal_kill','mana_kill','flat_dr','magic_damage_reduction',
))


def rectified_label(st,legacy):
    """Reuse established aliases only when the validated Stat key has identical meaning."""
    if st.simple and legacy and st.key in SAFE_LEGACY_KEYS:
        return [legacy[0],st.value,st.unit]
    return st.option()


def structure(dictionary,raw,tones=None,*,title_limit=None):
    from model import parse_option, option_key, title_body
    from ocr_rows import rune_sequence, rune_words
    game=dictionary.game; tones=tones or {}
    source=[s.strip() for s in raw.splitlines() if s.strip()]
    is_recipe=lambda s: rune_sequence(s,game) or (re.match(r"^\s*['‘’`\"]",s) and rune_words(game).get(token(s.strip("'‘’`\""))))
    staged=[]; annotations=[]; onset=False; header_count=0; title_seen=False
    for i,line in enumerate(source):
        cleaned,st,notes=body(line)
        in_head=not onset and i<10
        magic=magic_title_core(line,game) if in_head and not st and not title_seen else None
        core=magic or (title_core(line,game) if in_head and not st else None)
        if not core and in_head and not st and title_seen and header_count==1:
            # Recover a 1-2 char dropped D2R base subtitle (e.g. 메이지 플레트 -> 메이지 플레이트)
            # only when it uniquely matches a base compatible with the staged named item.
            if bcode:=game.base_code(line,fuzzy=True):
                prev_ids=game.names.get(token(staged[0][0]),())
                if any(ident[0]=='runeword' or any(v[0]==bcode for v in game.named[ident].values()) for ident in prev_ids):
                    core=game.all_bases[bcode][1]
        if core:
            if COLOR.search(line) or lex(line)!=lex(core): annotations.append(line)
            staged.append((core,None,line)); header_count+=1; title_seen=True
        elif is_recipe(line):
            staged.append((line,None,line)); onset=True
        elif st:
            staged.append((cleaned,st,line)); annotations.extend(notes); onset=True
        elif title_body(line) and not RANGE_NOTE.search(line):
            # Keep non-option D2R instructions as evidence, but not as a field.
            staged.append((line,None,line)); onset=True
        elif in_head and not title_seen and not enclosed(norm(line).strip()) and not RANGE_NOTE.search(line) and re.search('[가-힣]',line):
            stripped=re.sub(r'[\s*★☆◆◇▶▷●◀•①②③④⑤⑥]+$','',line).strip()
            if stripped and not parse_option(stripped):
                if stripped!=line: annotations.append(line)
                # Exact generated rare/magic titles are handled by the legacy game's affix grammar.
                staged.append((stripped,None,line)); header_count+=1
            else:
                annotations.append(line)
        else:
            annotations.append(line)
    display='\n'.join(s for s,_,_ in staged)
    # Keep the legacy identity logic (incl. rare/magic affixes) and independently
    # checked rolls; allow a wider subtitle scan only after removing annotations.
    mapped={s:tones.get(orig) or tones.get(s) for s,_,orig in staged if tones.get(orig) or tones.get(s)}
    result=dictionary.parse(display,mapped,title_limit=max(header_count,1) if staged else title_limit)
    if not staged or not (result.ko or result.en) and not any(st for _,st,_ in staged):
        result.raw=raw; result.annotations=annotations; return result
    identity=game.identity_for(result.kind,result.ko,result.en)
    if identity:
        requested={game.base_code(s) for s,_,_ in staged[:header_count] if s not in identity[1:] and game.base_code(s)}
        if len(requested)==1:
            code=next(iter(requested)); allowed={x[0] for x in game.named[identity].values()}
            if code in allowed or (result.kind=='runeword' and game.all_bases[code][0]=='base'):
                b=game.all_bases[code]; result.base=f'{b[1]} / {b[2]}'; result.tier=b[4]
        if result.base and (' / ' not in result.base or header_count<2): result.base=''
    result.raw=raw; result.annotations=annotations
    result.options=[]; result.sockets=0; result.quantity=1 if result.kind=='rune' else None
    result.durability=''; result.level=None
    rejected={v.get('raw') for v in result.option_checks.values() if v['status'] in ('unreadable','out_of_range','ambiguous')}
    checked={v.get('raw'):(k,v) for k,v in result.option_checks.items() if v['status'] in ('fixed','variable')}
    for line,st,orig in staged:
        if st is None or line in rejected: continue
        if st.key in ('sockets','qty'):
            if st.key=='sockets': result.sockets=int(st.value)
            else: result.quantity=int(st.value)
        elif st.key=='durability': result.durability=line
        row=rectified_label(st,parse_option(line))
        if not st.value and st.key.startswith('WeaponAttack'): continue
        if st.simple and line in checked and st.key not in ('sockets','qty'):
            _, rec=checked[line]; row[1]=str(rec['value'])
        if option_key(row[0])=='level' and row[1].lstrip('-').isdigit(): result.level=int(row[1])
        result.options.append(row)
    return result
