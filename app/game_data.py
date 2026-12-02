"""Offline OCR constraints derived from game tables, with conservative abstention."""
from collections import defaultdict
from dataclasses import dataclass
from difflib import SequenceMatcher
from functools import lru_cache
import json
from pathlib import Path
import re
import unicodedata

PATH = Path(__file__).with_name('game_dictionary.json')
NAMED = frozenset(('unique','set','runeword'))
PRINTF = re.compile(r'%(?:\+)?[di]')
COLORS = re.compile(r'ÿc.')
OVERLAY = re.compile(r'\[\s*\d{2,}[^\]]*')
DIGITS = re.compile(r'(?<!\d)[+−-]?\s*\d+(?!\d)')
PLAYER_LEVEL = re.compile(r'캐릭터\W*레벨|based on character level',re.I)
LABELS = {'bonus_def':'추가 방어력','flat_dr':'물리 피해 감소 (수치)',
          'heal_kill':'적 처치 시 생명력','mana_kill':'적 처치 시 마나'}


@lru_cache(maxsize=8192)
def token(text):
    return ''.join(c for c in unicodedata.normalize('NFKC',COLORS.sub('',text)).casefold() if c.isalnum())


@lru_cache(maxsize=16384)
def jamo(text):
    return unicodedata.normalize('NFD',text)


