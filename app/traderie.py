"""Anonymous, non-retrying Traderie JSON transport and conservative row parsing."""
from collections import Counter
from datetime import datetime
import json
import re
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

from model import Listing, compact, item_rolls, normalized, number, option_key

API = 'https://traderie.com/api/diablo2resurrected'
WEB = 'https://traderie.com/diablo2resurrected'
TERMS_NOTICE = ('트레더리 이용약관 §4는 자동 접근을 금지합니다. 비로그인·1회 조회도 예외가 확인되지 않았으며 '
                '접근 제한·계정 제재 가능성이 있습니다. 기본값은 꺼짐입니다. 운영자 허가를 확인한 경우에만 켜세요.')
PLATFORMS = {'pc':'PC', 'ps':'PlayStation', 'xbox':'Xbox', 'switch':'Switch'}
MODES = {'sc':'softcore', 'hc':'hardcore'}
SEASONS = {'ladder':'true', 'nonladder':'false'}
# Known stable product links; other exact English OCR names use /items once.
RUNE_IDS = {'vex rune':'3806138905', 'ber rune':'4149485449'}
# Pre-observed Traderie product IDs for rare/magic/charm/jewel bases (zero /items lookup required).
BASE_ITEM_IDS = {
    'circlet': ('3694218278', 'Circlet', '써클릿'),
    'coronet': ('2387623923', 'Coronet', '코로니트'),
    'tiara': ('3211735138', 'Tiara', '티아라'),
    'diadem': ('3321654555', 'Diadem', '다이어뎀'),
    'ring': ('2390453209', 'Ring', '반지'),
    'amulet': ('3209126938', 'Amulet', '목걸이'),
    'jewel': ('2732223103', 'Jewel', '주얼'),
    'small charm': ('3551993524', 'Small Charm', '작은 부적'),
    'large charm': ('4152254204', 'Large Charm', '큰 부적'),
    'grand charm': ('3779798752', 'Grand Charm', '거대 부적'),
    'vampirebone gloves': ('2449277359', 'Vampirebone Gloves', '뱀파이어본 글러브'),
    'bramble mitts': ('2561156979', 'Bramble Mitts', '브램블 미트'),
    'vambraces': ('2476237053', 'Vambraces', '뱀브레이스'),
    'heavy gloves': ('2979417182', 'Heavy Gloves', '헤비 글러브'),
    'sharkskin gloves': ('3788911467', 'Sharkskin Gloves', '샤크스킨 글러브'),
    'battle boots': ('2261665814', 'Battle Boots', '배틀 부츠'),
    'war boots': ('2540856717', 'War Boots', '워 부츠'),
    'greaves': ('3861259142', 'Greaves', '그리브'),
    'sharkskin boots': ('2401005965', 'Sharkskin Boots', '샤크스킨 부츠'),
    'scarabshell boots': ('4271711051', 'Scarabshell Boots', '스캐럽셸 부츠'),
    'boneweave boots': ('4104607493', 'Boneweave Boots', '본위브 부츠'),
    'myrmidon greaves': ('3733995911', 'Myrmidon Greaves', '미르미돈 그리브'),
    'mithril coil': ('3876261082', 'Mithril Coil', '미스릴 코일'),
    'vampirefang belt': ('2276489102', 'Vampirefang Belt', '뱀파이어팽 벨트'),
    'spiderweb sash': ('2230482163', 'Spiderweb Sash', '스파이더웹 새시'),
    'troll belt': ('2719575971', 'Troll Belt', '트롤 벨트'),
    'sharkskin belt': ('3830210499', 'Sharkskin Belt', '샤크스킨 벨트'),
    'mesh belt': ('3079417748', 'Mesh Belt', '메쉬 벨트'),
    'monarch': ('4283849324', 'Monarch', '모너크'),
    'sacred targe': ('2588089657', 'Sacred Targe', '세이크리드 타아지'),
    'vortex shield': ('4123538204', 'Vortex Shield', '볼텍스 실드'),
    'greater talons': ('2321091478', 'Greater Talons', '그레이터 탤런'),
    'runic talons': ('3764026520', 'Runic Talons', '루닉 탤런'),
    'suwayyah': ('4008931257', 'Suwayyah', '수웨이야'),
    'scissors suwayyah': ('2932415713', 'Scissors Suwayyah', '시저스 수웨이야'),
    'matriarchal javelin': ('3493754760', 'Matriarchal Javelin', '메이트리어컬 재벌린'),
    'maiden javelin': ('4222965581', 'Maiden Javelin', '메이든 재벌린'),
    'ceremonial javelin': ('2685543227', 'Ceremonial Javelin', '세러모니얼 재벌린'),
    'dimensional shard': ('2888252956', 'Dimensional Shard', '디멘셔널 샤드'),
    'eldritch orb': ('3624747257', 'Eldritch Orb', '엘드리치 오브'),
    'swirling crystal': ('3047577048', 'Swirling Crystal', '스월링 크리스탈'),
    'antlers': ('3300786413', 'Antlers', '앤틀러'),
    'hawk helm': ('4231599786', 'Hawk Helm', '호크 헬름'),
    'alpha helm': ('2666810562', 'Alpha Helm', '알파 헬름'),
    'blood spirit': ('3423886577', 'Blood Spirit', '블러드 스피리트'),
    'dream spirit': ('3891930545', 'Dream Spirit', '드림 스피리트'),
    'slayer guard': ('3695009781', 'Slayer Guard', '슬레이어 가드'),
    'conqueror crown': ('2208893212', 'Conqueror Crown', '컨커러 크라운'),
    'fury visor': ('3820359403', 'Fury Visor', '퓨리 바이저'),
}
BASE_KO_ALIASES = {compact(ko): en_key for en_key, (_, _, ko) in BASE_ITEM_IDS.items()}
BASE_KO_ALIASES.update({
    '쥬얼': 'jewel', '스몰참': 'small charm', '라지참': 'large charm', '그랜드참': 'grand charm',
    '거대부적': 'grand charm', '작은부적': 'small charm', '큰부적': 'large charm',
    '세이크리드타지': 'sacred targe', '볼텍스쉴드': 'vortex shield',
    '그레이터탈론': 'greater talons', '루닉탈론': 'runic talons',
})
PRODUCT_ID = re.compile(r'[0-9]{1,20}', re.ASCII)
ROW_ID = re.compile(r'[A-Za-z0-9_-]{1,80}', re.ASCII)
BASE_PROP = re.compile(r'base item \([^()]+\)(?: [1-6])?')
BASE_RARITIES = {'normal','superior','low quality','inferior','cracked','damaged','crude','base'}
OTHER_RARITIES = {'magic','rare','set','unique','crafted','runeword','rune word'}
SOCKET_PROPS = ('socketed ({{value}})','sockets','socketed')
MAX_BYTES = 2_000_000
# Observed numeric property_id; do not guess IDs from the D2R tables.
ROLL_PROPERTIES = {'bonus_def': (399, '+{{value}} defense'),
                   'gf': (460, '{{value}}% extra gold from monsters'),
                   'mf': (461, '{{value}}% better chance of getting magic items'),
                   'item_reducedprices': (764, 'reduces all vendor prices {{value}}%')}
