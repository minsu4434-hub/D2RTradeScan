"""Read-only, user-initiated public routes. No JS evaluation, cookies, auth, or redirects."""
from collections import Counter
from dataclasses import dataclass, asdict, field, replace
from datetime import datetime, timezone
from pathlib import Path
import logging
import re
import hashlib
import json
from threading import Event
from time import monotonic
from urllib.parse import urlencode, quote
from urllib.request import Request, HTTPRedirectHandler, build_opener
from urllib.error import HTTPError, URLError
from model import Listing, LABELS, SITES, compact, filter_rows, option_key, number, normalized, sort_rows
from store import utc, j
import traderie as tr

CC='https://www.chaoscube.co.kr'
CC_API='https://api.chaoscube.co.kr'
TR='https://traderie.com/diablo2resurrected'
IV='https://www.inven.co.kr/board/diablo2/'
EXCHANGE = {('ladder','sc'):'MmsnlUjedk',('nonladder','sc'):'NffCJuRXpO',('ladder','hc'):'oEJmfTTZln'}
CC_LADDERS = {'ladder':'LADDER', 'nonladder':'NON_LADDER'}
CC_MODES = {'sc':'SOFTCORE', 'hc':'HARDCORE'}
CC_PLATFORMS = {'pc':'PC', 'ps':'PLAYSTATION', 'xbox':'XBOX', 'switch':'SWITCH'}
CC_RARITIES = {'UNIQUE':'unique', 'SET':'set', 'RUNE_WORD':'runeword', 'RUNE':'rune', 'NORMAL':'base', 'MAGIC':'magic', 'RARE':'rare', 'CRAFTED':'other'}
LOG=logging.getLogger('d2r')
TOKEN=re.compile(r'\{\}|"(?:[^"\\]|\\.)*"|void\s+0\b|[A-Za-z_$][\w$]*|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|[{}\[\]:,]|[^\s]')


@dataclass
class Link:
    label: str
    url: str
    copy: str = ''
    note: str = ''


@dataclass
class SiteResult:
    status: str
    message: str
    http_code: int | None = None
    items: list = field(default_factory=list)
    read_count: int = 0
    result_count: int = 0
    supports_observed: dict = field(default_factory=dict)
    cached_age: int | None = None
    relaxed_count: int = 0
    excluded: dict = field(default_factory=dict)
    adapter_excluded: dict = field(default_factory=dict)
    filter_summary: str = ''


TRADERIE_ADAPTER_STAGES = {
    'item_mismatch':'상품 ID', 'state_or_side_excluded':'상태/거래 방향',
    'completion_unconfirmed':'완료 미확인', 'market_mismatch':'래더·모드·기기',
    'unmarked_excluded':'시장 미표기(응답)',
}
TRADERIE_LOCAL_STAGES = {
    'state_or_side':'상태/거래 방향(앱)', 'unmarked_market':'시장 미표기',
    'market':'래더·모드·기기(앱)', 'kind':'품목 종류', 'name':'품목명',
    'runeword_base':'룬워드 베이스', 'sockets':'홈 수', 'ethereal':'무형',
    'superior':'고급', 'ranges':'수치 범위', 'duplicate':'중복', 'limit':'표시 한도',
}


def traderie_cache_key(route,url):
    # Listing rows now carry affix property_id options. ID cache is unchanged.
    return ('traderie:v5:' if route=='listings' else 'traderie:v2:')+hashlib.sha256(url.encode('utf-8')).hexdigest()


class Traderie:
    key='traderie'
    reason='품목 검색 / Price Check · 사이트에서 조건 확인'

    @staticmethod
    def links(q):
        base_en = q.item.base.split('/')[-1].strip() if ('/' in q.item.base) else ''
        term = (base_en if (q.item.kind in ('rare', 'magic') and base_en) else '') or q.item.en or q.item.ko
        params={'search':term}
        if q.season!='all': params['prop_Ladder']='true' if q.season=='ladder' else 'false'
        if q.mode!='all': params['prop_Mode']='softcore' if q.mode=='sc' else 'hardcore'
        if q.platform!='all': params['prop_Platform']={'pc':'PC','ps':'PlayStation','xbox':'Xbox','switch':'Switch'}[q.platform]
        tab={'buy':'Looking For','sell':'Selling','both':'Selling / Looking For'}[q.side]
        note=f'품목을 열고 {tab} 확인. 검색 주소의 래더·모드·기기 전달은 미검증이므로 사이트에서 다시 선택하세요.'
        out = []
        direct = tr.product_browser_url(q)
        if direct:
            direct_url, direct_lbl, flabels = direct
            f_note = (' · '.join(flabels) + ' 필터 자동 적용.') if flabels else '베이스/등급 필터 자동 적용.'
            out.append(Link(f'필터 직행 ({direct_lbl})', direct_url, term, f_note + f' 사이트에서 {tab} 탭을 확인하세요.'))
        out.append(Link('품목 검색',TR+'/products?'+urlencode(params,quote_via=quote),term,note))
        out.append(Link('Price Check',TR+'/price-check',term,'사이트에서 품목과 조건을 직접 선택하세요.'))
        return out


class Inven:
    key='inven'
    reason='거래 게시판 성인인증 / 로그인 필요'

    @staticmethod
    def links(q):
        base_ko = q.item.base.split('/')[0].strip() if q.item.base else ''
        term = (f'레어 {base_ko}' if q.item.kind == 'rare' and base_ko else (f'매직 {base_ko}' if q.item.kind == 'magic' and base_ko else (q.item.ko or q.item.en)))
        boards=[]
        if q.mode!='hc':
            if q.season!='nonladder': boards.append(('래더 거래 게시판','6308'))
            if q.season!='ladder': boards.append(('스탠다드 거래 게시판','5887'))
        if q.mode!='sc': boards.append(('하드코어 거래 게시판','5816'))
        side={'buy':'구매글','sell':'판매글','both':'구매·판매글'}[q.side]
        return [Link(label,IV+id,term,f'검색어를 붙여넣고 {side}·래더/모드를 게시판에서 직접 확인하세요.') for label,id in boards]


class ChaosCube:
    key='chaoscube'
    reason='거래소 판매 목록 및 통합검색 내 공식 거래 게시판 첫 페이지 표본 · 완료가·콘솔 미확인'

    @staticmethod
    def board_route(q):
        if q.platform not in ('all','pc'): return None
        base_ko = q.item.base.split('/')[0].strip() if q.item.base else ''
        term = (f'레어 {base_ko}' if q.item.kind == 'rare' and base_ko else (q.item.ko or q.item.en))
        return CC+'/board/search?'+urlencode({'t':term},quote_via=quote)

    @staticmethod
    def routes(q):
        if q.side=='buy' or q.platform not in ('all','pc'): return []
        return [(s,m,key,CC+'/exchange/list/'+key) for (s,m),key in EXCHANGE.items() if q.season in ('all',s) and q.mode in ('all',m)]

    @classmethod
    def links(cls,q):
        base_ko = q.item.base.split('/')[0].strip() if q.item.base else ''
        term = (f'레어 {base_ko}' if q.item.kind == 'rare' and base_ko else (f'매직 {base_ko}' if q.item.kind == 'magic' and base_ko else (q.item.ko or q.item.en)))
        suffix=[]
        if q.keyword_options:
            if q.item.kind=='runeword' and q.item.base: suffix.append(q.item.base.split(' / ')[0])
            if q.item.sockets: suffix.append(f'{q.item.sockets}홈')
            if q.item.ethereal: suffix.append('무형')
            if not q.ignore_options:
                for key,lo,hi in q.filters:
                    from model import OPTIONS
                    label=OPTIONS.get(key,(key,))[0]
                    suffix.append(f'{label} {lo:g}' if lo is not None and lo==hi else label)
        if q.side=='buy': suffix.append('삽니다')
        keyword=' '.join([term,*suffix]).strip()
        links=[]
        if q.side!='buy':
            routes=cls.routes(q)
            links += [Link(f'{LABELS[s]} · {LABELS[m]} 거래소',url,term,'사이트에서 품목과 조건을 선택하세요. 모드별 메뉴는 현재 공유 링크입니다.') for s,m,_,url in routes]
            links.append(Link('전체 거래소 · 조건 직접 선택',CC+'/exchange/list/all',term,'플랫폼·판본·소프트/하드코어 및 완료 여부는 사이트에서 직접 선택하세요.'))
        links.append(Link('게시글 통합 검색',CC+'/board/search?'+urlencode({'t':keyword},quote_via=quote),term,'다른 게시판도 섞입니다. 게임·모드와 거래방향을 직접 확인하세요.'))
        return links