def closeness(a,b):
    if a==b:
        return 1.0
    if not a or not b or abs(len(a)-len(b))>max(1,len(b)//5):
        return 0.0
    j1,j2 = jamo(a),jamo(b)
    # Bound the work on noisy candidates; jamo comparison is most useful on Korean.
    return max(SequenceMatcher(None,a,b,autojunk=False).ratio(),
               SequenceMatcher(None,j1,j2,autojunk=False).ratio()) if j1!=a or j2!=b else SequenceMatcher(None,a,b,autojunk=False).ratio()


def ranked(needle, choices, threshold=.85, lead=.06):
    scores = {}
    for key, value in choices:
        if key!=needle and (key[:1]!=needle[:1] and len(key)<5):
            # Allow a one-jamo error in the first glyph, not a different initial sound.
            if not key or not needle or jamo(key[0])[:1]!=jamo(needle[0])[:1]:
                continue
        score = closeness(needle,key)
        if score>=threshold:
            scores[value]=max(scores.get(value,0),score)
    best = sorted(scores, key=scores.get, reverse=True)
    if best and (len(best)==1 or scores[best[0]]-scores[best[1]]>=lead):
        return best[0],scores[best[0]]
    return None,0.0


def header(text):
    return token(OVERLAY.split(text,1)[0].strip())


@dataclass(frozen=True)
class Spec:
    key: str
    low: int
    high: int
    ko: str
    en: str

    @property
    def unit(self):
        return '%' if '%%' in self.ko else ''

    @property
    def label(self):
        name = ' '.join(PRINTF.sub('',self.ko.replace('%%','')).strip(' :()').split())
        return LABELS.get(self.key,name)

    @property
    def fixed(self):
        return self.low==self.high


class GameData:
    def __init__(self,path=PATH):
        data = json.loads(path.read_text(encoding='utf-8'))
        if data['schema']!=1:
            raise ValueError('Unsupported game dictionary schema')
        self.layers = data['layers']
        self.bases = {layer:d['bases'] for layer,d in self.layers.items()}
        self.all_bases = self.bases['base'] | self.bases['rotw']
        self.base_index = defaultdict(set)
        self.named = defaultdict(dict)
        self.names = defaultdict(set)
        self.level_template = data['level_template']
        self.sockets_template = data['sockets_template']
        self.formats = data['formats']
        for layer, contents in self.layers.items():
            for code, (_,ko,en,alt,*_) in contents['bases'].items():
                for name in (ko,en,*alt):
                    self.base_index[token(name)].add(code)
            for kind,ko,en,alt,code,level,runes,mods,extra in contents['named']:
                identity = (kind,ko,en)
                self.named[identity][layer] = (code,level,tuple(runes),tuple(Spec(*s) for s in mods),tuple(extra))
                for name in (ko,en,*alt):
                    self.names[token(name)].add(identity)
        self.by_en = {(kind,token(en)):identity for identity in self.named for kind,ko,en in (identity,)}
        self.base_candidates = tuple((k,next(iter(v))) for k,v in self.base_index.items() if len(v)==1)

    def base_code(self,line,*,fuzzy=False):
        key = header(line)
        codes = self.base_index.get(key,())
        if len(codes)==1:
            return next(iter(codes))
        # Strip a detached skin overlay artefact, never drop arbitrary parts of the title.
        if re.match(r'^[0O]\s*[가-힣]',line) and len(key)>4:
            codes=self.base_index.get(key[1:],())
            if len(codes)==1:
                return next(iter(codes))
        if fuzzy and len(key)>=4:
            hit = ranked(key,self.base_candidates,.88,.06)[0]
            if hit:
                return hit
            # Handle 1-2 dropped '이'/'어'/'아' glyphs from D2R crosshair-ㅇ font (e.g. 메지플레트 -> 메이지플레이트)
            if re.search('[가-힣]',key) and len(key)>=5:
                jk = jamo(key)
                scored = {}
                for cand, code in self.base_candidates:
                    if len(cand) < len(key) or len(cand) - len(key) > 2 or not re.search('[가-힣]', cand):
                        continue
                    if cand[0] != key[0] and jamo(cand[0])[:1] != jk[:1]:
                        continue
                    s = SequenceMatcher(None, jk, jamo(cand), autojunk=False).ratio()
                    if s >= .84:
                        scored[code] = max(scored.get(code, 0), s)
                best = sorted(scored, key=scored.get, reverse=True)
                if best and (len(best) == 1 or scored[best[0]] - scored[best[1]] >= .06):
                    return best[0]
        return None

    @lru_cache(maxsize=640)
    def affixes(self,code,kind,role):
        table = kind+role
        eligible = set()
        for layer,d in self.layers.items():
            if code is not None and code not in d['bases']:
                continue
            types = set(d['bases'][code][5]) if code is not None else None
            for ko,en,includes,excludes in d['affixes'][table]:
                if types is None or ((not includes or types.intersection(includes)) and not types.intersection(excludes)):
                    eligible.add((ko,en))
        return tuple(sorted(eligible))

    @lru_cache(maxsize=640)
    def rare_titles(self,code):
        # Build only eligible pairs for the base seen in the subtitle (or exact titles
        # without a subtitle when the title colour supplies independent evidence).
        ko_fmt,en_fmt=self.formats['RareFormat']
        return tuple((token(name),ko) for p,p_en in self.affixes(code,'rare','prefix')
                     for s,s_en in self.affixes(code,'rare','suffix')
                     if (ko:=ko_fmt.replace('%0',p).replace('%1',s))
                     for name in (ko,en_fmt.replace('%0',p_en).replace('%1',s_en)))

    def rare_title(self,text,code,fuzzy):
        key=header(text)
        rows=self.rare_titles(code)
        exact={name for candidate,name in rows if candidate==key}
        if exact:
            return next(iter(exact)) if len(exact)==1 else None
        if not fuzzy or len(key)<4:
            return None
        # Require at least one exact suffix/prefix anchor; never fabricate two words.
        anchors = [token(ko) for ko,_ in self.affixes(code,'rare','prefix') if key.startswith(token(ko))]
        tails = [token(ko) for ko,_ in self.affixes(code,'rare','suffix') if key.endswith(token(ko))]
        allowed = ((candidate,name) for candidate,name in rows if
                   any(candidate.startswith(a) for a in anchors) or any(candidate.endswith(a) for a in tails))
        return ranked(key,allowed,.87,.05)[0]

    def magic_title(self,text,code):
        kind,ko,en,alt,*_=self.all_bases[code]
        if kind not in ('base','charm','jewel'):
            return None
        key = header(text)
        for base in sorted({token(ko), *(token(x) for x in alt if re.search('[가-힣]',x))},key=len,reverse=True):
            if not key.endswith(base) or len(key)==len(base):
                continue
            affix = key[:-len(base)]
            prefixes=self.affixes(code,'magic','prefix')
            suffixes=self.affixes(code,'magic','suffix')
            matches = set()
            p_only=self.formats['ItemNameMagicFormatPrefixOnly'][0]
            s_only=self.formats['ItemNameMagicFormatSuffixOnly'][0]
            both=self.formats['MagicFormat'][0]
            matches.update(p_only.replace('%0',p).replace('%1',ko) for p,_ in prefixes if token(p)==affix)
            matches.update(s_only.replace('%1',s).replace('%0',ko) for s,_ in suffixes if token(s)==affix)
            for s,_ in suffixes:
                if affix.startswith(a:=token(s)):
                    matches.update(both.replace('%0',p).replace('%1',ko).replace('%2',s) for p,_ in prefixes if token(p)==affix[len(a):])
            if len(matches)==1:
                return next(iter(matches))
            # One corrupted affix may be corrected only when the exact base and another
            # exact affix anchor it; a plain name and a random prefix are not sufficient.
            if not matches:
                choices=set()
                for s,_ in suffixes:
                    if affix.startswith(a:=token(s)) and len(affix[len(a):])>=2:
                        choices.update((token(s)+token(p),both.replace('%0',p).replace('%1',ko).replace('%2',s)) for p,_ in prefixes)
                for p,_ in prefixes:
                    if affix.endswith(b:=token(p)) and len(affix[:-len(b)])>=2:
                        choices.update((token(s)+token(p),both.replace('%0',p).replace('%1',ko).replace('%2',s)) for s,_ in suffixes)
                if picked:=ranked(affix,choices,.90,.075)[0]:
                    return picked
        return None

    def identity_for(self,kind,ko,en):
        if ident:=self.by_en.get((kind,token(en))):
            return ident
        pool={x for x in self.names.get(token(ko),()) if x[0]==kind}
        return next(iter(pool)) if len(pool)==1 else None

    def title(self,lines,tones,*,title_limit=None):
        """Return (line, game kind, ko, en, base code, confidence) or abstain."""
        tones=tones or {}
        for i,line in enumerate(lines[:3 if title_limit is None else min(3,title_limit)]):
            tone=tones.get(line)
            sub = self.base_code(lines[i+1]) if i+1<len(lines) else None
            key = header(line)
            if not key:
                continue
            exact = self.names.get(key,())
            if exact:
                pool = {x for x in exact if any(d[0]==sub for d in self.named[x].values())} if sub else set()
                if tone in NAMED:
                    pool = {x for x in (pool or exact) if x[0]==tone}
                if not pool and len(exact)==1 and i<=1 and tone not in ('yellow','orange','blue'):
                    pool = exact
                if len(pool)==1:
                    ident=next(iter(pool))
                    if i>0 and not sub and tone not in NAMED:
                        continue
                    return i,*ident,sub,'높음'
            if sub and tone not in ('yellow','orange','blue') and len(key)>=3:
                candidates = [(token(n),ident) for ident,layers in self.named.items() if
                              (ident[0]=='runeword' or any(row[0]==sub for row in layers.values())) for n in ident[1:]]
                if match:=ranked(key,candidates,.84,.065)[0]:
                    return i,*match,sub,'보통'
            if tone in ('set','unique') and i==0 and len(key)>=4 and not exact:
                candidates = [(token(n),ident) for ident in self.named if ident[0]==tone for n in ident[1:]]
                if match:=ranked(key,candidates,.90,.08)[0]:
                    return i,*match,sub,'보통'
            # An orange crafted title also uses a pair, but is not a rare item.
            rare_base = sub or (self.base_code('주얼') if tone=='yellow' and any('삽입' in x for x in lines[i+1:i+3]) else None)
            if rare_base and tone not in ('set','unique','runeword','blue') and (tone in ('yellow','orange') or i==0):
                if fixed:=self.rare_title(line,rare_base,True):
                    base_kind=self.all_bases[rare_base][0]
                    kind = 'jewel' if base_kind=='jewel' else 'other' if tone=='orange' else 'rare'
                    return i,kind,fixed,'',rare_base,'높음' if key==token(fixed) else '보통'
            if re.search('[가-힣]',line) and tone not in ('yellow','orange','set','unique','runeword'):
                for code in self.possible_magic_bases(key,allow_gear=tone in ('blue',None,'')):
                    if fixed:=self.magic_title(line,code):
                        b=self.all_bases[code]
                        kind=b[0] if b[0] in ('charm','jewel') else 'magic'
                        return i,kind,fixed,b[2] if kind in ('charm','jewel') else '',code,'높음' if key==token(fixed) else '보통'
        return None

    @lru_cache(maxsize=4096)
    def possible_magic_bases(self,key,allow_gear):
        found=[]
        for i in range(1,len(key)-1):
            for code in sorted(self.base_index.get(key[i:],())):
                kind=self.all_bases[code][0]
                if kind in ('charm','jewel') or (kind=='base' and allow_gear):
                    found.append(code)
        return tuple(found)

    def specs(self,identity,base='',sockets=0):
        versions=self.named.get(identity,{})
        if not versions:
            return ()
        layouts=[]
        for layer,(code,lvl,runes,mods,conditional) in versions.items():
            active=list(mods)
            if code and sockets:
                # Socketed jewels/runes can change the final display or level requirement.
                # Intrinsic rolls are then not safe to correct or export as search props.
                active=[s for s in active if s.key=='sockets']
                lvl=0
            if identity[0]=='runeword' and runes:
                lvl=max(lvl,self.bases[layer].get(base,[None]*6+[0])[-1]) if base else 0
                active.append(Spec('sockets',len(runes),len(runes),*self.sockets_template))
            if lvl:
                active.append(Spec('level',lvl,lvl,*self.level_template))
            buckets=defaultdict(list)
            for spec in active:
                if spec.key not in conditional:
                    buckets[spec.key].append(spec)
            # Duplicate stats can aggregate at render time; do not use either cell alone.
            layouts.append({v[0] for v in buckets.values() if len(v)==1})
        # Without edition metadata, only identical semantics across versions are reliable.
        return tuple(sorted(set.intersection(*layouts),key=lambda s:s.key)) if layouts else ()

    def options(self,lines,identity,base,sockets):
        rule=self.specs(identity,base,sockets)
        checked={}
        if not rule:
            return {},checked
        corrections={}
        for index,line in enumerate(lines):
            if PLAYER_LEVEL.search(line):
                continue
            match=match_stat(line,rule)
            if not match:
                continue
            spec,observed = match
            state = 'fixed' if spec.fixed else 'variable' if observed is not None and spec.low<=observed<=spec.high else 'out_of_range' if observed is not None else 'unreadable'
            candidates=[]
            if state=='out_of_range':
                candidates=nearby(observed,spec.low,spec.high)
            val=spec.low if spec.fixed else observed

            # Keep separated matches when two lines could refer to the same stat.
            if spec.key in checked:
                first=checked[spec.key].pop('_index',None)
                if first is not None:
                    corrections[first]=None
                corrections[index]=None
                checked[spec.key] = dict(status='ambiguous',label=spec.label,min=spec.low,max=spec.high,unit=spec.unit)
                continue
            checked[spec.key]=dict(status=state,label=spec.label,min=spec.low,max=spec.high,unit=spec.unit,
                                   observed=observed,value=val if state in ('fixed','variable') else None,
                                   candidates=candidates,raw=line,_index=index)
            # Canonical keys are used for application-wide options; preserve localized
            # descriptions for mods with no short UI alias via the metadata lookup.
            corrections[index]=(spec.key,val,spec.unit) if state in ('fixed','variable') else None
        for record in checked.values():
            record.pop('_index',None)
        return corrections,checked


@lru_cache(maxsize=1)
def load_game():
    return GameData()


@lru_cache(maxsize=4096)
def make_pattern(template):
    # A single printf integer, with the remaining text used as the label fingerprint.
    match=PRINTF.search(template)
    pre,post=template[:match.start()],template[match.end():]
    return token(pre),token(post.replace('%%','')),template


def match_stat(line,specs):
    text = unicodedata.normalize('NFKC',line).replace('−','-').strip()
    shape = token(re.sub(r'\d+|[Øø]','',text))
    if not shape or not re.search('[가-힣A-Za-z]',text):
        return None
    if re.search(r'^(?:shift|ctrl|alt|필요\s*(?:힘|민첩)|착용\s*가능한\s*(?:힘|민첩))',text,re.I):
        return None
    # A total tooltip defence header is not the variable +Defense roll.
    total_def = bool(re.match(r'^[\W]*방어력\s*[:.·•]?\s*\d|^defense\s*[:.·•]?\s*\d',text,re.I))
    # WinRT often reads a small percent glyph as 0/0 (and zero as Ø).
    if '내구도' not in text:
        text=re.sub(r'(?<=\d)[Øø](?=\s*0\s*/\s*0)','0',text)
        text=re.sub(r'(?<=[0-9Øø])\s*0\s*/\s*0(?=\D|$)','%',text).replace('Ø','0').replace('ø','0')
    digits=list(DIGITS.finditer(text))
    scores={}
    for spec in specs:
        if spec.key=='bonus_def' and (total_def or not re.search(r'\+\s*\d',text)):
            continue
        if spec.key in ('level','skills','class_sor') and '%' in text:
            continue
        if spec.key=='fcr' and re.search(r'확률|순간이동|레벨',text):
            continue
        forms=(spec.ko,spec.en)
        if spec.key=='fcr':
            forms+=('시킨 속도 %+d%%','시진해 속도 %+d%%')
        if spec.key.startswith('class_'):
            forms+=(re.sub(r' 기술 레벨',' 기술',spec.ko),)
        if spec.key=='sockets' and '수리 불가' in text:
            text=text.rsplit(',',1)[-1].strip()
            shape=token(re.sub(r'\d+','',text)); digits=list(DIGITS.finditer(text))
        if spec.unit=='' and '%' in text and spec.key not in ('level','@res'):
            continue
        for form in forms:
            pre,post,_=make_pattern(form)
            label=pre+post
            if label==shape:
                score=1.0
            elif re.search('[가-힣]',shape) and len(label)>=4 and (label[:2]==shape[:2] or label[-3:]==shape[-3:]):
                score=closeness(shape,label)
            else:
                continue
            if score>=.85:
                observed=None
                if len(digits)==1:
                    observed=int(re.sub(r'\s','',digits[0][0]))
                if observed is not None and ('-%' in form and observed<0):
                    # A literal minus is presentation; %+d instead represents a signed roll.
                    observed=-observed
                if not spec.fixed and spec.unit and '%' not in text and score<1:
                    continue
                if score>scores.get(spec,(0,None))[0]:
                    scores[spec]=(score,observed)
    ranked_specs=sorted(scores,key=lambda s:scores[s][0],reverse=True)
    if ranked_specs and (len(ranked_specs)==1 or scores[ranked_specs[0]][0]-scores[ranked_specs[1]][0]>=.055):
        spec=ranked_specs[0]
        return spec,scores[spec][1]
    return None


def nearby(observed,low,high):
    # Enumerate plausible one-character readings, not the nearest endpoint as a replacement.
    text=str(observed)
    probes={text[:i]+c+text[i+1:] for i in range(len(text)) for c in '-0123456789'}
    probes|={text[:i]+text[i+1:] for i in range(len(text))}
    probes|={text[:i]+c+text[i:] for i in range(len(text)+1) for c in '-0123456789'}
    values={int(p) for p in probes if re.fullmatch(r'-?\d+',p) and low<=int(p)<=high}
    return sorted(values,key=lambda v:(abs(v-observed),v))[:5]