# Observed Traderie numeric property_id -> (canonical key, lowercased template name).
AFFIX_PROPERTIES = {
    399: ('bonus_def', '+{{value}} defense'),
    400: ('mana', '+{{value}} to mana'),
    401: ('poison_res', 'poison resist +{{value}}%'),
    402: ('sockets', 'socketed ({{value}})'),
    403: ('class_skills_bar', '+{{value}} to barbarian skill levels'),
    404: ('skill_bar_combat', '+{{value}} to combat skills (barbarian only)'),
    406: ('skill_bar_warcries', '+{{value}} to warcries (barbarian only)'),
    408: ('skill_asn_trap', '+{{value}} to traps (assassin only)'),
    409: ('skill_asn_shadow', '+{{value}} to shadow disciplines (assassin only)'),
    410: ('skill_asn_ma', '+{{value}} to martial arts (assassin only)'),
    413: ('flat_dr', 'damage reduced by {{value}}'),
    414: ('magic_damage_reduction', 'magic damage reduced by {{value}}'),
    416: ('min_dmg', '+{{value}} to minimum damage'),
    418: ('life', '+{{value}} to life'),
    421: ('energy', '+{{value}} to energy'),
    423: ('ar', '+{{value}} to attack rating'),
    425: ('edef', '+{{value}}% enhanced defense'),
    426: ('cold_res', 'cold resist +{{value}}%'),
    427: ('fire_res', 'fire resist +{{value}}%'),
    428: ('light_res', 'lightning resist +{{value}}%'),
    429: ('dex', '+{{value}} to dexterity'),
    430: ('fhr', '+{{value}}% faster hit recovery'),
    437: ('str', '+{{value}} to strength'),
    441: ('@res', '+{{value}} to all resistances'),
    442: ('class_skills_pal', '+{{value}} to paladin skill levels'),
    443: ('skill_pal_combat', '+{{value}} to combat skills (paladin only)'),
    444: ('skill_pal_off', '+{{value}} to offensive auras (paladin only)'),
    445: ('skill_pal_def', '+{{value}} to defensive auras (paladin only)'),
    448: ('max_dmg', '+{{value}} to maximum damage'),
    453: ('class_skills_ama', '+{{value}} to amazon skill levels'),
    454: ('skill_ama_bow', '+{{value}} to bow and crossbow skills (amazon only)'),
    455: ('skill_ama_pass', '+{{value}} to passive and magic skills (amazon only)'),
    456: ('skill_ama_jav', '+{{value}} to javelin and spear skills (amazon only)'),
    457: ('ias', '+{{value}}% increased attack speed'),
    460: ('gf', '{{value}}% extra gold from monsters'),
    461: ('mf', '{{value}}% better chance of getting magic items'),
    462: ('lifedrainmindam', '{{value}}% life stolen per hit'),
    463: ('manadrainmindam', '{{value}}% mana stolen per hit'),
    480: ('frw', '+{{value}}% faster run/walk'),
    485: ('skill_dru_sum', '+{{value}} to summoning skills (druid only)'),
    486: ('skill_dru_shape', '+{{value}} to shape shifting skills (druid only)'),
    487: ('skill_dru_elem', '+{{value}} to elemental skills (druid only)'),
    488: ('class_skills_dru', '+{{value}} to druid skill levels'),
    498: ('class_skills_nec', '+{{value}} to necromancer skill levels'),
    499: ('skill_nec_curse', '+{{value}} to curses (necromancer only)'),
    500: ('skill_nec_pb', '+{{value}} to poison and bone skills (necromancer only)'),
    501: ('skill_nec_sum', '+{{value}} to summoning skills (necromancer only)'),
    510: ('ed', '+{{value}}% enhanced damage'),
    511: ('mana_kill', '+{{value}} to mana after each kill'),
    514: ('class_skills_sor', '+{{value}} to sorceress skill levels'),
    515: ('skill_sor_fire', '+{{value}} to fire skills (sorceress only)'),
    516: ('skill_sor_ltng', '+{{value}} to lightning skills (sorceress only)'),
    517: ('skill_sor_cold', '+{{value}} to cold skills (sorceress only)'),
    519: ('class_skills_asn', '+{{value}} to assassin skill levels'),
    520: ('fcr', '+{{value}}% faster cast rate'),
    1546: ('skill_warlock_demon', '+{{value}} to demon skills (warlock only)'),
    1547: ('skill_warlock_eldritch', '+{{value}} to eldritch skills (warlock only)'),
    1548: ('skill_warlock_chaos', '+{{value}} to chaos skills (warlock only)'),
    1862: ('class_skills_warlock', '+{{value}} to warlock skills'),
}
PROP_NAME_TO_KEY = {tmpl: key for key, tmpl in AFFIX_PROPERTIES.values()}
KEY_TO_PROP_ID = {
    'fcr': 520, 'ias': 457, 'frw': 480, 'fhr': 430, 'ed': 510, '@res': 441,
    'mf': 461, 'gf': 460, 'life': 418, 'str': 437, 'dex': 429, 'mana': 400,
    'sockets': 402, 'edef': 425, 'bonus_def': 399, 'ar': 423,
    'max_dmg': 448, 'min_dmg': 416,
    'fire_res': 427, 'cold_res': 426, 'light_res': 428, 'poison_res': 401,
    'lifedrainmindam': 462, 'manadrainmindam': 463, 'flat_dr': 413,
    'magic_damage_reduction': 414, 'mana_kill': 511, 'energy': 421,
}
SKILL_TREE_PROP_RULES = (
    (1547, '기괴 기술', ('기괴', 'eldritch')),
    (1546, '악마 기술', ('악마기술', 'demonskills')),
    (1548, '혼돈 기술', ('혼돈', 'chaos')),
    (1862, '악마술사 스킬', ('악마술사', 'warlock')),
    (515, '화염 기술', ('화염기술', 'fireskills')),
    (516, '번개 기술', ('번개기술', 'lightningskills')),
    (517, '냉기 기술', ('냉기기술', 'coldskills')),
    (514, '원소술사 스킬', ('원소술사', '소서리스', 'sorceress')),
    (443, '성기사 전투', ('전투기술성기사', 'combatskillspaladin')),
    (444, '공격 오라', ('공격오라', 'offensiveauras')),
    (445, '방어 오라', ('방어오라', 'defensiveauras')),
    (442, '성기사 스킬', ('성기사', '팔라딘', 'paladin')),
    (454, '활과 쇠뇌', ('활과쇠뇌', 'bowandcrossbow')),
    (455, '지속효과', ('지속효과', 'passiveandmagic')),
    (456, '창과 투창', ('창과투창', 'javelinandspear')),
    (453, '아마존 스킬', ('아마존', 'amazon')),
    (408, '덫 기술', ('덫기술', '덫암살자', 'traps')),
    (409, '그림자 단련', ('그림자단련', 'shadowdisciplines')),
    (410, '무술', ('무술', 'martialarts')),
    (519, '암살자 스킬', ('암살자', '어쌔신', 'assassin')),
    (499, '저주', ('저주', 'curses')),
    (500, '독과 뼈', ('독과뼈', 'poisonandbone')),
    (501, '강령 소환', ('소환기술강령', 'summoningskillsnecromancer')),
    (498, '강령술사 스킬', ('강령술사', '네크로맨서', 'necromancer')),
    (404, '야만 전투', ('전투기술야만', 'combatskillsbarbarian')),
    (406, '함성', ('함성기술', '함성야만', '함성바바', 'warcries')),
    (403, '야만용사 스킬', ('야만용사', '바바리안', 'barbarian')),
    (485, '드루 소환', ('소환기술드루', 'summoningskillsdruid')),
    (486, '변신 기술', ('변신기술', 'shapeshifting')),
    (487, '원소 기술', ('원소기술', 'elemental')),
    (488, '드루이드 스킬', ('드루이드', 'druid')),
)
RARE_PRIORITY_KEYS = (
    ('fcr', '패캐'), ('ias', '공속'), ('frw', '달려'), ('fhr', '패힛'),
    ('ed', '증뎀'), ('@res', '올레'), ('mf', '매찬'), ('life', '생명'),
    ('str', '힘'), ('dex', '민첩'),
)