ADAPTERS = {a.key:a for a in (Traderie,ChaosCube,Inven)}


def atom(token, env):
    if token in env: return env[token]
    if re.fullmatch(r'void\s+0',token): return None
    return json.loads(token)


def decode_nuxt(html):
    # Supported Nuxt 2 data literal or minified IIFE with literal arguments. Never execute script.
    state = re.search(r'window\.__NUXT__\s*=\s*(.*?)</script\s*>',html,re.S)
    if not state: raise ValueError('missing SSR')
    s=state[1].strip()
    if s.startswith('{'):
        return json.loads(s.rstrip(';'))['data'][0]
    match=re.match(r'\(function\(([^()]*)\)\{',s)
    if not match: raise ValueError('unknown Nuxt wrapper')
    payload = s.split('return {layout:',1)[1].split(',data:',1)[1].split(',fetch:',1)[0]
    args = s.rsplit('}}(',1)
    if len(args)!=2 or not args[1].endswith('));'): raise ValueError('missing bindings')
    names = match[1].split(',')
    args_tokens = TOKEN.findall(args[1][:-3]); vals = args_tokens[::2]
    if len(vals)!=len(names) or any(t!=',' for t in args_tokens[1::2]): raise ValueError('bad bindings')
    env = dict(zip(names,(atom(t,{}) for t in vals)))
    ts=iter(TOKEN.findall(payload))

    def decode(t, depth=0):
        if depth>70: raise ValueError('literal too deep')
        if t=='{}': return {}
        if t not in ('{','['): return atom(t,env)
        close='}' if t=='{' else ']'
        value={} if t=='{' else []
        current=next(ts)
        while current!=close:
            if t=='{':
                key=json.loads(current) if current.startswith('"') else current
                if next(ts)!=':': raise ValueError('expected colon')
                value[key]=decode(next(ts),depth+1)
            else:
                value.append(decode(current,depth+1))
            current=next(ts)
            if current==close: break
            if current!=',': raise ValueError('expected comma')
            current=next(ts)
        return value

    result=decode(next(ts))
    if next(ts,None) is not None or not isinstance(result,list) or not result or not isinstance(result[0],dict):
        raise ValueError('invalid data')
    return result[0]


def parse_exchange(body, expected, observed):
    payload=decode_nuxt(body)
    p=payload['itemSearchParams']; source=payload['items']
    if not isinstance(source,list) or not isinstance(payload['total'],int): raise ValueError('invalid result schema')
    seasons={'LADDER':'ladder','NON_LADDER':'nonladder'}; modes={'SOFTCORE':'sc','HARDCORE':'hc'}
    if (seasons.get(p['d2REXLadderType']),modes.get(p['d2REXGameModeType'])) != expected or p.get('onSalesBasicStatus')!='IN_PROGRESS_SALE':
        raise ValueError('public preset changed')
    rows=[]
    for x in source:
        if not isinstance(x,dict) or not str(x.get('id','')).isdigit(): raise ValueError('invalid listing ID')
        if x.get('onSalesBasicStatus')!='IN_PROGRESS_SALE' or x.get('exchangeType')!='normal' or x.get('isSale')!='trade' or x.get('soldout'):
            continue  # auctions/ambiguous states are not comparable asking prices
        md=x.get('mode') or {}; s=x.get('sellInfo') or {}
        price=number(s.get('amount')); price=price if price is not None and price>0 else None
        names=[x.get(k) for k in ('name','preset')]+(x.get('tags') or [])
        # Some runeword rows identify their base or item name in similar fields. Keep free-form titles separate.
        names=[n for n in names if isinstance(n,str)]
        opts={}
        for attr in ('baseInfo','magicInfo','runeInfo','etcInfo'):
            for option in x.get(attr) or []:
                if not isinstance(option,dict): continue
                key=option_key(re.sub(r'<[^>]+>','',str(option.get('label') or '')))
                value=option.get('value')
                if type(value) in (float,int) and key and number(value) is not None: opts[key]=value
        for dest, val in [('sockets',x.get('socket')),('ethereal',x.get('ethereal'))]:
            if type(val) in (int,bool): opts[dest]=int(val)
        if x.get('qualityType')=='superior': opts['superior']=1
        kind={'unique':'unique','set':'set','runeword':'runeword','rune':'rune'}.get(x.get('rarity'),'')
        if not kind and x.get('name') in ('작은 부적','큰 부적','거대 부적'): kind='charm'
        season=seasons.get(md.get('gameType'),'unknown'); mode=modes.get(md.get('mode'),'unknown')
        platform={'PC':'pc','PLAYSTATION':'ps','XBOX':'xbox','SWITCH':'switch'}.get(md.get('platform'),'unknown')
        ident=str(x['id'])
        rows.append(Listing(id=ident,title=x.get('title') or x.get('name') or '(제목 없음)',url=CC+'/exchange/detail/'+ident,side='sell',season=season,mode=mode,platform=platform,
            price_raw=str(s['amount']) if price is not None else '',currency='CP' if price is not None else 'unknown',price=price,
            posted=str(s.get('regDate') or ''),observed=observed,names=names,options=opts,kind=kind,
            season_src='field' if season!='unknown' else '',mode_src='field' if mode!='unknown' else '',edition=str(md.get('game') or ''),quantity=x.get('quantity')))
    return rows,len(source)


BOARD = re.compile(r'd2-rsrct-(ladd|std)Trd-(dlc)?(SC|HC)(item|cp)Trd(?:-\d+)?',re.I)
BUY = re.compile(r'구매합니다|구매\s*희망|구매\s*원|구합니다|구해요|구함|삽니다|사요|\bwtb\b|\biso\b',re.I)
SELL = re.compile(r'판매합니다|판매해요|판매\s*중|팝니다|팔아요|팜(?=\W|$)|\bwts\b',re.I)
CP = re.compile(r'(?<![\d.,])(\d{1,3}(?:,\d{3})+|\d+)\s*CP\b',re.I)


def parse_board(body, term, observed):
    data=decode_nuxt(body)
    if normalized(data['enteredSearchText'])!=normalized(term) or not isinstance(data['items'],list) or not isinstance(data['total'],int):
        raise ValueError('public keyword state did not match')
    rows=[]
    for x in data['items']:
        board=(x.get('board') or {}).get('code',''); route=BOARD.fullmatch(board)
        if not route or x.get('status')!='UNDELETED' or not str(x.get('id','')).isdigit():continue
        title=x.get('title') or ''
        if re.search(r'거래\s*완료|판매\s*완료|구매\s*완료|\[완료\]',title):continue
        label=x.get('label') or ''
        buy=bool(BUY.search(title)) or label=='구매'; sell=bool(SELL.search(title)) or label=='판매'
        if buy==sell:continue  # mixed or unspecified is not a confident direction
        ident=str(x['id']); cp=list(CP.finditer(title)) if route[4].lower()=='cp' else []
        # Only retain an explicitly stated CP ask/offer from simple single-price titles.
        price=number(cp[0][1].replace(',','')) if len(cp)==1 and not re.search(r'[/\n]|\d\s*~\s*\d',title) else None
        if price is not None and price<=0:price=None
        rows.append(Listing('post-'+ident,title,CC+'/board/'+board+'/'+ident,side='buy' if buy else 'sell',
            season='ladder' if route[1].lower()=='ladd' else 'nonladder',mode=route[3].lower(),
            price_raw=cp[0][1] if price is not None else '',currency='CP' if price is not None else 'unknown',price=price,
            posted=str(x.get('createDate') or ''),observed=observed,season_src='board',mode_src='board',
            edition='DLC (게시판 코드)' if route[2] else ''))
    return rows,len(data['items'])


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self,*args,**kwargs): return None


