"""Identity-gated D2R tooltip projection; no network or fixed-value OCR dependency."""
from collections import defaultdict
from functools import lru_cache

from pathlib import Path
import json
import re
from game_data import NAMED, Spec, nearby, token
from skin_grammar import BRACKETS, RANGE_NOTE, body, compile_form, lex, title_core

FMT = re.compile(r'%\+?[di]')
STRUCTURAL = {'sockets','level','qty','durability'}
RES = {'cold_res','fire_res','light_res','poison_res'}


@lru_cache(maxsize=1)
def data():
    payload=json.loads(Path(__file__).with_name('roll_templates.json').read_bytes())
    if payload['schema']!=1: raise ValueError('unsupported template schema')
    return payload['layers']


def base_code(game, item):
    return game.base_code(item.base.split(' / ')[0].strip())


def identity_proof(item,game,diagnostics):
    """Use independent, aligned whole-image title/base reads, never a generated title."""
    from ocr_rows import rune_sequence
    ident=game.identity_for(item.kind,item.ko,item.en)
    if not ident: return None
    rows=diagnostics.get('evidence',())[:7]
    code=base_code(game,item)
    for i,g in enumerate(rows[:4]):
        reads=[(t,v,tone) for t,_,v,tone in g['reads'] if v<5]
        canonical={v for t,v,_ in reads if (n:=title_core(t,game)) and ident in game.names.get(token(n),())}
        competing={v for t,v,_ in reads if (n:=title_core(t,game)) and ident not in game.names.get(token(n),())}
        if len(canonical)<2 or len(canonical)-len(competing)<2: continue
        if any(len({v for t,_,v,_ in earlier['reads'] if v<5 and (n:=title_core(t,game)) and game.names.get(token(n))})>=2 for earlier in rows[:i]): continue
        allowed={x[0] for x in game.named[ident].values() if x[0]}
        observed=defaultdict(set)
        for grp in rows[i+1:i+4]:
            for t,_,v,_ in grp['reads']:
                if v in canonical:
                    b=(game.base_code(core) if (core:=title_core(t,game)) else None) or game.base_code(t,fuzzy=True)
                    if b:
                        observed[b].add(v)
        if code and any(k!=code and len(v)>=2 for k,v in observed.items()): continue
        if not code and len(allowed)==1 and not (observed.keys()-allowed): code=next(iter(allowed))
        if not code: continue
        version_rows=records(ident)
        if item.kind=='runeword':
            if not any(code in r['allowed'] for r in version_rows) or len(observed.get(code,()))<2: continue
            recipe={v for grp in rows[i+1:i+5] for t,_,v,_ in grp['reads'] if v in canonical and rune_sequence(t,game)==ident}
            tone={v for t,v,q in reads if v in canonical and q=='unique'}
            if len(recipe)<2 and len(tone)<2: continue
        elif code not in allowed or len(observed.get(code,()))<2:
            # Compact jewelry tooltips sometimes omit the base subtitle.
            tone={v for t,v,q in reads if v in canonical and q==item.kind}
            if code not in allowed or len(allowed)!=1 or len(tone)<2: continue
        if item.confidence!='높음': continue
        return ident,code
    return None


def records(identity, profile='auto'):
    kind,_,en=identity
    return [r for layer,index in data().items() if profile in ('auto',layer) and (r:=index.get(en,{}).get(kind))]