def resolve_base_target(item):
    """Resolve pre-stored Traderie (item_id, en, ko) for rare/magic/charm/jewel items without /items lookup."""
    if item.kind not in ('rare', 'magic', 'charm', 'jewel', 'other'):
        return None
    candidates = []
    if item.base:
        for part in item.base.split('/'):
            s = part.strip()
            if s:
                candidates.append(s)
    for s in (item.en, item.ko):
        if s and s.strip():
            candidates.append(s.strip())
    if item.kind == 'jewel':
        candidates.append('Jewel')
    for cand in candidates:
        low = normalized(cand)
        if low in BASE_ITEM_IDS:
            return BASE_ITEM_IDS[low]
        comp = compact(cand)
        if comp in BASE_KO_ALIASES:
            return BASE_ITEM_IDS[BASE_KO_ALIASES[comp]]
        for alias, en_key in BASE_KO_ALIASES.items():
            if len(alias) >= 2 and alias in comp:
                return BASE_ITEM_IDS[en_key]
    return None


def rare_auto_filters(item):
    """Pick up to 2 highest-impact Traderie property_id filters for rare/magic/charm/jewel single-shot lookup."""
    if item.kind not in ('rare', 'magic', 'charm', 'jewel', 'other'):
        return []
    skill_pick = None
    stat_vals = {}
    raw_c = compact(item.raw or '')
    for row in (item.options or ()):
        if len(row) < 2:
            continue
        label, raw_v = str(row[0]), row[1]
        val = number(raw_v)
        if val is None or val <= 0 or '캐릭터 레벨에 비례' in label or 'Based on Character Level' in label:
            continue
        c = compact(label)
        c_nonum = re.sub(r'[+\-−]?\d+', '', c)
        excl = ('전투의함성', 'battlecry', '전투지시', 'battleorders', '전투명령', 'battlecommand')
        if skill_pick is None and not any(ex in c_nonum for ex in excl) and (
            ('기술' in c_nonum or 'skill' in label.casefold() or '오라' in c_nonum or '함성' in c_nonum or '저주' in c_nonum or '무술' in c_nonum)
            and not c_nonum.startswith('모든기술')
        ):
            blob = c_nonum
            for pid, short_lbl, needles in SKILL_TREE_PROP_RULES:
                if any(n in blob for n in needles):
                    skill_pick = (pid, int(val), short_lbl)
                    break
            if skill_pick is None and raw_c:
                raw_nonum = re.sub(r'[+\-−]?\d+', '', raw_c)
                for pid, short_lbl, needles in SKILL_TREE_PROP_RULES:
                    if any(n in raw_nonum for n in needles):
                        skill_pick = (pid, int(val), short_lbl)
                        break
        k = option_key(label)
        if k in KEY_TO_PROP_ID and k not in stat_vals:
            stat_vals[k] = int(val)
    picked = []
    if skill_pick is not None:
        picked.append(skill_pick)
    for k, short_lbl in RARE_PRIORITY_KEYS:
        if k in stat_vals:
            picked.append((KEY_TO_PROP_ID[k], stat_vals[k], short_lbl))
            break
    return picked[:2]