def get_public(url):
    req=Request(url,headers={'User-Agent':'D2RTradeScan/1.0 (local personal use)','Accept':'text/html'},method='GET')
    try:
        with build_opener(NoRedirect()).open(req,timeout=9) as response:
            body=response.read(5_000_001)
            if len(body)>5_000_000: return 'error',response.status,'공개 응답 크기 한도를 넘었습니다.',''
            html=body.decode('utf-8',errors='replace')
            if response.headers.get('cf-mitigated') or re.search(r'<title>\s*Just a moment|연령 확인이 필요한 페이지입니다|성인인증 절차가 필요합니다|^\s*<script>\s*login\(',html,re.I):
                return 'blocked',response.status,'인증·챌린지가 감지되어 자동 조회를 중단했습니다.',''
            return 'ok',response.status,'',html
    except HTTPError as e:
        code=e.code; e.close()
        if code in (401,403,429) or 300<=code<400:
            return 'blocked',code,('요청을 제한했습니다. 설정의 조회 간격을 늘린 뒤 다시 시도해 주세요.' if code==429 else f'접근 제한 또는 리디렉션 (HTTP {code}).'),' '
        return 'error',code,f'공개 목록 HTTP {code}.',''
    except (URLError,TimeoutError,OSError):
        return 'error',None,'인터넷 연결을 확인해 주세요.',''


def cube_api_json(path, payload=None):
    url = CC_API + path
    headers = {'User-Agent':'D2RTradeScan/1.0 (local personal use)','Accept':'application/json'}
    data = None
    method = 'GET'
    if payload is not None:
        headers['Content-Type'] = 'application/json'
        data = json.dumps(payload).encode('utf-8')
        method = 'POST'
    req = Request(url, data=data, headers=headers, method=method)
    try:
        with build_opener(NoRedirect()).open(req, timeout=9) as response:
            body = response.read(5_000_001)
            if len(body) > 5_000_000:
                return 'error', response.status, '공개 응답 크기 한도를 넘었습니다.', None
            if response.headers.get('cf-mitigated'):
                return 'blocked', response.status, '인증·챌린지가 감지되어 자동 조회를 중단했습니다.', None
            return 'ok', response.status, '', json.loads(body.decode('utf-8', errors='replace'))
    except HTTPError as e:
        code = e.code; e.close()
        if code in (401, 403, 429) or 300 <= code < 400:
            return 'blocked', code, ('요청을 제한했습니다. 설정의 조회 간격을 늘린 뒤 다시 시도해 주세요.' if code == 429 else f'접근 제한 또는 리디렉션 (HTTP {code}).'), None
        return 'error', code, f'공개 API HTTP {code}.', None
    except (URLError, TimeoutError, OSError):
        return 'error', None, '인터넷 연결을 확인해 주세요.', None
    except (ValueError, TypeError):
        return 'error', None, '카오스큐브 JSON 응답을 읽지 못했습니다.', None


def _item_category_hints(item):
    """Infer ChaosCube category keyword, class hint, and stat hints for rare/magic/crafted/charm/jewel items."""
    from game_data import load_game
    base_ko = item.base.split('/')[0].strip() if item.base else ''
    text_blob = ' '.join([item.ko, item.en, item.base, item.raw, *(r[0] for r in item.options if r)])
    c_blob = compact(text_blob)

    # 1. Category from game_dictionary base type tags first, then text fallback
    cat = ''
    game = load_game()
    bcode = game.base_code(base_ko) if base_ko else (game.base_code(item.ko) if item.ko else None)
    tags = set(game.all_bases[bcode][5]) if bcode and bcode in game.all_bases else set()
    if 'circ' in tags or any(w in c_blob for w in ('써클릿', '코로니트', '티아라', '다이어뎀', 'circlet', 'coronet', 'tiara', 'diadem')):
        cat = '써클릿'
    elif 'amul' in tags or '목걸이' in c_blob or 'amulet' in c_blob:
        cat = '목걸이'
    elif 'ring' in tags or '반지' in c_blob or 'ring' in c_blob:
        cat = '반지'
    elif 'scha' in tags or '작은부적' in c_blob:
        cat = '작은 부적'
    elif 'mcha' in tags or '큰부적' in c_blob:
        cat = '큰 부적'
    elif 'lcha' in tags or '거대부적' in c_blob:
        cat = '거대 부적'
    elif item.kind == 'jewel' or '주얼' in c_blob or 'jewel' in c_blob:
        cat = '주얼'
    elif 'glov' in tags or any(w in c_blob for w in ('글러브', '장갑', '건틀릿', '미트')):
        cat = '글러브'
    elif 'boot' in tags or any(w in c_blob for w in ('부츠', '그리브')):
        cat = '부츠'
    elif 'belt' in tags or any(w in c_blob for w in ('벨트', '허리띠', '새시', '코일')):
        cat = '벨트'
    elif 'phlm' in tags:
        cat = '바바리안 투구'
    elif 'pelt' in tags:
        cat = '드루이드 펠트'
    elif 'h2h' in tags:
        cat = '어쌔신 카타르'
    elif 'shie' in tags or 'shld' in tags:
        cat = '방패'
    elif 'tors' in tags:
        cat = '갑옷'
    elif 'helm' in tags:
        cat = '투구'
    elif 'jave' in tags:
        cat = '재벌린'
    elif 'bow' in tags:
        cat = '보우'

    # 2. Class hints from options / raw text
    cls_tokens = []
    class_rules = (
        (('악마술사', '기괴기술', '혼돈기술', '악마기술', 'warlock', 'eldritch'), ('악마술사', '워록')),
        (('원소술사', '소서리스', '번개기술', '화염기술', '냉기기술', 'sorceress'), ('소서리스', '원소술사')),
        (('성기사', '팔라딘', '공격오라', '방어오라', 'paladin'), ('팔라딘', '성기사')),
        (('강령술사', '네크로맨서', '독과뼈', '저주', 'necromancer'), ('네크로맨서', '강령술사')),
        (('드루이드', '변신기술', '회오리바람', 'druid'), ('드루이드',)),
        (('야만용사', '바바리안', '함성', '전투숙련', 'barbarian'), ('바바리안', '야만용사')),
        (('암살자', '어쌔신', '덫기술', '무술', '그림자단련', 'assassin'), ('어쌔신', '암살자')),
        (('아마존', '창과투창', '활과쇠뇌', '지속효과', 'amazon'), ('아마존',)),
    )
    for needles, targets in class_rules:
        if any(n in c_blob for n in needles):
            cls_tokens.extend(targets)

    # 3. Key stat hints
    stat_hints = []
    opt_keys = {option_key(r[0]) for r in item.options if r}
    if 'fcr' in opt_keys or '시전속도' in c_blob:
        stat_hints.append('패캐')
    if 'frw' in opt_keys or '달리기' in c_blob:
        stat_hints.append('달려')
    if '@res' in opt_keys or '모든저항' in c_blob:
        stat_hints.append('모든 저항')
    if 'ias' in opt_keys or '공격속도' in c_blob:
        stat_hints.append('공속')
    if 'mf' in opt_keys:
        stat_hints.append('매찬')
    if 'gf' in opt_keys:
        stat_hints.append('삥')
    if 'ed' in opt_keys:
        stat_hints.append('증뎀')
    if '생명력흡수' in c_blob:
        stat_hints.append('라흡')
    if '마나흡수' in c_blob:
        stat_hints.append('마흡')
    if '라흡' in stat_hints and '마흡' in stat_hints:
        stat_hints.append('듀얼')
    if item.sockets >= 3:
        stat_hints.append('3솟')
    elif item.sockets == 2:
        stat_hints.append('2솟')
    if item.ethereal:
        stat_hints.append('에테')
    if '기괴기술' in c_blob:
        stat_hints.append('기괴')
    if '혼돈기술' in c_blob:
        stat_hints.append('혼돈')
    if '악마기술' in c_blob:
        stat_hints.append('악마')
    return cat, cls_tokens, stat_hints