@lru_cache(maxsize=4096)
def projection(identity,code,sockets,superior,profile='auto'):
    """Intersection only, not edition guesses; retain separate conditional keys."""
    kind=identity[0]; scenarios=[]; potential=set(); base_dependent=set()
    for r in records(identity,profile):
        mods=[tuple(s) for s in r['mods']]; conditional=set(r['conditional'])
        if kind=='runeword':
            if code not in r['allowed']: continue
            mods.extend(tuple(s) for s in r['rune_mods'].get(r['allowed'][code],()))
            if superior: conditional.update(('ed','edef','ar'))
        elif sockets:
            # Any socketed material may alter tooltip stats. Don't treat aggregate numbers as rolls.
            conditional.update(s[0] for s in mods if s[0]!='sockets')
        buckets=defaultdict(list)
        for s in mods: buckets[s[0]].append(s)
        if '@res' in buckets: conditional.update(k for k in RES if k in buckets)
        valid={}
        for key,ss in buckets.items():
            potential.update(ss)
            if key in conditional:
                base_dependent.add(key); continue
            if len(ss)==1: valid[key]=ss[0]
            elif kind=='runeword' and all(s[1]=='scalar' and s[4:]==ss[0][4:] for s in ss):
                # Rune bonuses and a single intrinsic roll stack on the selected base.
                if sum(s[2]!=s[3] for s in ss)<=1:
                    valid[key]=(key,'scalar',sum(s[2] for s in ss),sum(s[3] for s in ss),*ss[0][4:])
                    potential.add(valid[key])
        scenarios.append(set(valid.values()))
    common=set.intersection(*scenarios) if scenarios else set()
    return tuple(sorted(common)),tuple(sorted(potential-common)),frozenset(base_dependent)


@lru_cache(maxsize=8192)
def description(spec):
    key,typ,a,b,ko,en=spec
    from model import OPTIONS
    f=ko
    label=' '.join(FMT.sub('', f.replace('%%','')).strip(' :()/%+-').split())
    if typ=='pair': label=' '.join(re.sub(r'%d\s*-\s*%d','',f).split())
    if typ=='literal': label=render(f,a,b); return label,'',''
    if typ=='flag': return ko,'',''
    if typ=='level':
        label=' '.join(FMT.sub('',f.replace('%%','')).split())
    signed=-1 if '-%' in f else 1
    unit='%' if '%%' in f else ''
    return (OPTIONS[key][0] if key in OPTIONS and typ=='scalar' else label,
            f'{a}–{b}' if typ=='pair' else str(a*signed),unit)


def render(s,*numbers):
    it=iter(numbers)
    return re.sub(r'%%|%\+?[di]',lambda m:'%' if m[0]=='%%' else format(next(it),'+d' if '+' in m[0] else 'd'),s)


@lru_cache(maxsize=8192)
def patterns(s):
    forms=list(s[4:]); key=s[0]
    if key=='frw': forms.append('달리기/걸기 속도 %+d%%')
    if key=='level': forms.extend(f'{x}: %d' for x in ('요구 레벨','착용 가능한 레벨','필요 레벨','구 레벨','레벨'))
    if key=='dr': forms.append('피해 %d%% 감소')
    if key=='edef': forms.extend(('방력 %+d%% 증가','방이력 %+d%% 증가'))
    if key=='ar': forms.extend(('명중 %+d','명중를 %+d'))
    if key=='mf': forms.extend(('마법 아템 발견 확률 %d%% 증가','마법 템 발견 확률 %d%% 증가',
                                '마법 아이템 발견 확를 %d%% 증가','마법 아템 발견 확를 %d%% 증가',
                                '마법 템 발견 확를 %d%% 증가','법 아이템 발견 확률 %d%% 증가',
                                '법 아이템 발견 확률 %d%% 증'))
    if key=='lifedrainmindam': forms.extend(('적중당 생명력 %d%% 홈침','적중당 생명력 %d%% 흥침'))
    if key=='manadrainmindam': forms.extend(('적중당 마나 %d%% 홈침','적중당 마나 %d%% 흥침'))
    return [compile_form(f) for f in forms]


def cleaned(line):
    from model import normalize_d2r_stat
    return re.sub(r'(?<=\d)0/0(?=\D|$)','%',lex(normalize_d2r_stat(line))).replace('ø','0')


def values(s,text):
    if RANGE_NOTE.search(text): return None
    if s[0]=='sockets':
        if (st:=body(text)[1]) and st.key=='sockets': return (int(st.value),)
    x=cleaned(text)
    for rx,signs in patterns(s):
        if m:=rx.fullmatch(x):
            nums=tuple(map(int,m.groups()))
            # Literal minus is encoded in the label: bounds are magnitudes in that case.
            if s[1]=='literal' and nums!=s[2:4]: continue
            return nums
    return None


@lru_cache(maxsize=8192)
def shapes(s):
    return frozenset(token(FMT.sub('',f.replace('%%',''))) for f in s[4:])