def product_browser_url(q):
    """Build direct Traderie product page URL with pre-applied filters for rare/magic/charm/jewel items."""
    target = resolve_base_target(q.item)
    if not target:
        return None
    item_id, base_en, base_ko = target
    params = {}
    if q.item.kind in ('rare', 'magic'):
        params['prop_Rarity'] = q.item.kind
    filter_labels = []
    if not q.ignore_options:
        user_pids = {KEY_TO_PROP_ID[key] for key, lo, hi in q.filters if key in KEY_TO_PROP_ID and (lo is not None or hi is not None)}
        for pid, val, lbl in rare_auto_filters(q.item):
            if pid in user_pids:
                continue
            params[f'prop_{pid}Min'] = val
            filter_labels.append(f'{lbl} {val}+')
        for key, lo, hi in q.filters:
            pid = KEY_TO_PROP_ID.get(key)
            if pid:
                if lo is not None:
                    params[f'prop_{pid}Min'] = int(lo)
                if hi is not None:
                    params[f'prop_{pid}Max'] = int(hi)
    for key, value, values in (('Ladder', q.season, SEASONS), ('Mode', q.mode, MODES), ('Platform', q.platform, PLATFORMS)):
        if value in values:
            params['prop_' + key] = values[value]
    if q.side == 'buy':
        params['buying'] = 'true'
    prefix = '레어 ' if q.item.kind == 'rare' else ('매직 ' if q.item.kind == 'magic' else '')
    url = WEB + '/product/' + item_id + (('?' + urlencode(params)) if params else '')
    return url, f'{prefix}{base_ko}', filter_labels


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def get_json(url):
    req = Request(url, headers={'User-Agent':'D2RTradeScan/1.0 (local personal use)',
                                'Accept':'application/json'}, method='GET')
    try:
        with build_opener(ProxyHandler({}), NoRedirect()).open(req, timeout=9) as response:
            status = response.status
            if response.headers.get('cf-mitigated') or response.headers.get_content_type() != 'application/json':
                return 'blocked', status, '챌린지 또는 JSON 응답 형식 변경', None
            data = response.read(MAX_BYTES + 1)
            if status != 200 or len(data) > MAX_BYTES:
                return 'blocked', status, '예상하지 못한 응답 상태 또는 크기', None
            try:
                return 'ok', status, '', json.loads(data)
            except (ValueError, RecursionError):
                return 'blocked', status, 'JSON 응답 형식 변경', None
    except HTTPError as exc:
        status = exc.code
        challenge = bool(exc.headers and exc.headers.get('cf-mitigated'))
        exc.close()
        if status in (401,403,429) or 300 <= status < 400 or challenge:
            return 'blocked', status, '챌린지 또는 서버 접근 제한', None
        return 'error', status, '서버 오류', None
    except (URLError, OSError):
        return 'error', None, '연결 또는 TLS 오류', None


