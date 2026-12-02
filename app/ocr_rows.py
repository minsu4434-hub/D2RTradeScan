"""Spatial evidence for Korean HD tooltips; no additional OCR dependencies."""
from collections import Counter
from dataclasses import dataclass
from functools import lru_cache
from statistics import median
import re
import unicodedata

from PIL import Image, ImageChops, ImageFilter, ImageOps
from model import OPTIONS, compact, header_candidates, normalize_d2r_stat, option_key, parse_option, title_body


@dataclass(frozen=True)
class Reading:
    text: str
    box: tuple
    variant: int
    tone: str = ''

    @property
    def center(self):
        return (self.box[1]+self.box[3])/2


def group_rows(readings):
    groups = []
    for r in sorted(readings, key=lambda r:r.center):
        if not r.text.strip():
            continue
        y0,y1 = r.box[1::2]
        nearby=[]
        for g in groups:
            a,b = median(x.box[1] for x in g),median(x.box[3] for x in g)
            if abs(r.center-(a+b)/2) <= .55*max(1,min(y1-y0,b-a)):
                nearby.append((abs(r.center-(a+b)/2),g))
        if nearby:
            min(nearby,key=lambda p:p[0])[1].append(r)
        else:
            groups.append([r])
    return groups


def bands(image, height):
    """Estimate intact text rows from a bright max-channel image, before any line retry."""
    w,h=image.size
    bright=ImageChops.lighter(image.getchannel('R'),ImageChops.lighter(image.getchannel('G'),image.getchannel('B')))
    bright=bright.crop((round(w*.06),0,round(w*.94),h))
    # Background subtraction suppresses inventory cells and broad UI highlights.
    contrast=ImageChops.subtract(bright,bright.filter(ImageFilter.BoxBlur(max(2,round(height*.62)))))
    width=bright.width
    foreground=ImageChops.multiply(bright.point(lambda p:255 if p>=103 else 0),contrast.point(lambda p:255 if p>=30 else 0))
    px=foreground.tobytes()
    active=[y for y in range(h) if px[y*width:(y+1)*width].count(255)>=max(3,width//100)]
    runs=[]
    for y in active:
        if runs and y-runs[-1][1]<=max(2,round(height*.28)):
            runs[-1][1]=y
        else:
            runs.append([y,y])
    return [(a,b+1) for a,b in runs if max(3,.38*height)<=b-a+1<=1.7*height]


def line_views(image, y0, y1, limit, *, header, x_span=None):
    x0,x1 = x_span if x_span is not None else (0, image.width)
    crop=image.crop((x0,y0,x1,y1)); w,h=crop.size
    scale=min(4,limit/max(w+12,h+12),max(1,47/max(1,h-5)))
    size=(max(1,round(w*scale)),max(1,round(h*scale)))
    bright=ImageChops.lighter(crop.getchannel('R'),ImageChops.lighter(crop.getchannel('G'),crop.getchannel('B')))
    gray=ImageOps.autocontrast(bright,cutoff=.4)
    imgs=[ImageOps.invert(gray),ImageOps.invert(gray.point(lambda p:255 if p>=110 else 0))] if header else [ImageOps.invert(gray)]
    for img in imgs:
        yield ImageOps.expand(img.resize(size,Image.Resampling.LANCZOS), max(3,round(4*scale)),255).convert('RGB')


def clean_header(line):
    line=unicodedata.normalize('NFKC',line)
    line=re.sub(r'ÿc.|^[\s*★☆◆◇▶▷●◀•]+|[\s*★☆◆◇▶▷●◀•]+$','',line)
    line=next(header_candidates(line)).strip(' *-•|"')
    # Known presentation ornaments, not arbitrary letters or embedded numbers.
    line=re.split(r'\s*\[\s*\d{2,}(?:\b|\D)|\s+\[(?:tc|qlvl|ilvl)\b',line,maxsplit=1,flags=re.I)[0].strip(' *-•|"')
    return line


def is_boundary(text):
    row=parse_option(text)
    return title_body(text) or bool(row and option_key(row[0]) in OPTIONS and not re.search(r'\b룬\b',text))


PERCENT=frozenset(('ed','edef','ias','fcr','mf','gf','fhr','frw','cold_res','fire_res','light_res','poison_res'))
FLAT=frozenset(('def','level','durability','sockets','life','mana','dex','str','vit','energy','skills','@res','ar'))


def stat_reading(text):
    text=unicodedata.normalize('NFKC',normalize_d2r_stat(text)).strip(' •|')
    if re.search(r'클릭|삽입 가능|비교|판매 가격|캐릭터.{0,4}레벨|전용\W*$',text):
        return None
    row=parse_option(text)
    if not row:
        return None
    key,val,unit=option_key(row[0]),row[1],row[2]
    if key not in PERCENT|FLAT or (unit!='%' if key in PERCENT else unit!=''):
        return None
    # The same words can be embedded in a different game's stat (enemy resistance,
    # per-hit effects, healing, etc.). Only fuse straight, one-number labels.
    if key=='durability':
        return None
    clean=re.sub(r'(?<=\d)\s*0\s*/\s*0(?=\s*(?:$|증가|감소))','%',text)
    if not re.fullmatch(r'[^\d+/:%-]*?[:.·]?\s*[+−-]?\s*\d+(?:[.,]\d+)?\s*%?\s*(?:증가|감소)?[\s.]*',clean):
        if key!='sockets' or not re.fullmatch(r'\s*(?:홈\s*(?:있음)?|소켓)\s*[:\[(]?\s*[1-6]\s*[\])]?',clean):
            return None
    label=compact(re.sub(r'[\d,.:%+−-]+','',clean))
    labels={compact(x) for x in OPTIONS[key]}
    labels.update({
        'level':{'착용가능한레벨','구레벨','요구레를','레벨'},
        'mf':{'마법아이템발견확률증가','매직아이템발견확률증가','마법아템발견확률증가','마법템발견확률증가','마법아이템발견확를증가','마법아템발견확를증가','마법템발견확를증가'},
        'gf':{'괴물에게서얻는금화증가'},
        'edef':{'방어력증가','방력증가','방이력증가'},
        'ed':{'피해증가'},
        'frw':{'달리기걸기속도'},
        'ar':{'명중','명중를'},
        'sockets':{'홈있음','호이음'},
    }.get(key,()))
    if label not in labels:
        return None
    if key=='level' and not 1<=float(val)<=99 or key=='sockets' and not 1<=float(val)<=6:
        return None
    return key,val,unit


def row_body(group, preferred):
    """Only upgrade a baseline stat with aligned evidence; disagreements abstain."""
    ordered=sorted(group,key=lambda r:(r.variant!=preferred, r.variant>=5, r.variant))
    old=next((r for r in ordered if r.variant==preferred),None)
    choices={}
    for r in ordered:
        if sig:=stat_reading(r.text):
            choices.setdefault(sig,[]).append(r)
    if not choices:
        return old
    ranking=sorted(choices,key=lambda k:len({r.variant for r in choices[k]}),reverse=True)
    best=ranking[0]
    votes=len({r.variant for r in choices[best]})
    if len(ranking)>1 and votes==len({r.variant for r in choices[ranking[1]]}):
        return old
    current=stat_reading(old.text) if old else None
    if current==best:
        return old
    if current and (current[0]!=best[0] or votes<3 or current[1].startswith('-')!=best[1].startswith('-')):
        return old
    if not old and votes<2 and all(r.variant<5 for r in choices[best]):
        return None
    if old:
        old_opt=parse_option(old.text)
        if old_opt and option_key(old_opt[0]) in OPTIONS and option_key(old_opt[0])!=best[0]:
            # Partial substring matches can make a broken label look valid, but never
            # replace another independently well-formed stat on that basis.
            if current or old_opt[1:]!=list(best[1:]):
                return old
    return choices[best][0]


@lru_cache(maxsize=2)
def rune_words(game):
    result={}
    for identity, versions in game.named.items():
        if identity[0]!='runeword':
            continue
        for _,_,runes,*_ in versions.values():
            if len(runes)>=2:
                seq=''.join(compact(game.all_bases[code][1]).removesuffix('룬') for code in runes)
                result.setdefault(seq,set()).add(identity)
    return result


def rune_sequence(text,game):
    if not re.match(r"^\s*['‘’`\"]",text) or not re.search('[가-힣]',text):
        return None
    key = compact(text)
    rw = rune_words(game)
    pool = rw.get(key, ())
    if len(pool) == 1:
        return next(iter(pool))
    # Tolerate 1-2 dropped glyphs from D2R crosshair-ㅇ inside quoted rune recipes (e.g. '자아드베르' -> '자아이드베르').
    if len(key) >= 4:
        from difflib import SequenceMatcher
        jk = unicodedata.normalize('NFD', key)
        scored = {}
        for seq, ids in rw.items():
            if len(ids) != 1 or abs(len(seq) - len(key)) > 2:
                continue
            s = SequenceMatcher(None, jk, unicodedata.normalize('NFD', seq), autojunk=False).ratio()
            if s >= 0.86:
                ident = next(iter(ids))
                scored[ident] = max(scored.get(ident, 0), s)
        ranked_rw = sorted(scored, key=scored.get, reverse=True)
        if ranked_rw and (len(ranked_rw) == 1 or scored[ranked_rw[0]] - scored[ranked_rw[1]] >= 0.08):
            return ranked_rw[0]
    return None


_RUNE_ORDER = (
    '엘','엘드','티르','네프','에드','아이드','탈','랄','오르트','주울','앰',
    '솔','샤엘','돌','헬','이오','룸','코','팔','렘','풀','우움',
    '말','이스트','굴','벡스','오움','로','수르','베르','자','참','조드',
)


def filter_rune(text, dictionary):
    # A filter may print the index and cube recipe next to the short rune title.
    m=re.fullmatch(r'\W*(?:(\d{1,2})[)\].\s]+)?\s*([가-힣]{1,3})\s*[룬른]\s*(?:\W*(\d{1,2})\W*|\[.*\]|\W*)',text)
    if not m:
        return None
    rows,_=dictionary.find(m[2]+' 룬',kind='rune')
    if len(rows)==1 and rows[0][0]=='rune':
        return rows[0]
    # Recover a dropped leading vowel from D2R crosshair-ㅇ (e.g. 움룬[27] -> 오움 룬)
    # only when an explicit 1-33 rune index confirms the exact suffix match.
    idx_s = m[1] or m[3]
    if idx_s and 1 <= int(idx_s) <= len(_RUNE_ORDER):
        expected = _RUNE_ORDER[int(idx_s) - 1]
        if expected.endswith(m[2]) and len(expected) - len(m[2]) == 1:
            rows, _ = dictionary.find(expected + ' 룬', kind='rune')
            if len(rows) == 1 and rows[0][0] == 'rune':
                return rows[0]
    return None


PALETTE = {'blue':{'magic','charm','jewel'},'yellow':{'rare','jewel'},'set':{'set'},'unique':{'unique','runeword'},'orange':{'rune'}}


def header_result(variants, dictionary):
    """Rank title/quality independently of the amount of body text detected."""
    candidates=[]
    game=dictionary.game
    identities=Counter()
    for lines in variants:
        if not lines:
            continue
        title_n=next((i for i,r in enumerate(lines[:4]) if is_boundary(r.text)), min(4,len(lines)))
        headers=lines[:title_n]
        if not headers:
            continue
        texts=[clean_header(x.text) if i<title_n else x.text.strip() for i,x in enumerate(lines)]
        tones={texts[i]:r.tone for i,r in enumerate(lines[:title_n]) if r.tone}
        base_codes={i:game.base_code(texts[i]) for i in range(title_n)}
        rune_context=any(re.search(r'삽입\s*가능|아이템에\s*삽입',r.text) for r in lines[1:5])
        for i,r in enumerate(headers):
            text=texts[i]
            key=compact(text)
            if not key or not re.search('[가-힣]',text):
                continue
            sub=base_codes.get(i+1)
            follow=texts[i:]; rank=0
            if (rune:=filter_rune(text,dictionary)) and (r.tone=='orange' or rune_context):
                follow=[rune[1],*texts[i+1:]]; rank=32
            elif r.tone=='orange' and not rune_context:
                continue
            seq=rune_sequence(r.text,game)
            recipe_base=''
            if not (seq and i in (1,2,3) and (any(base_codes.get(j) for j in range(i)) or any(x.tone=='unique' for x in headers[:i]))):
                seq=None
            if seq:
                name=seq[1]
                base_i=next((j for j in range(i-1,-1,-1) if base_codes.get(j)),None)
                recipe_base=texts[base_i] if base_i is not None else ''
                follow=[name,*([recipe_base] if recipe_base else []),*texts[i:]]
                rank=36
            # Pass enough body lines so color-independent rare detection sees stat lines below requirements.
            test=dictionary.parse('\n'.join(follow[:max(8,title_n-i+6)]),tones,title_limit=min(2,title_n-i))
            if not test.ko or title_body(test.ko):
                continue
            if not rank and test.kind not in ('base','other','rune') and test.confidence in ('높음','보통'):
                rank=26 if test.confidence=='높음' else 20
                if compact(test.ko)==key:
                    rank+=4
                if sub:
                    rank+=2
            if not rank and base_codes.get(i) and game.all_bases[base_codes[i]][0]=='base' and (i==0 or r.tone not in PALETTE):
                x=game.all_bases[base_codes[i]]
                follow=[x[1],*texts[i+1:]]
                test=dictionary.parse('\n'.join(follow[:4]),tones,title_limit=1)
                rank=18 if test.kind=='base' else 0
            if not rank and test.kind=='rune' and (rune_context or r.tone=='orange') and (rune or key.endswith('룬')):
                rank=25
            if not rank and test.kind in ('rare','jewel','charm','magic'):
                rank=22 if test.kind=='magic' and test.confidence in ('높음','보통') else (20 if test.kind=='rare' else 13)
            if not rank:
                continue
            # A conflicting tone is a penalty, never an absolute label.
            valid=PALETTE.get(r.tone)
            rank+= (3 if test.kind in valid else -7) if valid else 0
            if test.kind=='base' and i and any(x.tone in PALETTE for x in headers[:i]):
                rank-=8
            rank-=i*2
            ident=(test.kind, compact(test.ko))
            identities[ident]+=1
            # Prefer original observed title if it already parses to the chosen identity.
            # Render the canonical title for independently proven rune or recipe paths.
            chosen=follow[0]
            if seq:
                chosen=seq[1]
            subtitle=recipe_base if seq else follow[1] if len(follow)>1 and not is_boundary(follow[1]) and (sub or test.base) else ''
            anchor=lines[i]
            if seq:
                anchor=lines[0]
            candidates.append((rank,ident,test,chosen,subtitle,anchor,bool(seq),tones))
    if not candidates:
        return None
    return max(candidates,key=lambda p:p[0]+min(4,identities[p[1]]-1)*1.8)


def fuse(original, passes, baseline, preferred, dictionary, scan, limit, diagnostics, *, retry=True):
    groups=group_rows(r for ls in passes for r in ls)
    if not groups or original.height>2400 or original.width>2400:
        return baseline
    fh=median(min(35,max(4,r.box[3]-r.box[1])) for g in groups for r in g)
    # Estimate tooltip horizontal bounds from detected text so retries avoid side UI clutter.
    all_x0=[r.box[0] for g in groups for r in g]
    all_x1=[r.box[2] for g in groups for r in g]
    tx0=max(0, round(min(all_x0)-fh*1.5))
    tx1=min(original.width, round(max(all_x1)+fh*1.5))
    x_span=(tx0,tx1) if tx1-tx0 >= max(32, round(original.width*0.25)) else (0, original.width)
    guesses=bands(original,fh) if retry else []
    first_y=median(x.center for x in groups[0]); top_limit=first_y+max(11,2.8*fh)
    from variable_only import identity_proof, projection, identifies
    initial={'evidence':[{'reads':[(r.text,r.box,r.variant,r.tone) for r in g]} for g in groups[:7]]}
    proof=identity_proof(baseline,dictionary.game,initial) if retry else None
    fixed=()
    if proof:
        common, _, _=projection(*proof,baseline.sockets,baseline.superior,(diagnostics or {}).get('roll_profile','auto'))
        fixed=tuple(s for s in common if s[1] not in ('level','scalar') or s[1]=='scalar' and s[2]==s[3])
    skipped=0
    retries=[]
    if retry:
        for a,b in guesses:
            center=(a+b)/2
            close=next((g for g in groups if abs(median(x.center for x in g)-center)<=.75*fh),[])
            head=center<=top_limit and not (close and sum(is_boundary(r.text) for r in close)>len(close)//2)
            if not head and len(retries)>=13:
                continue
            if not head and close and fixed and len({r.variant for r in close if any(identifies(s,r.text) for s in fixed)})>=2:
                skipped+=1
                continue
            if not head and close and any(n>=2 for n in Counter(stat_reading(r.text) for r in close if stat_reading(r.text)).values()):
                continue
            if head and close and len({r.variant for r in close if compact(r.text) and dictionary.find(clean_header(r.text))[0]})>=3:
                continue
            retries.append((a,b,head))
    reads=[]
    for a,b,head in retries[:16]:
        center=(a+b)/2
        pad=max(2,round(fh*.25)); y0=max(0,a-pad); y1=min(original.height,b+pad)
        aligned=min(groups,key=lambda g:abs(median(r.center for r in g)-center))
        if abs(median(r.center for r in aligned)-center)>.77*fh:
            aligned=[]
        votes=Counter(r.tone for r in aligned if r.tone)
        tone=votes.most_common(1)[0][0] if votes else ''
        for i,img in enumerate(line_views(original,y0,y1,limit,header=head,x_span=x_span)):
            texts=[r.text.strip() for r in scan(img) if r.text.strip()]
            if not texts or len(texts)>2:
                continue
            rr=Reading(' '.join(texts),(x_span[0],a,x_span[1],b),5+i,tone)
            reads.append(rr)
    groups=group_rows([*(r for g in groups for r in g),*reads])
    upper=[g for g in groups if median(r.center for r in g)<=top_limit]
    shortlist=upper[:5]
    # Seed from every whole pass, then swap one row at a time against its neighbors.
    variants=[ls for ls in passes]
    for mode in (0,1):
        context=[]
        for g in shortlist:
            context.append(max(g,key=lambda r:(r.variant>=5 if mode else r.variant==preferred,len(compact(r.text)))))
        bottom=[r for g in groups[len(shortlist):len(shortlist)+3] if (r:=row_body(g,preferred))]
        variants.append(context+bottom)
        for j,g in enumerate(shortlist[:4]):
            seen=set()
            for r in g:
                k=(compact(r.text),r.tone)
                if k in seen or r==context[j]:
                    continue
                seen.add(k)
                variants.append(context[:j]+[r]+context[j+1:]+bottom)
    title=header_result(variants,dictionary)
    primary=passes[preferred]
    first_boundary=next((r.center for r in primary if is_boundary(r.text)),float('inf'))
    chosen=[]
    for g in groups:
        cy=median(r.center for r in g)
        if cy<first_boundary:
            elected=next((r for r in g if r.variant==preferred),None)
        else:
            elected=row_body(g,preferred)
        if elected:
            chosen.append(elected)
    tail=[r for r in chosen if r.center>=first_boundary]
    # Keep rune-composition / base lines and all baseline body positions. Only swap
    # out the header when the selected identity has informative, bounded evidence.
    prefix=[r for r in chosen if r.center<first_boundary]
    raw_title=[]
    tones={}
    recipe_used=False
    old_known=baseline.kind not in ('other',) and baseline.confidence=='높음'
    if title:
        score,ident,item,name,subtitle,anchor,recipe,tones=title
        same=(baseline.kind,compact(baseline.ko))==ident
        demote_rare = baseline.kind in ('rare','magic') and item.kind=='base'
        supported=score>=12 and not demote_rare and (not old_known or same or score>=32 or baseline.kind=='base' and item.kind in ('runeword','unique','set','rare','magic') and score>=21)
        if supported:
            recipe_used=recipe and not same
            raw_title=[name,*([subtitle] if subtitle and compact(subtitle)!=compact(name) else [])]
            # Keep observed lines (e.g. runes) below the elected header, excluding
            # versions of the same title/base spatial rows.
            prefix=[r for r in prefix if r.center>anchor.center+fh*(1.15 if subtitle else .55) and compact(r.text) not in {compact(x) for x in raw_title}]
    if not raw_title:
        raw_title=[r.text for r in prefix[:3] if not title_body(r.text)]
        prefix=[r for r in prefix if r.text not in raw_title and not title_body(r.text)]
        tones={r.text:r.tone for r in chosen[:4]}
    lines=raw_title+[r.text for r in prefix]+[r.text for r in tail]
    result=dictionary.parse('\n'.join(lines),tones,title_limit=len(raw_title))
    if recipe_used and result.kind=='runeword' and result.confidence=='높음':
        result.confidence='보통'
    # Cleaning a decorative prefix is for matching only; retain observed item flags.
    result.superior |= baseline.superior
    result.ethereal |= baseline.ethereal
    if old_known and result.confidence!='높음' and (baseline.kind,compact(baseline.ko))!=(result.kind,compact(result.ko)) and not raw_title:
        result=baseline
    if diagnostics is not None:
        diagnostics.update(row_retries=len(retries[:16]),fixed_retries_skipped=skipped,retry_reads=len(reads),row_count=len(groups),chosen_header=raw_title,
                           evidence=[{'selected':next((r.text for r in chosen if r in g),None),'reads':[[r.text,r.box,r.variant,r.tone] for r in g]} for g in groups])
    return result