def identifies(s,line):
    if values(s,line) is not None: return True
    if RANGE_NOTE.search(line): return False
    # A heading like 힘: 118 or mana: 530 is a requirement / total,
    # not a damaged reading of the signed intrinsic bonus below it.
    if s[0] in ('str','dex','mana','life','energy','vit','bonus_def') and re.search(r'[:：]\s*\d',line): return False
    if BRACKETS.search(line):
        # Edge notes can be separated by the skin grammar, not by stripping
        # arbitrary text in the middle of an option label.
        core=body(line)[0]
        return core!=line and values(s,core) is not None
    if s[1]!='scalar': return False
    return token(re.sub(r'[0-9|Øø]+','',line)) in shapes(s)


def state_for(s, status, observation=None, text='', candidates=()):
    key,typ,a,b,ko,en=s; label,_,unit=description(s)
    return dict(status=status,label=label,min=a,max=b,ko=ko,en=en,unit=unit,observed=observation,
                value=observation if status=='variable' else None,raw=text,candidates=list(candidates))


def rollback_fixed(item):
    """Never display a legacy imputation as an observation when identity is uncertain."""
    from model import option_key, parse_option
    fixed={option_key(k):(k,v) for k,v in item.option_checks.items() if v['status']=='fixed'}
    revised=[]
    for row in item.options:
        if (entry:=fixed.get(option_key(row[0]))) and entry[0] not in STRUCTURAL:
            if st:=body(entry[1].get('raw',''))[1]:
                revised.append([row[0],st.value,st.unit])
        else: revised.append(row)
    item.options=revised
    item.option_checks={k:v for k,v in item.option_checks.items() if v['status']!='fixed'}


def structure(item, dictionary, diagnostics):
    if item.kind not in NAMED: return item
    from model import option_key, parse_option
    game=dictionary.game
    profile=diagnostics.get('roll_profile','auto')
    proof=identity_proof(item,game,diagnostics)
    if proof is None or not any(r['base']==proof[1] if item.kind!='runeword' else proof[1] in r['allowed']
                                for r in records(proof[0],profile)):
        rollback_fixed(item)
        item.roll_state={'mode':'review','candidates':candidate_names(item,dictionary)}
        return item
    identity,code=proof
    if not item.base:
        base=game.all_bases[code]; item.base=f'{base[1]} / {base[2]}'; item.tier=base[4]
    common,alternative,conditional=projection(identity,code,item.sockets,item.superior,profile)
    versions=records(identity,profile)
    if item.kind=='runeword':
        counts={r['runes'] for r in versions if code in r['allowed']}
        if len(counts)==1:
            n=next(iter(counts))
            if not item.sockets or item.sockets==n: item.sockets=n
    else: counts=set()
    # Only use labels from the fused OCR or that same aligned row. Don't accept
    # secondary-only text detached from the selected tooltip (e.g. a skin footer).
    groups=defaultdict(list)
    for g in diagnostics.get('evidence',()):
        sel=g.get('selected')
        if sel: groups[sel].extend((t,v) for t,_,v,_ in g['reads'])
    lines=list(dict.fromkeys(item.raw.splitlines()))
    filtered=[]; tag={}; checks={}; possible={}; used=set()
    for s in common:
        key,typ,a,b,ko,en=s; label,value,unit=description(s)
        if typ=='scalar' and a!=b:
            possible[key]=state_for(s,'expected')
            found=[]
            for line in lines:
                if not identifies(s,line): continue
                used.add(line); votes=defaultdict(set)
                for text,v in groups.get(line,()):
                    if (val:=values(s,text)) is not None: votes[val[0]].add(v)
                direct=values(s,line)
                if direct is None and (bits:=body(line))[0]!=line and not RANGE_NOTE.search(line): direct=values(s,bits[0])
                found.append((line,direct[0] if direct else None,votes))
            if len(found)>1:
                checks[key]=state_for(s,'ambiguous',text=' / '.join(x[0] for x in found)); continue
            if not found:
                checks[key]=state_for(s,'unreadable'); continue
            text,observation,votes=found[0]
            valid={k:len(v) for k,v in votes.items() if a<=k<=b}
            if valid:
                top=max(valid.values()); winners=[k for k,v in valid.items() if v==top]
                if len(winners)==1 and top>=2 and (observation is None or observation not in valid or top>=len(votes.get(observation,()))+2): observation=winners[0]
                elif len(winners)>1 and top>=2 and observation in winners:
                    checks[key]=state_for(s,'ambiguous',text=text,candidates=sorted(winners)); continue
            if observation is None:
                checks[key]=state_for(s,'unreadable',text=text); continue
            if not a<=observation<=b:
                checks[key]=state_for(s,'out_of_range',observation,text,nearby(observation,a,b)); continue
            checks[key]=state_for(s,'variable',observation,text)
            value=str(-observation if '-%' in ko else observation)
            tag[label]='변동 · OCR'; filtered.append([label,value,unit])
        elif typ=='level':
            reads={v[0] for line in lines if (v:=values(s,line))}; used.update(l for l in lines if values(s,l))
            value=str(next(iter(reads))) if len(reads)==1 else ''
            tag[label]='캐릭터 레벨 연동'; filtered.append([label,value,unit])
        else:
            used.update(l for l in lines if identifies(s,l))
            tag[label]='고정 · DB'; filtered.append([label,value,unit])
            if key=='sockets' and not item.sockets and typ=='scalar' and 1<=a<=6: item.sockets=a
    if len(counts)==1 and item.sockets==next(iter(counts)):
        label='소켓'; tag[label]='고정 · 룬 조합'; filtered.append([label,str(item.sockets),''])
    # Keep display-only readouts (base defence/damage, set bonuses, unsupported
    # formats, and patch variants). Never export them as named-item filters.
    alt_labels={description(s)[0] for s in alternative}
    claimed={token(re.sub(r'\d+','',description(s)[0])) for s in common}
    claimed_rows={tuple(row) for line in used if (row:=parse_option(line))}
    claimed.update(token(re.sub(r'\d+','',r[0])) for line in used if (r:=parse_option(line))
                   and any(identifies(s,line) and option_key(r[0])==option_key(description(s)[0]) for s in common))
    for row in item.options:
        label,value,unit=row; key=option_key(label)
        if label in tag or tuple(row) in claimed_rows or token(re.sub(r'\d+','',label)) in claimed: continue
        if key in ('sockets',) and len(counts)==1 and '소켓' in tag: continue
        tag[label]='베이스·세트·소켓 영향' if key in conditional or key in ('def','durability','level') else ('판본 확인' if label in alt_labels else '관측 · 검색 제외')
        filtered.append(row)
    item.option_checks=checks
    item.options=filtered
    item.roll_state=dict(mode='template',profile=profile,tags=tag,specs=possible,identity=[item.kind,item.ko,item.en,item.base,item.sockets,item.superior],
                         differing_specs=len(alternative))
    return item