def api_url(route, params):
    return API + '/' + route + '?' + urlencode(params)


def listing_query(q, item_id, kind, *, rare_mode=False):
    params = {'item':item_id, 'itemTags':'true', 'page':0, 'auction':'false'}
    if kind == 'completed':
        params['completed'] = 'true'
    else:
        params['selling'] = 'true' if kind == 'sell' else 'false'
    for key, value, values in (('Ladder',q.season,SEASONS), ('Mode',q.mode,MODES), ('Platform',q.platform,PLATFORMS)):
        if value in values:
            params['prop_'+key] = values[value]
    if rare_mode:
        if q.item.kind in ('rare', 'magic'):
            params['prop_Rarity'] = q.item.kind
        if not q.ignore_options:
            user_pids = {KEY_TO_PROP_ID[key] for key, lo, hi in q.filters if key in KEY_TO_PROP_ID and (lo is not None or hi is not None)}
            for pid, val, _ in rare_auto_filters(q.item):
                if pid in user_pids:
                    continue
                params[f'prop_{pid}Min'] = int(val)
            for key, lo, hi in q.filters:
                pid = KEY_TO_PROP_ID.get(key)
                if pid:
                    if lo is not None: params[f'prop_{pid}Min'] = int(lo)
                    if hi is not None: params[f'prop_{pid}Max'] = int(hi)
    else:
        for key,lo,hi in roll_filters(q) if item_rolls(q.item) is not None else ():
            if key in ROLL_PROPERTIES:
                prop_id,_ = ROLL_PROPERTIES[key]
                if lo is not None: params[f'prop_{prop_id}Min'] = int(lo)
                if hi is not None: params[f'prop_{prop_id}Max'] = int(hi)
    return params