def resolve_cube_fil_entry(catalog, item):
    """Find best matching ChaosCube catalog entry (id, label) for both named and rare/magic/crafted items."""
    if not catalog or not (item.ko or item.en or item.base):
        return None, ''
    want_ko = compact(item.ko)
    want_en = compact(item.en)
    want_kind = item.kind
    exact_kind = []
    exact_any = []
    alias_hits = []
    for entry in catalog:
        fid = entry.get('id')
        if not isinstance(fid, int):
            continue
        eko = compact(entry.get('ko') or '')
        een = compact(entry.get('en') or '')
        rarity = CC_RARITIES.get(str(entry.get('rarity') or '').upper(), '')
        aliases = {compact(a) for a in (entry.get('aliases') or []) if compact(a)}
        matched_exact = bool((want_ko and eko == want_ko) or (want_en and een == want_en))
        if matched_exact:
            if rarity == want_kind or (want_kind in ('charm', 'jewel') and rarity in ('base', 'unique', '')):
                exact_kind.append((fid, entry.get('ko') or entry.get('en') or ''))
            else:
                exact_any.append((fid, entry.get('ko') or entry.get('en') or ''))
        elif (want_ko and want_ko in aliases) or (want_en and want_en in aliases):
            if not want_kind or want_kind == 'other' or rarity == want_kind:
                alias_hits.append((fid, entry.get('ko') or entry.get('en') or ''))
    if want_kind not in ('rare', 'magic', 'charm', 'jewel'):
        for bucket in (exact_kind, exact_any, alias_hits):
            if bucket:
                return bucket[0]
        # Named items (unique/set/runeword/rune) must NEVER fall back to rare/magic/normal categories.
        if want_kind in ('unique', 'set', 'runeword', 'rune'):
            return None, ''

    # Category-based resolution for Rare / Magic / Crafted / Charm / Jewel (and base fallback)
    cat, cls_tokens, stat_hints = _item_category_hints(item)
    if cat:
        want_rarities = {
            'rare': ('RARE',),
            'magic': ('MAGIC',),
            'charm': ('MAGIC',),
            'jewel': ('RARE', 'MAGIC') if len(item.options) >= 4 else ('MAGIC', 'RARE'),
            'other': ('CRAFTED', 'RARE'),
            'base': ('NORMAL',),
        }.get(want_kind, ('RARE', 'MAGIC', 'NORMAL'))
        cat_keys = {compact(cat)}
        if cat == '반지':
            cat_keys.add('링')
        best = None
        for entry in catalog:
            fid = entry.get('id')
            if not isinstance(fid, int):
                continue
            r_raw = str(entry.get('rarity') or '').upper()
            if r_raw not in want_rarities:
                continue
            ko = str(entry.get('ko') or '')
            ck = compact(ko)
            if not any(k in ck for k in cat_keys):
                continue
            # Avoid confusing '작은 부적' with '큰 부적'/'거대 부적'
            if cat in ('작은 부적', '큰 부적', '거대 부적') and compact(cat) not in ck:
                continue
            score = 10 - want_rarities.index(r_raw) * 3
            alias_blob = compact(' '.join(entry.get('aliases') or []))
            full_blob = ck + alias_blob
            if cls_tokens:
                if any(compact(t) in ck for t in cls_tokens):
                    score += 30
                elif any(compact(t) in alias_blob for t in cls_tokens):
                    score += 20
                elif '스킬' in ko:
                    # Different class skill category — penalize strongly
                    score -= 25
            else:
                if '스킬' in ko:
                    score -= 10
            for sh in stat_hints:
                if compact(sh) in ck:
                    score += 6
                elif compact(sh) in full_blob:
                    score += 2
            if '기타' in ko or '일반' in ko:
                score -= 1
            cand = (score, fid, ko)
            if best is None or cand[0] > best[0]:
                best = cand
        if best is not None and best[0] > 0:
            return best[1], best[2]

    for bucket in (exact_kind, exact_any, alias_hits):
        if bucket:
            return bucket[0]
    return None, ''


def resolve_cube_fil(catalog, item):
    """Find ChaosCube fastItemListId matching the scanned item."""
    return resolve_cube_fil_entry(catalog, item)[0]


def _format_local_stamp(iso_text):
    """Convert an ISO timestamp (with Z or offset) to local YYYY-MM-DD HH:MM and normalized ISO string."""
    if not iso_text:
        return '', ''
    raw = str(iso_text).strip()
    norm = raw[:-1] + '+00:00' if raw.endswith('Z') else raw
    try:
        dt = datetime.fromisoformat(norm)
        local = dt.astimezone() if dt.tzinfo else dt
        return local.strftime('%Y-%m-%d %H:%M'), local.isoformat(timespec='seconds')
    except ValueError:
        return raw[:16].replace('T', ' '), ''