def candidate_names(item,dictionary):
    names=[]
    if item.ko or item.en:
        names.append(f'{item.ko} / {item.en}'.strip(' /'))
    for line in item.raw.splitlines()[:3]:
        for _,ko,en,_,_ in dictionary.find(line)[0][:4]:
            candidate=f'{ko} / {en}'
            if candidate not in names and len(names)<4: names.append(candidate)
    return names


def traits(item):
    return [item.kind,item.ko,item.en,item.base,item.sockets,item.superior]


def roll_specs(item):
    state=item.roll_state
    if state.get('mode')!='template' or state.get('identity')!=traits(item): return {}
    return {k:Spec(k,r['min'],r['max'],r['ko'],r['en']) for k,r in state['specs'].items()}


def reconcile(original,edited):
    if not original.roll_state or traits(original)==traits(edited): return edited
    # Changing identity/base invalidates DB-filled rows, range checks and auto filters.
    tags=original.roll_state.get('tags',{})
    edited.options=[r for r in edited.options if not tags.get(r[0],'').startswith('고정')]
    edited.option_checks={}; edited.roll_state={'mode':'review','candidates':[]}
    return edited


def filter_value(item,key):
    s=item.roll_state.get('specs',{}).get(key)
    if not s or key not in roll_specs(item): return None
    label=s['label']; found={r[1] for r in item.options if r[0]==label}
    if len(found)!=1: return None
    try: n=int(next(iter(found)))
    except ValueError: return None
    if '-%' in s['ko'] and n<0: n=-n
    return n if s['min']<=n<=s['max'] else None