def roll_filters(q):
    if q.ignore_options:
        return []
    rolls=item_rolls(q.item)
    if rolls is None:
        return list(q.filters)
    result=[]
    for key,lo,hi in q.filters:
        if key not in rolls or (lo is None and hi is None):
            continue
        spec=rolls[key]
        if any(number(v) is None or not number(v).is_integer() or not spec.low<=number(v)<=spec.high for v in (lo,hi) if v is not None):
            continue
        lo,hi=(number(v) if v is not None else None for v in (lo,hi))
        if lo is not None and hi is not None and lo>hi:
            continue
        result.append((key,lo,hi))
    return result


def stat_label(template):
    return normalized(re.sub(r'%(?:\+)?[di]', '{{value}}',template.replace('%%','%')))


def identifier(value, pattern):
    s = str(value) if type(value) in (str,int) else ''
    return s if pattern.fullmatch(s) else None


def objects(payload, key):
    data = payload.get(key) if isinstance(payload,dict) else None
    if not isinstance(data,list) or len(data) > 100 or any(not isinstance(r,dict) for r in data):
        raise ValueError('unexpected '+key+' collection')
    return data


def product(payload, q):
    wanted = {normalized(q.item.en)}
    if q.item.kind == 'rune' and not normalized(q.item.en).endswith(' rune'):
        wanted.add(normalized(q.item.en)+' rune')
    ids = set()
    for row in objects(payload, 'items'):
        item_id = identifier(row.get('id'),PRODUCT_ID)
        if not item_id or not isinstance(row.get('name'),str):
            raise ValueError('unexpected item shape')
        if normalized(row['name']) in wanted:
            ids.add(item_id)
    return next(iter(ids)) if len(ids) == 1 else None


