"""A second, color-independent title check, using observed layout not a skin name."""
from collections import defaultdict
from statistics import median
from model import compact
from game_data import NAMED
from ocr_rows import rune_sequence
from skin_grammar import title_core, body, RANGE_NOTE


def corroborate(item,d,evidence):
    if item.kind not in NAMED or not item.base or not item.ko:
        return None
    game=d.game; identity=game.identity_for(item.kind,item.ko,item.en)
    code=game.base_code(item.base.split(' / ',1)[0]); groups=evidence.get('evidence',())
    if not identity or not code or not groups: return None
    seen=[]
    for g in groups[:10]:
        reads=[(text,box,view) for text,box,view,tone in g['reads'] if view<5]
        if not reads: continue
        seen.append(reads)
    def geometry(reads):
        return tuple(median((b[i]+b[i+2])/2 for _,b,_ in reads) for i in range(2))+(median(b[3]-b[1] for _,b,_ in reads),)
    for i,reads in enumerate(seen[:5]):
        title={v for t,b,v in reads if (a:=title_core(t,game)) and compact(a)==compact(identity[1])}
        other={v for t,b,v in reads if (a:=title_core(t,game)) and compact(a)!=compact(identity[1])}
        if len(title)<3 or len(title)-len(other)<2: continue
        # Do not jump over a different independently repeated game title.
        if any(len({v for t,b,v in g if title_core(t,game)})>=3 for g in seen[:i]): continue
        x,y,h=geometry(reads)
        if h<=0: continue
        def aligned(g):
            a,b,c=geometry(g)
            return abs(a-x)<=max(10,h*1.25) and .35*h<=c<=2*h and 0<b-y<=6*h
        for j in range(i+1,min(i+6,len(seen))):
            g=seen[j]
            if any(len({v for t,b,v in k if body(t)[1]})>=3 for k in seen[i+1:j]): break
            if not aligned(g): continue
            base={v for t,b,v in g if ((core:=title_core(t,game)) and game.base_code(core)==code) or game.base_code(t,fuzzy=True)==code}
            if len(base & title)<3: continue
            proof=set()
            if item.kind=='runeword':
                for near in seen[j+1:j+3]:
                    if aligned(near): proof |= {v for t,b,v in near if rune_sequence(t,game)==identity}
            elif code in {x[0] for x in game.named[identity].values()}:
                # An observed, compatible silhouette is not enough alone;
                # require a unique dictionary name across item qualities.
                if len(game.names.get(compact(item.ko),()))==1:
                    proof={v for h2 in seen[j+1:] for t,b,v in h2 if body(t)[1]}
            if len(base & title & proof)>=3:
                return dict(reason='canonical_title_and_layout',exact_views=len(title), runner_views=len(other),joint_views=len(base & title & proof))
    return None


def structure_evidence(legacy,d,diagnostics):
    item=d.parse_skin(legacy.raw)
    # Fuzzy, generated or inferred identities retained if the final typography
    # pass did not independently find a different exact game identity.
    game=d.game
    if (legacy.kind,compact(legacy.ko))!=(item.kind,compact(item.ko)) and (legacy.ko or legacy.en):
        exact=any((a:=title_core(s,game)) and compact(a)==compact(item.ko) for s in legacy.raw.splitlines()[:8])
        if not exact or legacy.ko and compact(legacy.ko)==compact(item.ko) or legacy.kind!='other' and legacy.confidence!='낮음':
            item.ko,item.en,item.kind,item.base,item.tier=legacy.ko,legacy.en,legacy.kind,legacy.base,legacy.tier
    same=(legacy.kind,compact(legacy.ko))==(item.kind,compact(item.ko))
    if same and not item.base and ' / ' in legacy.base and game.base_code(legacy.base.split(' / ')[0]):
        item.base,item.tier=legacy.base,legacy.tier
    if same:
        # Preserve the already validated observations from the identity-specific
        # game rule (including its fixed rolls for partially read labels). Never
        # recover an arbitrary value from an unvalidated annotation.
        from model import OPTIONS, option_key
        existing={option_key(x[0]) for x in item.options}
        for key, check in legacy.option_checks.items():
            if check['status'] not in ('fixed','variable') or RANGE_NOTE.search(check.get('raw','')): continue
            label=OPTIONS.get(key,(check['label'],))[0]
            if key not in ('level','sockets') and body(check.get('raw',''))[1] is None and check['status']!='fixed': continue
            if key=='sockets' and not item.sockets and 1<=check['value']<=6:
                item.sockets=check['value']
            if key=='level' and item.level is None:
                item.level=check['value']
            if key in ('sockets','level') and option_key(label) not in existing:
                item.options.append([label,str(check['value']),check['unit']])
    item.confidence=legacy.confidence if same else '보통' if item.ko or item.en else '낮음'
    item.ethereal |= legacy.ethereal
    item.superior |= legacy.superior
    if item.confidence!='높음' and (proof:=corroborate(item,d,diagnostics)):
        item.confidence='높음'
        diagnostics['skin_confidence']=proof
    # Fusing can replace or drop the title row. Keep observed skin characters and
    # dropped top-row notes without handing any of them to listing/search logic.
    groups=diagnostics.get('evidence',())
    lines=set(item.raw.splitlines()); leading=[]
    for g in groups[:8]:
        s=g.get('selected')
        if not s:
            buckets=defaultdict(set)
            for text,box,view,tone in g['reads']:
                if view<5: buckets[text].add(view)
            s=max(buckets,key=lambda x:len(buckets[x]),default=None)
            if not s or len(buckets[s])<2: continue
        if body(s)[1]: break
        if s not in lines and s not in item.annotations and not title_core(s,game) and not rune_sequence(s,game):
            leading.append(s); item.annotations.append(s)
    if leading: item.raw='\n'.join([*leading,item.raw])
    return item