def parse_cube_api_items(payload, observed, *, completed=False):
    rval = payload.get('rval') if isinstance(payload, dict) else None
    if isinstance(rval, dict) and rval.get('data') is None and rval.get('totalCount', 0) == 0:
        return [], 0
    source = rval.get('data') if isinstance(rval, dict) else None
    if not isinstance(source, list):
        raise ValueError('invalid chaoscube api schema')
    seasons = {'LADDER':'ladder', 'NON_LADDER':'nonladder'}
    modes = {'SOFTCORE':'sc', 'HARDCORE':'hc'}
    platforms = {'PC':'pc', 'PLAYSTATION':'ps', 'XBOX':'xbox', 'SWITCH':'switch'}
    rows = []
    for x in source:
        if not isinstance(x, dict) or not str(x.get('id', '')).isdigit():
            continue
        status = x.get('onSalesBasicStatus')
        if completed:
            if status != 'TRADE_COMPLETED':
                continue
        elif status != 'IN_PROGRESS_SALE':
            continue
        if x.get('onSaleMarketType') not in (None, 'SELLOFF', 'NORMAL'):
            continue
        price = number(x.get('amount'))
        price = price if price is not None and price > 0 else None
        name_ko = str(x.get('onSalesItemBasicNameKo') or '').strip()
        name_en = str(x.get('onSalesItemBasicNameEn') or '').strip()
        base_ko = str(x.get('onSalesItemBasicNameBaseKo') or '').strip()
        base_en = str(x.get('onSalesItemBasicNameBaseEn') or '').strip()
        fil_ko = str(x.get('fastItemListNameKo') or '').strip()
        aliases = [a.strip() for a in str(x.get('itemAliasKo') or '').split(',') if a.strip()]
        names = [n for n in (name_ko, name_en, base_ko, base_en, fil_ko, *aliases) if n]
        opts = {}
        highlights = []
        raw_opts = x.get('onSalesItemOptions')
        if isinstance(raw_opts, str) and raw_opts.startswith('['):
            try:
                opt_list = json.loads(raw_opts)
            except ValueError:
                opt_list = []
        elif isinstance(raw_opts, list):
            opt_list = raw_opts
        else:
            opt_list = []
        for o in opt_list:
            if not isinstance(o, dict):
                continue
            vals = o.get('on_sales_item_option_values') or []
            num_vals = [v for v in vals if isinstance(v, dict) and v.get('item_option_value_number_value') is not None]
            if len(num_vals) != 1:
                continue
            val = number(num_vals[0].get('item_option_value_number_value'))
            if val is None:
                continue
            fko = str(o.get('on_sales_item_option_filter_name_ko') or '')
            mko = str(o.get('on_sales_item_option_modifier_name_ko') or '')
            rtxt = re.sub(r'<[^>]+>', '', str(num_vals[0].get('item_option_value_range_value') or '')).strip()
            key = None
            if '적의 독 저항' in fko or '적의 독 저항' in mko:
                key = 'passive_pois_pierce'
            elif '적의 번개 저항' in fko or '적의 번개 저항' in mko:
                key = 'passive_ltng_pierce'
            elif '적의 냉기 저항' in fko or '적의 냉기 저항' in mko:
                key = 'passive_cold_pierce'
            elif '적의 화염 저항' in fko or '적의 화염 저항' in mko:
                key = 'passive_fire_pierce'
            elif '번개 기술 피해' in fko or '번개 기술 피해' in mko:
                key = 'passive_ltng_mastery'
            elif '냉기 기술 피해' in fko or '냉기 기술 피해' in mko:
                key = 'passive_cold_mastery'
            elif '화염 기술 피해' in fko or '화염 기술 피해' in mko:
                key = 'passive_fire_mastery'
            elif '피해 +' == fko.strip() or mko.strip() == '피해 +$0':
                key = 'dmg'
            elif '최대 피해' in fko or '최대 피해' in mko:
                key = 'max_dmg'
            elif '최소 피해' in fko or '최소 피해' in mko:
                key = 'min_dmg'
            elif '전투 지시' in fko or '전투 지시' in mko or '전투 지시' in rtxt:
                key = 'oskill:Battle Orders'
            elif '강타' in fko or '강타' in mko:
                key = 'cb'
            elif '방어력 +$0' == mko.strip():
                key = 'bonus_def'
            elif '방어력 +$0% 증가' == mko.strip() or '방어력 증가' in fko:
                key = 'edef'
            elif '피해 +$0% 증가' == mko.strip() or '피해 증가' in fko:
                key = 'ed'
            elif '적 처치 시 생명력' in fko or '적 처치 시 생명력' in mko:
                key = 'heal_kill'
            elif '적 처치 시 마나' in fko or '적 처치 시 마나' in mko:
                key = 'mana_kill'
            elif ('기술' in mko or '기술' in fko or '전용' in mko or '전용' in rtxt) and '모든 기술' not in mko and '모든 기술' not in fko and '피해' not in mko:
                from pricing import class_skill_key
                key = class_skill_key(rtxt or mko or fko, fil_ko)
            elif '생명력 흡수' in mko or '생명력 흡수' in fko:
                key = 'lifedrainmindam'
            elif '마나 흡수' in mko or '마나 흡수' in fko:
                key = 'manadrainmindam'
            else:
                key = option_key(rtxt or mko or fko)
            if key:
                if key.startswith(('class_skills', 'skill_')):
                    opts[key] = max(opts.get(key, 0.0), val)
                else:
                    opts[key] = val
            is_var = str(o.get('on_sales_item_option_is_fixed_value')).lower() == 'false'
            if is_var and rtxt and len(highlights) < 4:
                clean_h = ' '.join(re.sub(r'\s*\([^)]*~\s*[^)]*\)', '', rtxt).split())
                if clean_h and clean_h not in highlights:
                    highlights.append(clean_h)
        sock = x.get('onSalesItemBasicSocketCount')
        if isinstance(sock, int) and sock > 0:
            opts['sockets'] = sock
        eth_val = x.get('onSalesItemBasicIsEthereal')
        if isinstance(eth_val, bool):
            opts['ethereal'] = int(eth_val)
        if str(x.get('onSalesItemBasicItemQualityType') or '').upper() == 'SUPERIOR':
            opts['superior'] = 1
        rarity_raw = str(x.get('onSalesItemBasicItemRarityType') or '').upper()
        kind = CC_RARITIES.get(rarity_raw, '')
        if kind in ('base', 'magic') and (name_ko in ('작은 부적', '큰 부적', '거대 부적') or base_ko in ('작은 부적', '큰 부적', '거대 부적')):
            kind = 'charm'
        if kind in ('base', 'magic', 'rare') and (name_ko == '주얼' or base_ko == '주얼'):
            kind = 'jewel'
        season = seasons.get(x.get('d2REXLadderType'), 'unknown')
        mode = modes.get(x.get('d2REXGameModeType'), 'unknown')
        platform = platforms.get(x.get('d2REXPlatformType'), 'unknown')
        rar_prefix = {'RARE': '레어', 'MAGIC': '매직', 'CRAFTED': '크래프트'}.get(rarity_raw, '')
        if name_ko or name_en:
            head = name_ko or name_en
            if base_ko and compact(base_ko) != compact(head):
                head = f'{head} ({base_ko})'
        elif base_ko or base_en:
            bname = base_ko or base_en
            head = f'{rar_prefix} {bname}'.strip() if rar_prefix else bname
        else:
            head = fil_ko or '(제목 없음)'
        title_parts = [head]
        if opts.get('ethereal'):
            title_parts[0] = '[무형] ' + title_parts[0]
        if highlights:
            title_parts.append(' · '.join(highlights))
        ident = str(x['id'])
        if completed:
            end_raw = x.get('endDate')
            if end_raw:
                created, row_observed = _format_local_stamp(end_raw)
            else:
                # No actual completion date: display fallback timestamp for UI, leave observed empty so daily completed history skips fabricated dates.
                created, _ = _format_local_stamp(x.get('lastModifiedDate') or x.get('createDate') or '')
                row_observed = ''
        else:
            created, _ = _format_local_stamp(x.get('createDate') or x.get('startDate') or '')
            row_observed = observed
        updated, _ = _format_local_stamp(x.get('lastModifiedDate') or x.get('forceUpdateDate') or '')
        rows.append(Listing(
            id=ident,
            title=' · '.join(title_parts),
            url=CC + '/exchange/detail/' + ident,
            side='sell',
            season=season,
            mode=mode,
            platform=platform,
            price_raw=f'{price:,.0f}' if price is not None else '',
            currency='CP' if price is not None else 'unknown',
            price=price,
            posted=created,
            updated=updated,
            observed=row_observed,
            completed=completed,
            names=names,
            options=opts,
            kind=kind,
            base=base_ko or base_en,
            season_src='field' if season != 'unknown' else '',
            mode_src='field' if mode != 'unknown' else '',
            edition=str(x.get('d2REXGameType') or ''),
            quantity=x.get('quantity'),
        ))
    return rows, len(source)