def props_from(raw):
    if raw is None:
        return {}
    if not isinstance(raw,list) or any(not isinstance(p,dict) or not isinstance(p.get('name'),str) for p in raw):
        raise ValueError('unexpected properties shape')
    props = {}
    for p in raw:
        name = p['name'].casefold()
        value = {'bool':p.get('bool'), 'number':p.get('number')}.get(p.get('type'), p.get('string')) if isinstance(p.get('type'),str) else None
        if name in props and value != props[name] and name in ('platform','ladder','mode','game version'):
            raise ValueError('conflicting market properties')
        props[name] = value
    return props


def shown_price(raw):
    if raw is None or raw == []:
        return ''
    if not isinstance(raw,list) or len(raw) > 50:
        raise ValueError('unexpected price collection')
    groups = {}
    for p in raw:
        if not isinstance(p,dict):
            raise ValueError('unexpected price shape')
        name, count, group = p.get('name'), p.get('quantity'), p.get('group',0)
        if not isinstance(name,str) or not name.strip() or len(name)>140 or type(group) is not int:
            raise ValueError('unexpected price component')
        qty = str(count) if type(count) in (int,float,str) else ''
        if count is not None and not re.fullmatch(r'[0-9]{1,12}(?:\.[0-9]{1,8})?',qty):
            raise ValueError('unexpected price quantity')
        groups.setdefault(group,[]).append(name if qty in ('','1') else f'{qty}× {name}')
    return ' OR '.join(' + '.join(groups[g]) for g in sorted(groups))


def timestamp(value):
    if not isinstance(value,str) or len(value)>40:
        return ''
    try:
        dt = datetime.fromisoformat(value)
        return dt.isoformat(timespec='seconds') if dt.tzinfo else ''
    except ValueError:
        return ''


def row_product(raw):
    ids = [raw[k] for k in ('item_id','itemID','item') if raw.get(k) is not None]
    values = {identifier(v.get('id') if isinstance(v,dict) else v,PRODUCT_ID) for v in ids}
    if len(values) != 1 or None in values:
        raise ValueError('unconfirmed item ID field')
    return values.pop()


def equipment_properties(props, kind):
    bases = {v.strip() for k,v in props.items() if BASE_PROP.fullmatch(k)
             and isinstance(v,str) and 0 < len(v.strip()) <= 100 and v.isprintable()}
    base = next(iter(bases)) if len(bases)==1 and kind=='runeword' else ''
    rarity = props.get('base item rarity' if kind=='runeword' else 'rarity')
    rarity = normalized(rarity) if isinstance(rarity,str) else ''
    rarity = 'runeword' if rarity=='rune word' else rarity
    if rarity not in BASE_RARITIES | OTHER_RARITIES:
        rarity = ''
    sockets = {int(v) for k in SOCKET_PROPS if type(v := props.get(k)) in (int,float) and v in range(7)}
    traits = {}
    if len(sockets)==1:
        traits['sockets'] = sockets.pop()
    if type(props.get('ethereal')) is bool:
        traits['ethereal'] = int(props['ethereal'])
    superior = props.get('superior')
    by_rarity = int(rarity=='superior') if rarity in BASE_RARITIES-{'base'} else None
    if type(superior) is bool:
        if by_rarity is None or by_rarity==int(superior): traits['superior'] = int(superior)
    elif by_rarity is not None:
        traits['superior'] = by_rarity
    return base, rarity, traits


def listings(payload, q, item_id, kind, observed, *, rare_label='', base_en=''):
    batch = objects(payload, 'listings')
    rows, tally = [], Counter()
    specs=item_rolls(q.item) or {}
    roll_labels = {key: stat_label(s.en) for key,s in specs.items()}
    roll_labels.update({key:label for key,(_,label) in ROLL_PROPERTIES.items()})
    for raw in batch:
        rid = identifier(raw.get('id'),ROW_ID)
        selling = raw.get('selling')
        if not rid or type(selling) is not bool:
            raise ValueError('unexpected listing ID or direction field')
        if row_product(raw) != item_id:
            tally['item_mismatch'] += 1
            continue
        if 'completed' in raw and raw['completed'] is not None and type(raw['completed']) is not bool:
            raise ValueError('unexpected completed field')
        complete = raw.get('completed') is True
        state_known = type(raw.get('completed')) is bool or type(raw.get('active')) is bool
        if kind != 'completed' and (not state_known or complete or raw.get('active') is False or selling != (kind == 'sell')):
            tally['state_or_side_excluded'] += 1
            continue
        if kind == 'completed' and not complete:
            tally['completion_unconfirmed'] += 1
            continue
        raw_props = raw.get('properties')
        props = props_from(raw_props)
        season = {True:'ladder',False:'nonladder'}.get(props['ladder'],'unknown') if type(props.get('ladder')) is bool else 'unknown'
        mode = next((code for code,value in MODES.items() if value == props.get('mode')), 'unknown')
        platform = props.get('platform')
        tokens = {x.strip().casefold() for x in platform.split(',')} if isinstance(platform,str) else set()
        platforms = [key for key,value in PLATFORMS.items() if value.casefold() in tokens]
        if (q.season != 'all' and season not in ('unknown',q.season) or
            q.mode != 'all' and mode not in ('unknown',q.mode) or
            q.platform != 'all' and q.platform not in platforms):
            tally['market_mismatch'] += 1
            continue
        if (season=='unknown' and not q.unknown_season) or (mode=='unknown' and not q.unknown_mode):
            tally['unmarked_excluded'] += 1
            continue
        if q.side != 'both' and q.side != ('sell' if selling else 'buy'):
            tally['state_or_side_excluded'] += 1
            continue
        pf = (q.platform if q.platform != 'all' else
              (platforms[0] if len(platforms)==1 else ('multi' if len(platforms)>1 else 'unknown')))
        edition = props.get('game version')
        options = {key:v for k,v in props.items() if type(v) in (int,float) and number(v) is not None
                   and (key:=option_key(k)) not in ('sockets','ethereal','superior')}
        # Map known Traderie affix property_ids and template names to canonical pricing keys.
        confirmed_by_pid = set()
        for p in (raw_props or ()):
            if not isinstance(p, dict) or p.get('type') != 'number':
                continue
            val = number(p.get('number'))
            if val is None:
                continue
            pid = p.get('property_id')
            mapped = AFFIX_PROPERTIES[pid][0] if pid in AFFIX_PROPERTIES else PROP_NAME_TO_KEY.get(str(p.get('name') or '').casefold())
            if not mapped or mapped in ('sockets', 'ethereal', 'superior'):
                continue
            if mapped.startswith(('class_skills', 'skill_')):
                options[mapped] = max(options.get(mapped, 0), val)
            else:
                options[mapped] = val
            confirmed_by_pid.add(mapped)
        for key,label in roll_labels.items():
            value = props.get(label)
            if value is None and not label.startswith('+'):
                value = props.get('+' + label)
            if type(value) in (int,float) and number(value) is not None:
                options[key]=value
            elif key in specs and key not in confirmed_by_pid:
                # Don't confuse a similarly named base/header stat with the roll.
                options.pop(key,None)
        base, rarity, traits = equipment_properties(props, q.item.kind)
        if not base and base_en and q.item.kind in ('rare', 'magic', 'charm', 'jewel', 'other'):
            base = base_en
        options.update(traits)
        amount = raw.get('amount')
        quantity = 1 if raw.get('stock') is True else (amount if type(amount) is int and 0 < amount < 10**12 else None)
        side = 'sell' if selling else 'buy'
        row_title = rare_label or q.item.en
        row_names = [n for n in (rare_label, base_en, q.item.en, q.item.ko) if n]
        rows.append(Listing(rid, row_title, WEB+'/listing/'+rid, site='traderie', side=side,
                            season=season, mode=mode, platform=pf, price_raw=shown_price(raw.get('prices')),
                            posted=timestamp(raw.get('created_at')), observed=observed, completed=complete,
                            names=row_names, kind=q.item.kind, options=options,
                            season_src='field' if season!='unknown' else '', mode_src='field' if mode!='unknown' else '',
                            edition=edition[:80] if isinstance(edition,str) else '', quantity=quantity,
                            updated=timestamp(raw.get('updated_at')), base=base, rarity=rarity))
        tally['accepted'] += 1
        tally['verified_ladder_mode_platform' if season!='unknown' and mode!='unknown' and pf!='unknown' else 'unmarked_shown'] += 1
    if batch and tally.get('completion_unconfirmed') == len(batch) and not any('completed' in r for r in batch):
        raise ValueError('completion field absent')
    return rows, len(batch), dict(tally)