class Engine:
    def __init__(self,store,dictionary,fetch=get_public,fetch_traderie=tr.get_json,fetch_cube_api=None):
        self.store=store; self.dictionary=dictionary; self.fetch=fetch
        self.fetch_traderie=fetch_traderie
        self.fetch_cube_api=cube_api_json if (fetch_cube_api is None and fetch is get_public) else fetch_cube_api
        self.traderie_last_request=0.0
        self.traderie_blocked=None
        self.last_request=0.0
        self.blocked=None

    def run(self,q,force=False,cancel=None,progress=lambda *_:None,*,allow_traderie=False):
        cancel=cancel or Event(); settings=self.store.settings()
        results={}; allrows=[]
        LOG.info('search item_key=%r sites=%s side=%s season=%s mode=%s platform=%s filters=%s',q.item.key,q.sites,q.side,q.season,q.mode,q.platform,j([] if q.ignore_options else q.filters))
        for key in q.sites:
            if cancel.is_set(): break
            progress(key,'조회 중…')
            if key=='traderie':
                result=self.traderie(q,settings,cancel,progress,allow_traderie)
            elif key!='chaoscube':
                result=SiteResult('blocked','자동 조회 불가 ('+ADAPTERS[key].reason+') · 래더 축 미지원(자동) · 모드 축 미지원(자동)')
            else:
                result=self.cube(q,settings,force,cancel,progress)
                terms=self.dictionary.terms(q.item)
                if getattr(result, 'matched_category', ''):
                    terms=[result.matched_category, *terms]
                result.items=filter_rows(result.items,q,terms)
                result.result_count=len(result.items)
                if result.status=='ok' and not result.items: result.status='empty'
            results[key]=result
            allrows.extend(result.items)
            LOG.info('site=%s status=%s http=%s read=%s matched=%s age=%s',key,result.status,result.http_code,result.read_count,result.result_count,result.cached_age)
            progress(key,result.status)
        rows=allrows
        sort_rows(rows,q)
        self.store.record(q,rows,{k:{'status':r.status,'read':r.read_count,'matched':r.result_count} for k,r in results.items()})
        return rows,results

    def traderie(self,q,settings,cancel,progress,allowed):
        fallback=' · 기존 브라우저 링크에서 직접 확인하세요.'
        if not settings['traderie_enabled']:
            return SiteResult('blocked','트레더리 자동 조회 꺼짐'+fallback)
        if self.traderie_blocked:
            code,reason=self.traderie_blocked
            return SiteResult('limited',reason+' · 이 앱 실행에서는 다시 요청하지 않습니다'+fallback,code)
        if not allowed:
            return SiteResult('unsupported','트레더리는 검색 버튼으로만 조회합니다'+fallback)
        base_target = tr.resolve_base_target(q.item)
        rare_mode = base_target is not None
        rare_label = ''
        rare_base_en = ''
        rare_base_ko = ''
        if rare_mode:
            item_id, rare_base_en, rare_base_ko = base_target
            prefix = '레어 ' if q.item.kind == 'rare' else ('매직 ' if q.item.kind == 'magic' else '')
            rare_label = f'{prefix}{rare_base_ko}'
        else:
            term=normalized(q.item.en)
            if not term or len(term)>150:
                return SiteResult('unsupported','확정된 영문 품목명 또는 지원되는 레어·매직 베이스가 필요합니다'+fallback)

        supplied=len(q.filters) if not q.ignore_options else 0
        q=replace(q,filters=tr.roll_filters(q))
        rows=[]; stats={}; ages=[]; read=0; code=None; server_filtered=False
        def get(route,params,parser):
            nonlocal code
            url=tr.api_url(route,params)
            key=traderie_cache_key(route,url)
            stamp,cached=self.store.cache(key)
            age=(datetime.now(timezone.utc)-datetime.fromisoformat(stamp)).total_seconds() if stamp else None
            if cancel.is_set(): return 'cancelled','중지됨',None
            # An explicit refresh of other sites must not bypass this ten-minute window.
            if age is not None and 0 <= age < 600:
                ages.append(age)
                return 'ok','',cached
            if cancel.wait(max(0,3-(monotonic()-self.traderie_last_request))): return 'cancelled','중지됨',None
            self.traderie_last_request=monotonic()
            status,code,msg,payload=self.fetch_traderie(url)
            LOG.info('GET site=traderie route=%s params=%s status=%s http=%s',route,j(params),status,code)
            if status!='ok': return status,msg,None
            stamp=utc()
            try:
                parsed=parser(payload,stamp)
            except (ValueError,TypeError,KeyError,RecursionError) as exc:
                LOG.warning('traderie schema route=%s failure=%s',route,str(exc))
                return 'blocked','JSON 응답 형식 변경',None
            if cancel.is_set(): return 'cancelled','중지됨',None
            self.store.cache_put(key,stamp,parsed)
            return 'ok','',parsed

        def fail(status,msg):
            if status=='blocked':
                self.traderie_blocked=(code,msg)
                # Fail closed for the whole search, including any partial results from an earlier page.
                return SiteResult('limited',msg+fallback,code,read_count=read)
            if status=='cancelled': return SiteResult('unsupported','중지됨',code,read_count=read)
            return SiteResult('error',msg+fallback,code,read_count=read)

        if not rare_mode:
            item_id=tr.RUNE_IDS.get(term) if q.item.kind=='rune' else None
            if not item_id:
                progress('traderie','영문 품목 ID 확인')
                status,msg,data=get('items',{'search':q.item.en,'tags':'true'},lambda payload,_: {'id':tr.product(payload,q)})
                if status!='ok': return fail(status,msg)
                item_id=data['id']
                if not item_id: return SiteResult('unsupported','트레더리 품목 ID의 정확한 일치를 찾지 못했습니다'+fallback,code)

        if rare_mode:
            kinds=(['buy'] if q.side=='buy' else ['sell'])+(['completed'] if q.completed else [])
        else:
            kinds=[k for k in ('sell','buy') if q.side in ('both',k)]+(['completed'] if q.completed else [])
        auto_filter_labels = [f'{lbl} {val}+' for _, val, lbl in tr.rare_auto_filters(q.item)] if (rare_mode and not q.ignore_options) else []
        for kind in kinds:
            progress('traderie',f'트레더리 {rare_label or kind} 첫 페이지')
            lookup_query=replace(q,side='both' if kind=='completed' else q.side,unknown_season=True,unknown_mode=True)
            def parse(payload,stamp):
                parsed,n,tally=tr.listings(payload,lookup_query,item_id,kind,stamp,rare_label=rare_label,base_en=rare_base_en)
                return {'rows':[asdict(r) for r in parsed],'read':n,'tally':tally}
            params=tr.listing_query(q,item_id,kind,rare_mode=rare_mode)
            server_filtered |= any(k.endswith(('Min','Max')) for k in params)
            # These policies change local parsing but are not sent to the server.
            # Use one cached server page across policy changes by retaining unmarked rows;
            # apply the user's tighter policy below before exposing or recording the rows.
            status,msg,data=get('listings',params,parse)
            if status!='ok': return fail(status,msg)
            if rare_mode:
                c_names=[n for n in (rare_label, rare_base_en, rare_base_ko, q.item.en, q.item.ko) if n]
                candidates=[replace(Listing(**r),title=rare_label,names=c_names,kind=q.item.kind) for r in data['rows']]
            else:
                candidates=[replace(Listing(**r),title=q.item.en,names=[n for n in (q.item.en,q.item.ko) if n],kind=q.item.kind) for r in data['rows']]
            rows.extend(candidates); read+=data['read']
            stats[kind]=data['read'],data['tally']
        terms=self.dictionary.terms(q.item)
        if rare_mode:
            terms=[*[t for t in (rare_label, rare_base_en, rare_base_ko) if t], *terms]
        base_names=set()
        if q.strict_runeword_base and q.item.kind=='runeword':
            for base in q.item.base.split('/'):
                matches,_=self.dictionary.find(base.strip(),kind='base') if base.strip() else ([],None)
                if len(matches)==1: base_names.update(matches[0][1:3])
        excluded=Counter()
        visible=filter_rows(rows,q,terms,excluded=excluded,base_names=base_names)
        relaxed=0
        if not visible and rows and (q.strict_runeword_base or q.strict_ocr_traits or (q.filters and not q.ignore_options)):
            relaxed_q=replace(q, strict_runeword_base=False, strict_ocr_traits=False, ignore_options=True)
            relaxed=len(filter_rows(rows,relaxed_q,terms))
        adapter_excluded=Counter()
        for _,tally in stats.values():
            adapter_excluded.update({key:tally.get(key,0) for key in TRADERIE_ADAPTER_STAGES})
        summary=[f'{label} {counts[key]}행' for labels,counts in ((TRADERIE_ADAPTER_STAGES,adapter_excluded),(TRADERIE_LOCAL_STAGES,excluded))
                 for key,label in labels.items() if counts[key]]
        filter_summary='제외/한도: '+(' · '.join(summary) if summary else '0행')
        LOG.info('traderie filter item=%s input=%s adapter_excluded=%s local_excluded=%s shown=%s relaxed=%s strict_base=%s strict_ocr=%s',
                 item_id,read,j(dict(adapter_excluded)),j({k:excluded[k] for k in TRADERIE_LOCAL_STAGES}),len(visible),relaxed,q.strict_runeword_base,q.strict_ocr_traits)
        rows=visible
        shown=Counter('completed' if r.completed else r.side for r in rows)
        names={'sell':'판매','buy':'구매','completed':'완료글'}
        notes=[]
        if rare_mode:
            tag = rare_label + ((' · ' + ' · '.join(auto_filter_labels)) if auto_filter_labels else '')
            notes.append(f'{tag} (ID 1회 조회)')
        for kind,(n,tally) in stats.items():
            notes.append(f'{names[kind]} {n}행 검사 → {shown[kind]}행')
            LOG.info('traderie sample item=%s bucket=%s raw=%s shown=%s row_checks=%s',item_id,kind,n,shown[kind],j(tally))
        notes.append('첫 페이지 표본 · 완료글의 룬 표기는 체결가 아님')
        if ages: notes.append(f'캐시 포함 (최대 {int(max(ages)//60)}분 전)')
        if q.filters and not q.ignore_options: notes.append('확인된 옵션만 비교')
        if supplied>len(q.filters): notes.append(f'고정·미검증·범위 밖 수치 조건 {supplied-len(q.filters)}개 제외')
        if server_filtered: notes.append('서버에 전달한 변동 범위는 같은 페이지에서 완화되지 않음')
        if relaxed: notes.append(f'조건 완화 결과 {relaxed}건 있음 (같은 페이지·시장 조건 유지)')
        return SiteResult('ok' if rows else 'empty',' · '.join(notes),code,rows,read,result_count=len(rows),
                          cached_age=int(max(ages)) if ages else None,relaxed_count=relaxed,
                          excluded=dict(excluded),adapter_excluded=dict(adapter_excluded),filter_summary=filter_summary)

    def cube_fil_entry(self, item, settings, cancel, progress):
        """Resolve ChaosCube (fastItemListId, label) using 24h cached catalog."""
        if not self.fetch_cube_api:
            return None, ''
        fil_key = 'chaoscube:v1:fil'
        stamp, catalog = self.store.cache(fil_key)
        age = (datetime.now(timezone.utc) - datetime.fromisoformat(stamp)).total_seconds() if stamp else None
        if not (catalog and age is not None and 0 <= age < 86400):
            if cancel.wait(max(0, max(3, min(15, settings['site_gap'])) - (monotonic() - self.last_request))):
                return None, ''
            progress('chaoscube', '품목 카탈로그 확인')
            self.last_request = monotonic()
            status, code, msg, body = self.fetch_cube_api('/fast-item-list', None)
            LOG.info('GET site=chaoscube route=fast-item-list status=%s http=%s', status, code)
            if status != 'ok' or not isinstance(body, dict):
                if status == 'blocked':
                    self.blocked = (code, msg)
                return None, ''
            raw_list = (body.get('rval') or {}).get('data') if isinstance(body.get('rval'), dict) else None
            if not isinstance(raw_list, list):
                return None, ''
            catalog = [{
                'id': x.get('id'),
                'ko': x.get('ko') or '',
                'en': x.get('en') or '',
                'rarity': x.get('itemRarityType') or '',
                'aliases': [a.strip() for a in str(x.get('aliasesKo') or '').split(',') if a.strip()],
            } for x in raw_list if isinstance(x, dict) and isinstance(x.get('id'), int)]
            self.store.cache_put(fil_key, utc(), catalog)
        return resolve_cube_fil_entry(catalog, item)

    def cube_fil_id(self, item, settings, cancel, progress):
        return self.cube_fil_entry(item, settings, cancel, progress)[0]

    @staticmethod
    def _cube_market_combos(season, mode):
        supported = (('ladder', 'sc'), ('nonladder', 'sc'), ('ladder', 'hc'))
        combos = [(s, m) for s, m in supported if (season == 'all' or s == season) and (mode == 'all' or m == mode)]
        if not combos and season in CC_LADDERS and mode in CC_MODES:
            combos = [(season, mode)]
        return combos

    def cube_completed_history(self, item, season='all', mode='all', platform='pc', force=False, cancel=None, progress=lambda *_: None):
        """Fetch real completed trades from ChaosCube sorted by actual completion date (end_date DESC)."""
        cancel = cancel or Event()
        settings = self.store.settings()
        if self.blocked:
            return [], SiteResult('blocked', self.blocked[1] + ' 이 실행에서는 다시 요청하지 않습니다.', self.blocked[0])
        if not self.fetch_cube_api:
            return [], SiteResult('unsupported', '카오스큐브 API를 사용할 수 없습니다.')
        fid, fil_label = self.cube_fil_entry(item, settings, cancel, progress)
        if self.blocked:
            return [], SiteResult('blocked', self.blocked[1] + ' 이 실행에서는 다시 요청하지 않습니다.', self.blocked[0])
        if not fid:
            return [], SiteResult('empty', '카오스큐브 거래소 품목 목록에서 이 아이템을 찾지 못했습니다.')
        combos = self._cube_market_combos(season, mode)
        plat = CC_PLATFORMS.get(platform, 'PC')
        data = []; read = 0; ages = []; issues = []; last_code = None
        for s, m in combos:
            if cancel.is_set() or self.blocked:
                break
            payload = {
                'd2REXGameType': 'REIGN_OF_THE_WARLOCK',
                'd2REXPlatformType': plat,
                'd2REXServerLocation': 'ASIA',
                'd2REXLadderType': CC_LADDERS[s],
                'd2REXGameModeType': CC_MODES[m],
                'onSalesBasicStatus': 'TRADE_COMPLETED',
                'fastItemListId': fid,
                'pageable': {'page': 0, 'size': 30},
                'sortable': {'column': 'end_date', 'direction': 'DESC'},
            }
            cache_key = 'chaoscube:v4:completed:' + hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()[:20]
            c_stamp, cached = self.store.cache(cache_key)
            c_age = (datetime.now(timezone.utc) - datetime.fromisoformat(c_stamp)).total_seconds() if c_stamp else None
            if not force and c_age is not None and 0 <= c_age < settings['ttl'] * 60:
                ages.append(c_age)
                read += cached['read']
                data.extend(Listing(**row) for row in cached['items'])
                continue
            if cancel.wait(max(0, max(3, min(15, settings['site_gap'])) - (monotonic() - self.last_request))):
                break
            progress('chaoscube', f'{LABELS[s]} · {LABELS[m]} 거래완료 내역 불러오는 중…')
            self.last_request = monotonic()
            status, code, msg, body = self.fetch_cube_api('/add-item-conditions', payload)
            last_code = code
            LOG.info('POST site=chaoscube route=add-item-conditions-completed fid=%s %s/%s status=%s http=%s', fid, s, m, status, code)
            if status != 'ok':
                issues.append((status, msg))
                if status == 'blocked':
                    self.blocked = (code, msg)
                break
            now = utc()
            try:
                items, n = parse_cube_api_items(body, now, completed=True)
                read += n
                data.extend(items)
                self.store.cache_put(cache_key, now, {'read': n, 'items': [asdict(x) for x in items]})
            except (ValueError, TypeError, KeyError):
                issues.append(('error', '카오스큐브 거래완료 응답 형식이 변경되었습니다.'))
                break
        # Validate item kind/identity before persisting completed history, deduplicate, and sort newest first.
        terms = self.dictionary.terms(item)
        if fil_label and item.kind in ('rare', 'magic', 'charm', 'jewel', 'other'):
            terms = [fil_label, *terms]
        from model import Query as _Q
        validated = filter_rows(data, _Q(item, sites=['chaoscube'], side='sell', season=season, mode=mode, platform=platform, completed=True, ignore_options=True, limit=100), terms)
        seen = {}
        for r in validated:
            seen.setdefault(r.id, r)
        rows = sorted(seen.values(), key=lambda r: r.posted or '', reverse=True)
        if rows:
            self.store.record_completed(item, rows)
        notes = [f'카오스큐브 실제 거래완료 {len(rows)}건 조회' + (f' · {fil_label}' if fil_label else '') + ' (PC · 아시아)']
        if ages:
            notes.append(f'캐시 포함 ({int(max(ages)//60)}분 전)')
        if issues:
            notes.append(issues[-1][1])
        return rows, SiteResult(issues[-1][0] if issues and not rows else ('ok' if rows else 'empty'), ' · '.join(notes), last_code, rows, read, len(rows), cached_age=int(max(ages)) if ages else None)

    def cube_api_search(self,q,settings,force,cancel,progress):
        """Item-specific ChaosCube exchange search via public /fast-item-list + /add-item-conditions."""
        if not self.fetch_cube_api or q.side=='buy':
            return None
        fid, fil_label = self.cube_fil_entry(q.item, settings, cancel, progress)
        if self.blocked:
            return SiteResult('blocked', self.blocked[1] + ' 이 실행에서는 다시 요청하지 않습니다.', self.blocked[0])
        if not fid:
            return None
        combos = self._cube_market_combos(q.season, q.mode)
        plat = CC_PLATFORMS.get(q.platform, 'PC')
        statuses = [('IN_PROGRESS_SALE', False)] + ([('TRADE_COMPLETED', True)] if q.completed else [])
        data = []; read = 0; ages = []; issues = []; last_code = None; stop_all = False
        for s, m in combos:
            if stop_all or cancel.is_set() or self.blocked:
                break
            for st_code, is_comp in statuses:
                if cancel.is_set() or self.blocked:
                    stop_all = True
                    break
                payload = {
                    'd2REXGameType': 'REIGN_OF_THE_WARLOCK',
                    'd2REXPlatformType': plat,
                    'd2REXServerLocation': 'ASIA',
                    'd2REXLadderType': CC_LADDERS[s],
                    'd2REXGameModeType': CC_MODES[m],
                    'onSalesBasicStatus': st_code,
                    'fastItemListId': fid,
                    'pageable': {'page': 0, 'size': 30},
                    'sortable': {'column': 'end_date' if is_comp else 'create_date', 'direction': 'DESC'},
                }
                cache_key = 'chaoscube:v3:api:' + hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()[:20]
                c_stamp, cached = self.store.cache(cache_key)
                c_age = (datetime.now(timezone.utc) - datetime.fromisoformat(c_stamp)).total_seconds() if c_stamp else None
                if not force and c_age is not None and 0 <= c_age < settings['ttl'] * 60:
                    ages.append(c_age)
                    read += cached['read']
                    data.extend(Listing(**row) for row in cached['items'])
                    continue
                if cancel.wait(max(0, max(3, min(15, settings['site_gap'])) - (monotonic() - self.last_request))):
                    stop_all = True
                    break
                label = f'{LABELS[s]} · {LABELS[m]}' + (' 완료글' if is_comp else ' 판매')
                progress('chaoscube', f'{label} 검색 중…')
                self.last_request = monotonic()
                status, code, msg, body = self.fetch_cube_api('/add-item-conditions', payload)
                last_code = code
                LOG.info('POST site=chaoscube route=add-item-conditions fid=%s %s/%s/%s status=%s http=%s', fid, s, m, st_code, status, code)
                if status != 'ok':
                    issues.append((status, msg))
                    if status == 'blocked':
                        self.blocked = (code, msg)
                    stop_all = True
                    break
                now = utc()
                try:
                    items, n = parse_cube_api_items(body, now, completed=is_comp)
                    read += n
                    data.extend(items)
                    self.store.cache_put(cache_key, now, {'read': n, 'items': [asdict(x) for x in items]})
                except (ValueError, TypeError, KeyError):
                    issues.append(('error', '카오스큐브 거래소 응답 형식이 변경되었습니다.'))
                    stop_all = True
                    break
        notes = [f'거래소 매물 {read}건 확인' + (f' · {fil_label}' if fil_label and q.item.kind in ('rare', 'magic', 'charm', 'jewel', 'other') else '') + ' (PC · 아시아)']
        if q.completed:
            notes.append('완료글 포함')
        if ages:
            notes.append(f'캐시 포함 (최대 {int(max(ages)//60)}분 전)')
        if cancel.is_set():
            notes.append('중지됨')
        if issues:
            notes.append(issues[-1][1])
        supported = {'ladder': True, 'mode': True, 'platform': True, 'side': False, 'history': q.completed, 'numeric_search': True}
        res = SiteResult(issues[-1][0] if issues and not data else 'ok', ' · '.join(notes), last_code, data, read,
                         supports_observed=supported, cached_age=int(max(ages)) if ages else None)
        if fil_label and q.item.kind in ('rare', 'magic', 'charm', 'jewel', 'other'):
            res.matched_category = fil_label
        return res

    def cube(self,q,settings,force,cancel,progress):
        if self.blocked:
            return SiteResult('blocked',self.blocked[1]+' 이 실행에서는 다시 요청하지 않습니다.',self.blocked[0])
        api_res = self.cube_api_search(q, settings, force, cancel, progress)
        if api_res is not None:
            return api_res
        if self.blocked:
            return SiteResult('blocked',self.blocked[1]+' 이 실행에서는 다시 요청하지 않습니다.',self.blocked[0])
        routes=ChaosCube.routes(q)
        board_url=ChaosCube.board_route(q)
        if not routes and not board_url:
            return SiteResult('unsupported','자동 조회 불가: 이 구매/모드/플랫폼 조건은 브라우저에서 확인해 주세요.',supports_observed={})
        data=[]; read=0; ages=[]; issues=[]; last_code=None
        term=q.item.ko or q.item.en
        if board_url: routes.append((None,None,'board-'+hashlib.sha256(term.encode()).hexdigest()[:16],board_url))
        exchange_read=board_read=0
        for s,m,key,url in routes:
            if cancel.is_set(): break
            cache_key='chaoscube:v1:'+key
            stamp,cached=self.store.cache(cache_key)
            age=(datetime.now(timezone.utc)-datetime.fromisoformat(stamp)).total_seconds() if stamp else None
            valid_cache=not force and age is not None and 0<=age<settings['ttl']*60
            if valid_cache:
                ages.append(age); n=cached['read']; read+=n
                if s:exchange_read+=n
                else:board_read+=n
                data.extend(Listing(**x) for x in cached['items']); continue
            if cancel.wait(max(0,max(3,min(15,settings['site_gap']))-(monotonic()-self.last_request))): break
            progress('chaoscube',f'{LABELS[s]} · {LABELS[m]} 첫 페이지' if s else '통합 게시글 검색 첫 페이지')
            self.last_request=monotonic()
            status,code,msg,body=self.fetch(url); last_code=code
            LOG.info('GET site=chaoscube route=%s status=%s http=%s',key,status,code)
            if status!='ok':
                issues.append((status,msg))
                if status=='blocked': self.blocked=(code,msg)
                break  # don't continue through alternate paths after a block or outage
            stamp=utc()
            try:
                items,n=parse_exchange(body,(s,m),stamp) if s else parse_board(body,term,stamp)
                read+=n; data.extend(items)
                if s:exchange_read+=n
                else:board_read+=n
                self.store.cache_put(cache_key,stamp,{'read':n,'items':[asdict(x) for x in items]})
            except (ValueError,TypeError,KeyError,IndexError,StopIteration,AttributeError,RecursionError):
                # Raw HTML may contain account or third-party details. Retain checksum, not body.
                digest=hashlib.sha256(body.encode('utf-8')).hexdigest()
                LOG.warning('parse_error route=%s body_sha256=%s',key,digest)
                issues.append(('error','카오스큐브 결과를 읽는 중 문제가 생겼습니다. 사이트 구조가 바뀌었을 수 있습니다.'))
                break
        notes=[f'공개 거래소 {exchange_read}행 / 통합 게시글 {board_read}행 검사 · 전체 시장 건수 아님', '게시판은 방향이 명시된 거래글만 · 기기 미표기 · 완료가 미확인']
        if routes and any(s for s,_,_,_ in routes):notes.append('거래소: PC/아시아/DLC 프리셋')
        if q.season in ('all','nonladder') and q.mode in ('all','hc'): notes.append('비래더 하드 거래소 미확인')
        if ages: notes.append(f'캐시 포함 (최대 {int(max(ages)//60)}분 전)')
        if cancel.is_set(): notes.append('중지됨')
        if issues: notes.append(issues[-1][1])
        supported={'ladder':bool(read),'mode':bool(read),'platform':bool(exchange_read),'side':bool(board_read),'history':False,'numeric_search':False}
        return SiteResult(issues[-1][0] if issues else 'ok',' · '.join(notes),last_code, data,read,supports_observed=supported,cached_age=int(max(ages)) if ages else None)
