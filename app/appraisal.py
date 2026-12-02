"""D2R item appraisal engine: essential breakpoints, tier mismatch caps, slot max rolls, and safe keep/charsi guidance."""
from dataclasses import dataclass, field
import re

from model import compact, number
from game_data import NAMED


# Verdict levels (conservative by design to never mis-charsi genuinely valuable items)
VERDICT_META = {
    'jackpot': ('득템 (거래 가치 높음)', '#0f5132', '#e6f4ea'),
    'tradeable': ('거래 가능 (중급 · 시세 확인)', '#000080', '#e8f0fe'),
    'self_use': ('내수용 (직접 사용 추천)', '#7a4100', '#fff8e1'),
    'charsi_hint': ('환 참고 (시세 낮음 · 특수옵션 없으면 상점)', '#444444', '#eeeeee'),
    'check_needed': ('판별 보류 (직접 확인 필요)', '#4a148c', '#f3e5f5'),
}

# Slot detection keywords (Korean compact substrings & English whole-word patterns)
# Checked in specificity order (charms/jewel BEFORE ring so "Shimmering Small Charm" NEVER hits "ring"!)
SLOT_RULES = (
    ('small_charm', '작은 부적', ('작은부적', '스몰참'), (r'\bsmall\s+charm\b',)),
    ('large_charm', '큰 부적', ('큰부적', '라지참'), (r'\blarge\s+charm\b',)),
    ('grand_charm', '거대 부적', ('거대부적', '그랜드참'), (r'\bgrand\s+charm\b',)),
    ('jewel', '주얼', ('주얼', '쥬얼'), (r'\bjewel\b',)),
    ('circlet', '써클릿류', ('써클릿', '코로니트', '티아라', '다이어뎀'), (r'\b(?:circlet|coronet|tiara|diadem)\b',)),
    ('amulet', '목걸이', ('목걸이', '아뮬렛'), (r'\bamulet\b',)),
    ('ring', '반지', ('반지',), (r'\bring\b',)),
    ('gloves', '장갑', ('장갑', '글러브', '건틀릿', '미트', '브레이서', '뱀브레이스'), (r'\b(?:gloves|gauntlets|mitts|bracers|vambraces)\b',)),
    ('boots', '부츠', ('부츠', '그리브'), (r'\b(?:boots|greaves)\b',)),
    ('belt', '벨트', ('벨트', '새시', '코일'), (r'\b(?:belt|sash|coil)\b',)),
    ('orb', '오브', ('오브', '샤드', '크리스탈', '글로브'), (r'\b(?:orb|dimensional\s+shard|swirling\s+crystal|globe)\b',)),
    ('claw', '클러', ('탤런', '탈론', '클러', '수웨이야', '카타르', '세스터스'), (r'\b(?:talons|claw|suwayyah|katar|cestus)\b',)),
    ('javelin', '재벌린', ('재벌린', '투창'), (r'\b(?:javelin|pilum)\b',)),
    ('pelt', '드루이드 투구', ('앤틀러', '펠트', '호크헬름', '스피리트', '알파헬름'), (r'\b(?:antlers|pelt|hawk\s+helm|alpha\s+helm|blood\s+spirit|dream\s+spirit)\b',)),
    ('barb_helm', '야만용사 투구', ('슬레이어가드', '컨커러크라운', '퓨리바이저', '어썰트헬름'), (r'\b(?:slayer\s+guard|conqueror\s+crown|fury\s+visor|assault\s+helmet)\b',)),
    ('shield', '방패', ('모너크', '타아지', '타지', '볼텍스실드', '볼텍스쉴드', '실드', '쉴드', '이지스', '워드'), (r'\b(?:monarch|targe|shield|aegis|ward)\b',)),
    ('body_armor', '갑옷', ('아칸플레이트', '더스크슈라우드', '메이지플레이트', '와이어플리스', '갑옷'), (r'\b(?:archon\s+plate|dusk\s+shroud|mage\s+plate|wire\s+fleece|sacred\s+armor)\b',)),
)

# Verified D2R affix maximum rolls per slot (rare baseline; rarity/craft overrides applied in _slot_stat_ref)
SLOT_AFFIX_MAX = {
    'circlet': {
        'class_skills': (1, 2, '', '레어 최대 +2 (매직 트리 최대 +3)'),
        'fcr': (10, 20, '%', '캐스터 써클릿 필수 컷라인 20%'),
        'frw': (10, 30, '%', '물리/이동 핵심 옵션 (최대 30%)'),
        'sockets': (1, 2, '', '레어 최대 2홈 (매직 티아라/다이어뎀 최대 3홈)'),
        '@res': (5, 20, '', '써클릿 모든 저항 최대 +20'),
        'fire_res': (10, 40, '%', '단일 저항 최대 40%'),
        'cold_res': (10, 40, '%', '단일 저항 최대 40%'),
        'light_res': (10, 40, '%', '단일 저항 최대 40%'),
        'poison_res': (10, 40, '%', '단일 저항 최대 40%'),
        'str': (1, 30, '', '써클릿 힘 최대 +30'),
        'dex': (1, 20, '', '써클릿 민첩 최대 +20'),
        'life': (1, 60, '', '레어 써클릿 생명력 최대 +60 (매직 최대 +100)'),
        'mana': (1, 90, '', '써클릿 마나 최대 +90'),
        'lifedrainmindam': (3, 8, '%', '생명력 흡수 최대 8%'),
        'manadrainmindam': (3, 8, '%', '마나 흡수 최대 8%'),
        'mf': (5, 25, '%', '접사 매찬 최대 25%'),
        'fhr': (10, 10, '%', '투구 패힛 10%'),
        'ar': (10, 120, '', '단일 명중률 최대 +120'),
        'energy': (1, 20, '', '마력 최대 +20'),
    },
    'amulet': {
        'class_skills': (1, 2, '', '레어·크래프트 최대 +2 (매직 트리 최대 +3)'),
        'fcr': (10, 10, '%', '레어 최대 10% (크래프트 캐스터 최대 20%)'),
        '@res': (5, 20, '', '목걸이 모든 저항 최대 +20'),
        'fire_res': (10, 40, '%', '단일 저항 최대 40%'),
        'cold_res': (10, 40, '%', '단일 저항 최대 40%'),
        'light_res': (10, 40, '%', '단일 저항 최대 40%'),
        'poison_res': (10, 40, '%', '단일 저항 최대 40%'),
        'str': (1, 30, '', '목걸이 힘 최대 +30'),
        'dex': (1, 20, '', '목걸이 민첩 최대 +20'),
        'life': (1, 60, '', '레어 목걸이 생명력 최대 +60 (매직 최대 +100)'),
        'mana': (1, 90, '', '목걸이 마나 최대 +90 (크래프트 캐스터 +110)'),
        'lifedrainmindam': (3, 6, '%', '생명력 흡수 최대 6%'),
        'manadrainmindam': (3, 8, '%', '마나 흡수 최대 8%'),
        'mf': (5, 25, '%', '단일 접사 최대 25% (매직 최대 50%)'),
        'gf': (25, 80, '%', '골찬 최대 80%'),
    },
    'ring': {
        'fcr': (10, 10, '%', '캐스터링 필수 컷라인 10%'),
        'str': (1, 20, '', '레어 반지 힘 최대 +20 (크래프트 블러드 최대 +25)'),
        'dex': (1, 15, '', '반지 민첩 최대 +15'),
        'life': (1, 40, '', '레어 반지 생명력 최대 +40 (크래프트 블러드 최대 +60)'),
        'mana': (1, 90, '', '반지 마나 최대 +90'),
        '@res': (3, 11, '', '반지 모든 저항 최대 +11'),
        'fire_res': (5, 30, '%', '반지 단일 저항 최대 30%'),
        'cold_res': (5, 30, '%', '반지 단일 저항 최대 30%'),
        'light_res': (5, 30, '%', '반지 단일 저항 최대 30%'),
        'poison_res': (5, 30, '%', '반지 단일 저항 최대 30%'),
        'ar': (10, 120, '', '반지 명중률 최대 +120'),
        'lifedrainmindam': (3, 8, '%', '레어 라흡 최대 8% (크래프트 블러드 최대 11%)'),
        'manadrainmindam': (2, 6, '%', '반지 마흡 최대 6%'),
        'mf': (5, 25, '%', '레어 반지 매찬 최대 25%'),
        'energy': (1, 15, '', '마력 최대 +15'),
    },
    'gloves': {
        'class_skills': (1, 2, '', '레어 최대 +2 (매직 최대 +3)'),
        'ias': (10, 20, '%', '장갑 필수 컷라인 공속 20%'),
        'cb': (5, 10, '%', '크래프트 강타 장갑 최대 10%'),
        'str': (1, 15, '', '장갑 힘 최대 +15'),
        'dex': (1, 15, '', '장갑 민첩 최대 +15'),
        'life': (10, 20, '', '크래프트 강타 장갑 생명력 최대 +20'),
        'fire_res': (5, 30, '%', '단일 저항 최대 30%'),
        'cold_res': (5, 30, '%', '단일 저항 최대 30%'),
        'light_res': (5, 30, '%', '단일 저항 최대 30%'),
        'poison_res': (5, 30, '%', '단일 저항 최대 30%'),
        'lifedrainmindam': (1, 3, '%', '레어 장갑 라흡 3% (크래프트 최대 6%)'),
        'manadrainmindam': (1, 3, '%', '장갑 마흡 최대 3%'),
        'mf': (5, 25, '%', '장갑 매찬 최대 25%'),
    },
    'boots': {
        'frw': (10, 30, '%', '부츠 핵심 컷라인 달려 30%'),
        'fhr': (10, 10, '%', '부츠 패힛 10% (최상급 보조옵)'),
        'fire_res': (5, 40, '%', '단일 저항 최대 40% (삼중 저항 합계 최대 120%)'),
        'cold_res': (5, 40, '%', '단일 저항 최대 40% (삼중 저항 합계 최대 120%)'),
        'light_res': (5, 40, '%', '단일 저항 최대 40% (삼중 저항 합계 최대 120%)'),
        'poison_res': (5, 40, '%', '독 저항 최대 40%'),
        'dex': (1, 9, '', '부츠 민첩 최대 +9'),
        'mana': (1, 40, '', '부츠 마나 최대 +40'),
        'mf': (5, 25, '%', '부츠 매찬 최대 25%'),
        'gf': (25, 80, '%', '부츠 골찬 최대 80%'),
    },
    'belt': {
        'fhr': (10, 24, '%', '벨트 패힛 최대 24%'),
        'str': (1, 30, '', '벨트 힘 최대 +30'),
        'life': (1, 60, '', '벨트 생명력 최대 +60'),
        'fire_res': (5, 30, '%', '단일 저항 최대 30%'),
        'cold_res': (5, 30, '%', '단일 저항 최대 30%'),
        'light_res': (5, 30, '%', '단일 저항 최대 30%'),
        'poison_res': (5, 30, '%', '단일 저항 최대 30%'),
        'gf': (25, 80, '%', '벨트 골찬 최대 80%'),
    },
    'small_charm': {
        'life': (5, 20, '', '스몰참 생명력 최대 +20'),
        'mana': (1, 17, '', '스몰참 마나 최대 +17'),
        'frw': (3, 3, '%', '스몰참 달려 3%'),
        'fhr': (5, 5, '%', '스몰참 패힛 5%'),
        '@res': (3, 5, '', '스몰참 모든 저항 최대 +5'),
        'fire_res': (3, 11, '%', '스몰참 단일 저항 최대 11%'),
        'cold_res': (3, 11, '%', '스몰참 단일 저항 최대 11%'),
        'light_res': (3, 11, '%', '스몰참 단일 저항 최대 11%'),
        'poison_res': (3, 11, '%', '스몰참 단일 저항 최대 11%'),
        'max_dmg': (1, 3, '', '스몰참 맥뎀 최대 +3 (접두+접미 최대 +4)'),
        'mf': (3, 7, '%', '스몰참 매찬 최대 7%'),
        'gf': (5, 10, '%', '스몰참 골찬 최대 10%'),
        'ar': (10, 36, '', '단독 어레 최대 36 (맥어레 조합 시 최대 20)'),
        'str': (1, 2, '', '스몰참 힘 최대 +2'),
        'dex': (1, 2, '', '스몰참 민첩 최대 +2'),
    },
    'large_charm': {
        'life': (5, 35, '', '라지참 생명력 최대 +35'),
        'mana': (5, 34, '', '라지참 마나 최대 +34'),
        'frw': (5, 5, '%', '라지참 달려 5%'),
        'fhr': (8, 8, '%', '라지참 패힛 8%'),
        '@res': (3, 8, '', '라지참 모든 저항 최대 +8'),
        'max_dmg': (2, 6, '', '라지참 맥뎀 최대 +6 (접두+접미 최대 +8)'),
        'fire_res': (4, 15, '%', '라지참 단일 저항 최대 15%'),
        'cold_res': (4, 15, '%', '라지참 단일 저항 최대 15%'),
        'light_res': (4, 15, '%', '라지참 단일 저항 최대 15%'),
        'poison_res': (4, 15, '%', '라지참 단일 저항 최대 15%'),
        'str': (1, 5, '', '라지참 힘 최대 +5'),
        'dex': (1, 5, '', '라지참 민첩 최대 +5'),
    },
    'grand_charm': {
        'class_skills': (1, 1, '', '스킬참 +1 (피 35~45+ 시 고가)'),
        'life': (5, 45, '', '그랜드참 생명력 최대 +45 (바알/테러존 기준)'),
        'mana': (10, 59, '', '그랜드참 마나 최대 +59'),
        'frw': (7, 7, '%', '그랜드참 달려 7%'),
        'fhr': (12, 12, '%', '그랜드참 패힛 12%'),
        '@res': (3, 15, '', '그랜드참 모든 저항 최대 +15'),
        'max_dmg': (4, 10, '', '그랜드참 맥어레 최대 +10 (단독 최대 +14)'),
        'fire_res': (7, 30, '%', '그랜드참 단일 저항 최대 30%'),
        'cold_res': (7, 30, '%', '그랜드참 단일 저항 최대 30%'),
        'light_res': (7, 30, '%', '그랜드참 단일 저항 최대 30%'),
        'poison_res': (7, 30, '%', '그랜드참 단일 저항 최대 30%'),
        'ar': (20, 132, '', '단독 어레 최대 132 (맥어레 조합 시 최대 76)'),
        'gf': (10, 40, '%', '그랜드참 골찬 최대 40%'),
        'mf': (5, 12, '%', '그랜드참 매찬 최대 12%'),
    },
    'jewel': {
        'ias': (15, 15, '%', '주얼 핵심 공속 15%'),
        'ed': (5, 40, '%', '매직 주얼 증뎀 최대 40% (레어 최대 30%)'),
        'max_dmg': (5, 15, '', '단일 접사 최대 +15 (매직 접두+접미 최대 +30)'),
        'min_dmg': (4, 10, '', '주얼 민뎀 최대 +10 (매직 접두+접미 최대 +18)'),
        'fhr': (7, 7, '%', '주얼 패힛 7%'),
        '@res': (5, 15, '', '매직 주얼 올레 최대 +15 (레어 최대 +10)'),
        'fire_res': (5, 30, '%', '주얼 단일 저항 최대 30%'),
        'cold_res': (5, 30, '%', '주얼 단일 저항 최대 30%'),
        'light_res': (5, 30, '%', '주얼 단일 저항 최대 30%'),
        'poison_res': (5, 30, '%', '주얼 단일 저항 최대 30%'),
        'str': (1, 9, '', '주얼 힘 최대 +9'),
        'dex': (1, 9, '', '주얼 민첩 최대 +9'),
        'life': (5, 20, '', '주얼 생명력 최대 +20'),
        'mana': (5, 20, '', '주얼 마나 최대 +20'),
        'mf': (5, 7, '%', '주얼 매찬 접사 최대 7%'),
    },
}

# Named-item cliff-edge breakpoints: normalized English name -> list of (key, threshold, label, cap, desc)
NAMED_BREAKPOINTS = {
    'spirit': [('fcr', 35, '35패캐 으뜸', 52, '영혼은 35패캐(으뜸)와 34 이하의 가격 차이가 큽니다.')],
    'call to arms': [('oskill:Battle Orders', 6, '6오더(BO)', 52, '소집은 전투 지시(BO) +6과 5 이하의 티어 차이가 큽니다.')],
    'grief': [
        ('ias', 34, '34공속+', 55, '슬픔(페이즈)은 공속 34% 이상이 프레임 컷라인입니다.'),
        ('dmg', 390, '피해 390+', 60, '슬픔은 피해 +390 이상이 상급/으뜸 구간입니다.'),
    ],
    'insight': [('aura', 17, '17명상 오라', 55, '통찰은 명상 오라 17(으뜸)이 프리미엄 구간입니다.')],
    'faith': [('aura', 15, '15광신 오라', 52, '신념은 광신 오라 15(으뜸)가 핵심 컷라인입니다.')],
    'phoenix': [('aura', 15, '15속죄 오라', 55, '불사조는 속죄 오라 15(으뜸)가 핵심 컷라인입니다.')],
    "griffon's eye": [('passive_ltng_pierce', 20, '라깎 -20%', 55, '그리폰은 번개 저항 -20%(으뜸)가 최상급 컷라인입니다.')],
    "death's web": [
        ('passive_pois_pierce', 50, '독깎 -50%', 55, '데스웹은 독 저항 -50%가 최상급 컷라인입니다.'),
        ('skill_nec_pb', 2, '독과 뼈 +2', 50, '데스웹은 +2스킬과 +1스킬의 티어 차이가 큽니다.'),
    ],
    "death's fathom": [('passive_cold_mastery', 30, '냉피 30%', 55, '데스팬텀은 냉기 피해 30%(으뜸)가 최상급 구간입니다.')],
    "mara's kaleidoscope": [('@res', 30, '올레 30 으뜸', 58, '마라는 모든 저항 30(으뜸)이 프리미엄 구간입니다.')],
}

# Endgame / high-utility named items that are ALWAYS valuable regardless of low roll percentile
HIGH_VALUE_NAMED = frozenset((
    'enigma', 'infinity', 'call to arms', 'grief', 'fortitude', 'heart of the oak',
    'chains of honor', 'faith', 'phoenix', 'last wish', 'pride', 'exile', 'mosaic',
    'breath of the dying', 'beast', 'doom', 'dream', 'dragon', 'hand of justice',
    "griffon's eye", "death's web", "death's fathom", 'arachnid mesh',
    'the stone of jordan', 'stone of jordan', "bul-kathos' wedding band",
    "mara's kaleidoscope", 'annihilus', 'hellfire torch', 'harlequin crest',
    'crown of ages', 'nightwing\'s veil', 'andariel\'s visage', 'war traveler',
    'skin of the vipermagi', 'dracul\'s grasp', 'highlord\'s wrath', 'tal rasha\'s guardianship',
    'windforce', 'tyrael\'s might', 'mang song\'s lesson', 'astreons iron ward',
))

# Items where Ethereal (무형) creates a completely separate price tier
ETH_CRITICAL_NAMES = frozenset((
    'infinity', 'insight', 'fortitude', 'pride', 'breath of the dying', 'death', 'oath',
    "andariel's visage", "the reaper's toll", "titan's revenge", "skullder's ire",
    'shaftstop', 'vampire gaze', "duriel's shell", 'sandstorm trek', 'herald of zakarum',
    'warshrike', 'lacerator', 'tomb reaver', 'hone sundan',
))


@dataclass(frozen=True)
class TierGap:
    cap: int
    reason: str


@dataclass(frozen=True)
class StatBreakdown:
    key: str
    label: str
    value_text: str
    range_text: str
    pct: int | None
    grade: str
    impact: str
    missing_required: bool = False


@dataclass(frozen=True)
class Appraisal:
    code: str           # jackpot | tradeable | self_use | charsi_hint | check_needed
    label: str          # Korean verdict label
    fg: str             # foreground hex
    bg: str             # background hex
    slot_label: str     # e.g. '레어 써클릿류' or '룬워드 · 슬픔'
    summary: str        # concise 1-line summary
    short_warning: str  # warning for Result summary card (empty if no warning)
    reasons: list = field(default_factory=list)     # list of (tag, text)
    safeguards: list = field(default_factory=list)  # list of never-charsi protections triggered
    stats: list = field(default_factory=list)       # list of StatBreakdown


def _match_slot_text(text):
    if not text:
        return '', ''
    comp = compact(text)
    low = text.casefold()
    for skey, slabel, ko_needles, en_pats in SLOT_RULES:
        if any(n in comp for n in ko_needles):
            return skey, slabel
        if any(re.search(pat, low) for pat in en_pats):
            return skey, slabel
    return '', ''


def detect_slot(item):
    """Return (slot_key, slot_ko_label), prioritizing authoritative kind and base before full item names."""
    if item.kind == 'jewel':
        return 'jewel', '주얼'
    if item.base:
        skey, slabel = _match_slot_text(item.base)
        if skey:
            return skey, slabel
    if item.kind == 'charm':
        skey, slabel = _match_slot_text(f'{item.ko} {item.en}')
        if skey in ('small_charm', 'large_charm', 'grand_charm'):
            return skey, slabel
    skey, slabel = _match_slot_text(f'{item.ko} {item.en}')
    if skey:
        return skey, slabel
    return '', ''


def _stat_map(item):
    from pricing import _item_option_map
    return _item_option_map(item)


def _max_class_skill(vals):
    from pricing import is_skill_key
    best_k, best_v = None, 0.0
    for k, v in vals.items():
        if k == 'skills' or is_skill_key(k):
            if v > best_v:
                best_k, best_v = k, v
    return best_k, best_v


def _listing_max_class_skill(opts):
    from pricing import is_skill_key
    best_v = None
    for k, v in (opts or {}).items():
        if k == 'skills' or is_skill_key(k):
            nv = number(v)
            if nv is not None and (best_v is None or nv > best_v):
                best_v = nv
    return best_v


def _tri_res_sum(vals):
    return sum(max(0.0, vals.get(k, 0.0)) for k in ('fire_res', 'cold_res', 'light_res'))


def _grade_for_pct(pct):
    if pct is None:
        return '참고'
    if pct >= 95:
        return '최상(으뜸)'
    if pct >= 78:
        return '상급'
    if pct >= 55:
        return '중상급'
    if pct >= 30:
        return '보통'
    return '하급'


CRAFTABLE_SLOTS = frozenset(('amulet', 'ring', 'gloves', 'boots', 'belt', 'shield', 'body_armor', 'circlet'))


def _is_crafted(item, slot_key, vals):
    """Detect crafted items ONLY on craftable slots with craft evidence (jewels and charms can NEVER be crafted)."""
    if slot_key in ('jewel', 'small_charm', 'large_charm', 'grand_charm') or item.kind in ('jewel', 'charm', 'magic'):
        return False
    if slot_key == 'amulet' and (vals.get('fcr', 0) > 10 or vals.get('mana', 0) > 90 or vals.get('life', 0) > 60 or vals.get('lifedrainmindam', 0) > 6 or (item.kind == 'other' and vals.get('mana_regen', 0) >= 4)):
        return True
    if slot_key == 'gloves' and (vals.get('cb', 0) >= 5 or vals.get('lifedrainmindam', 0) > 3):
        return True
    if slot_key == 'ring' and (vals.get('str', 0) > 20 or vals.get('life', 0) > 40 or vals.get('lifedrainmindam', 0) > 8):
        return True
    if item.kind == 'other' and slot_key in CRAFTABLE_SLOTS and (vals.get('mana_regen', 0) >= 4 or vals.get('cb', 0) >= 5):
        return True
    return False


def _special_safeguards(item, vals, slot_key):
    """Detect high-value niche/PVP/LLD/eth-rep/magic-GG traits (including classic .nip standards) that must NEVER be judged Charsi."""
    guards = []
    raw = item.raw or ''
    sock = max(item.sockets or 0, int(vals.get('sockets', 0)))
    _, sk = _max_class_skill(vals)

    if item.ethereal and re.search(r'내구도\s*회복|수량\s*회복|파괴\s*불가|repairs\s*\d|replenishes|indestructible', raw, re.I):
        guards.append('무형(에테리얼) + 자가수리/파괴불가 (PVP·특수 고가 가능)')
    if item.kind in ('rare', 'magic', 'other') and sock >= 2:
        guards.append(f'{sock}홈 보유 (레어·매직 다중 홈 고가 티어)')
    if re.search(r'캐릭터\s*레벨에\s*비례.*(?:최대\s*피해|명중률)|based\s+on\s+character\s+level.*(?:maximum\s+damage|attack\s+rating)', raw, re.I):
        guards.append('레벨 비례 맥뎀/어레(어리석음·비저너리 접사 · PVP 고가 가능)')
    if item.kind in ('rare', 'magic') and vals.get('ed', 0) >= 250:
        guards.append(f'고증뎀 {vals["ed"]:g}% (물리 레어 고가 가능)')
    if slot_key == 'body_armor' and item.kind == 'magic' and sock >= 4 and (vals.get('life', 0) >= 70 or vals.get('fhr', 0) >= 24):
        guards.append('매직 4홈 피갑/패힛갑 (최상급 PVP·재료 가능)')
    if slot_key == 'shield' and item.kind == 'magic' and sock >= 4:
        guards.append('매직 4홈 방패 (쌍패 모너크 등 초고가 가능)')
    if slot_key in ('circlet', 'amulet') and item.kind == 'magic' and sk >= 3 and (vals.get('life', 0) >= 75 or vals.get('fcr', 0) >= 10 or vals.get('mf', 0) >= 25 or vals.get('gf', 0) >= 60):
        guards.append(f'매직 +3스킬 트리 고옵션 조합 (생명 {vals.get("life", 0):g} / 패캐 {vals.get("fcr", 0):g}%)')
    if slot_key == 'circlet' and item.kind == 'magic' and sock >= 3 and (vals.get('frw', 0) >= 20 or vals.get('fcr', 0) >= 20 or vals.get('life', 0) >= 70):
        guards.append('매직 3홈 티아라/다이어뎀 고가 조합')
    if slot_key == 'javelin' and sk >= 5 and vals.get('ias', 0) >= 30:
        guards.append(f'고스킬·고공속 재벌린 (+{sk:g}스킬 / {vals.get("ias", 0):g}% 공속)')
    if slot_key in ('orb', 'claw', 'pelt', 'barb_helm') and sk >= 2 and (vals.get('fcr', 0) >= 20 or vals.get('ias', 0) >= 20 or sock >= 2):
        guards.append(f'직업 전용 {slot_key} 고스킬·핵심옵션 조합 (단일 스킬 합산 시 초고가 가능)')
    if slot_key == 'small_charm' and re.search(r'(?:175|209|251|281|313|330|377|451)\s*독|poison\s+damage\s+over', raw, re.I):
        guards.append('고독 피해 스몰참 (독참 거래 가능)')
    if item.kind in ('rare', 'magic', 'jewel', 'charm') and item.level is not None and 1 <= item.level <= 30:
        good_n = sum(1 for k in ('fcr', 'frw', 'fhr', 'ias', 'life', 'mana', '@res', 'str', 'dex', 'ed', 'max_dmg') if vals.get(k, 0) > 0)
        if sk >= 2 or good_n >= 3 or (slot_key == 'jewel' and (vals.get('ed', 0) >= 18 or vals.get('max_dmg', 0) >= 14 or vals.get('@res', 0) >= 10)):
            guards.append(f'요구 레벨 {item.level} 이하 저렙 듀얼(LLD) 가능성')
    if re.search(r'순간이동.*충전|teleport.*charges', raw, re.I):
        guards.append('순간이동(텔레포트) 충전 보유 (초반/유틸 가치)')
    if re.search(r'생명력\s*추출.*충전|life\s*tap.*charges|저항\s*감소.*충전|lower\s*resist.*charges', raw, re.I):
        guards.append('유틸 저주(라탭/로레) 충전 보유')
    return guards


def listing_tier_gap(listing, item):
    """Return TierGap(cap, reason) ONLY when an explicitly reported listing option differs across a price-cliff tier."""
    from pricing import _listing_val
    my_vals, _ = _stat_map(item)
    lopts = listing.options or {}
    name_en = (item.en or '').strip().casefold()

    # 1. Ethereal mismatch (only when listing explicitly reports ethereal boolean)
    if 'ethereal' in lopts and bool(lopts['ethereal']) != bool(item.ethereal):
        if name_en in ETH_CRITICAL_NAMES or item.kind in ('rare', 'magic', 'base'):
            lbl = '무형 매물' if lopts['ethereal'] else '일반(비무형) 매물'
            return TierGap(45, f'무형 여부 다름 ({lbl})')

    # 2. Named item cliff breakpoints (only when BOTH item and listing explicitly report the stat)
    if item.kind in NAMED and name_en in NAMED_BREAKPOINTS:
        for key, thresh, lbl, cap, _ in NAMED_BREAKPOINTS[name_en]:
            mv = my_vals.get(key)
            if mv is None and key == 'oskill:Battle Orders':
                mv = my_vals.get('oskill')
            lv = _listing_val(listing, key)
            if mv is None or lv is None:
                continue
            if (abs(mv) >= thresh) != (abs(lv) >= thresh):
                side = f'{lbl} 매물' if abs(lv) >= thresh else f'{lbl} 미달 매물'
                return TierGap(cap, side)

    # 3. Rare / Magic / Charm / Jewel slot cliff breakpoints (NEVER treat unreported/omitted listing fields as 0!)
    if item.kind in ('rare', 'magic', 'charm', 'jewel', 'other') and lopts:
        slot_key, _ = detect_slot(item)

        # 2+ sockets vs 0~1 sockets (only when listing explicitly reports sockets!)
        if 'sockets' in lopts and slot_key in ('circlet', 'orb', 'claw', 'pelt', 'barb_helm', 'shield', 'body_armor'):
            l_sock = number(lopts.get('sockets'))
            if l_sock is not None:
                my_sock = max(item.sockets or 0, int(my_vals.get('sockets', 0)))
                if (my_sock >= 2) != (int(l_sock) >= 2):
                    return TierGap(50, '2홈+ 매물' if int(l_sock) >= 2 else '0~1홈 매물')

        # Circlet: 2 skills vs <2 skills (when skill reported), and 20 FCR (when FCR reported)
        if slot_key == 'circlet':
            _, my_sk = _max_class_skill(my_vals)
            l_sk = _listing_max_class_skill(lopts)
            if l_sk is not None and (my_sk >= 2) != (l_sk >= 2):
                return TierGap(48, '2스킬+ 매물' if l_sk >= 2 else '1스킬 매물')
            l_fcr = _listing_val(listing, 'fcr')
            if l_fcr is not None and (my_vals.get('fcr', 0) >= 20) != (l_fcr >= 20):
                return TierGap(50, '20패캐 매물' if l_fcr >= 20 else '20패캐 미달')

        # Amulet: 2 skills vs <2 skills, and FCR
        elif slot_key == 'amulet':
            _, my_sk = _max_class_skill(my_vals)
            l_sk = _listing_max_class_skill(lopts)
            if l_sk is not None and (my_sk >= 2) != (l_sk >= 2):
                return TierGap(48, '2스킬+ 매물' if l_sk >= 2 else '1스킬 매물')
            l_fcr = _listing_val(listing, 'fcr')
            if l_fcr is not None and (my_vals.get('fcr', 0) >= 10) != (l_fcr >= 10):
                return TierGap(52, '패캐 매물' if l_fcr >= 10 else '노패캐 매물')

        # Ring: 10 FCR caster vs non-FCR melee
        elif slot_key == 'ring':
            l_fcr = _listing_val(listing, 'fcr')
            if l_fcr is not None and (my_vals.get('fcr', 0) >= 10) != (l_fcr >= 10):
                return TierGap(50, '10패캐링 매물' if l_fcr >= 10 else '노패캐링 매물')

        # Gloves: 20 IAS
        elif slot_key == 'gloves':
            l_ias = _listing_val(listing, 'ias')
            if l_ias is not None and (my_vals.get('ias', 0) >= 20) != (l_ias >= 20):
                return TierGap(48, '20공속 매물' if l_ias >= 20 else '20공속 미달')

        # Boots: 30 FRW
        elif slot_key == 'boots':
            l_frw = _listing_val(listing, 'frw')
            if l_frw is not None and (my_vals.get('frw', 0) >= 30) != (l_frw >= 30):
                return TierGap(52, '30달려 매물' if l_frw >= 30 else '30달려 미달')

        # Grand Charm: skiller + high life (35+) vs reported low-life skiller
        elif slot_key == 'grand_charm':
            _, my_sk = _max_class_skill(my_vals)
            l_sk = _listing_max_class_skill(lopts)
            l_life = _listing_val(listing, 'life')
            if my_sk >= 1 and l_sk is not None and l_sk >= 1 and l_life is not None:
                if (my_vals.get('life', 0) >= 35) != (l_life >= 35):
                    return TierGap(50, '고급 피참(35+) 매물' if l_life >= 35 else '저피 스킬참')

        # Jewel: 15 IAS
        elif slot_key == 'jewel':
            l_ias = _listing_val(listing, 'ias')
            if l_ias is not None and (my_vals.get('ias', 0) >= 15) != (l_ias >= 15):
                return TierGap(50, '15공속 주얼' if l_ias >= 15 else '15공속 미달')

    return None


def _build_named_appraisal(item, vals):
    """Appraise Unique / Runeword / Set items using verified game_data min~max specs and endgame identity floor."""
    from pricing import item_key_rolls, roll_grade
    key_rolls = item_key_rolls(item)
    name_ko = item.ko or item.en or '아이템'
    name_en = (item.en or '').strip().casefold()
    kind_lbl = {'unique': '유니크', 'runeword': '룬워드', 'set': '세트', 'rune': '룬'}.get(item.kind, item.kind)
    slot_label = f'{kind_lbl} · {name_ko}'

    if item.kind == 'rune':
        return Appraisal(
            'tradeable', *VERDICT_META['tradeable'], slot_label,
            f'{name_ko} — 화폐/재료 룬입니다. 시세 탭에서 현재 거래가를 확인하세요.',
            '', [('참고', '룬은 변동 옵션이 없는 표준 화폐/재료입니다.')], [], [],
        )

    stats = []
    reasons = []
    safeguards = _special_safeguards(item, vals, '')

    for kr in key_rolls:
        pct_f = kr.pct
        pct_i = int(round(pct_f * 100)) if pct_f is not None else None
        grade = _grade_for_pct(pct_i)
        rng = f'{kr.low:g}~{kr.high:g}{kr.unit} (최대 {kr.high:g}{kr.unit})' if (kr.low is not None and kr.high is not None) else '고정/미등록'
        impact = '핵심 가격 옵션' if kr.weight >= 2.8 else ('주요 옵션' if kr.weight >= 2.0 else '보조 옵션')
        stats.append(StatBreakdown(kr.key, kr.label, kr.fmt_value(), rng, pct_i, grade, impact))

    bp_hits, bp_misses = [], []
    for key, thresh, lbl, _, desc in NAMED_BREAKPOINTS.get(name_en, ()):
        mv = vals.get(key)
        if mv is None and key == 'oskill:Battle Orders':
            mv = vals.get('oskill')
        if mv is None:
            continue
        if abs(mv) >= thresh:
            bp_hits.append((lbl, desc))
            reasons.append(('충족', f'{lbl} 충족 ({abs(mv):g}) — {desc}'))
        else:
            bp_misses.append((lbl, desc, abs(mv)))
            reasons.append(('미달', f'{lbl} 미달 (현재 {abs(mv):g}) — {desc}'))

    if name_en in ETH_CRITICAL_NAMES:
        if item.ethereal:
            reasons.append(('충족', '무형(에테리얼) — 용병/투척 핵심 프리미엄 조건 충족'))
        else:
            reasons.append(('주의', '일반(비무형) — 이 아이템은 무형(에테리얼) 매물과 가격 차이가 큽니다.'))

    overall_pct, tier = roll_grade(key_rolls)
    if overall_pct is not None:
        reasons.insert(0, ('수치', f'핵심 변동 옵션 종합 달성률 {overall_pct}% ({tier})'))

    is_high_utility = name_en in HIGH_VALUE_NAMED
    if is_high_utility:
        reasons.append(('고가 품목', f'{name_ko}는 변동 수치가 낮아도 기본 거래 가치가 높은 핵심 엔드게임 품목입니다.'))

    if bp_hits and (overall_pct is None or overall_pct >= 70):
        code = 'jackpot'
        summary = f'{name_ko} — 핵심 컷라인({", ".join(x[0] for x in bp_hits)}) 충족 · {tier or "상급"} (거래 가치 높음)'
        warn = ''
    elif overall_pct is not None and overall_pct >= 85:
        code = 'jackpot'
        summary = f'{name_ko} — 핵심 변동 수치 {overall_pct}% ({tier}) · 상급~으뜸 구간'
        warn = ''
    elif bp_misses:
        code = 'tradeable' if (is_high_utility or overall_pct is None or overall_pct >= 45) else 'self_use'
        miss_txt = ', '.join(x[0] for x in bp_misses)
        summary = f'{name_ko} — {miss_txt} 미달 (상급·으뜸 매물보다 시세 낮음 · 하급/일반 시세 확인)'
        warn = f'핵심 컷라인 미달({miss_txt}) — 상급 매물 가격과 차이 클 수 있음'
    elif is_high_utility:
        code = 'tradeable'
        summary = f'{name_ko} — 엔드게임 핵심 품목 (수치 {overall_pct}% · {tier}) · 거래 가능' if overall_pct is not None else f'{name_ko} — 엔드게임 핵심 품목 · 거래소 시세 확인'
        warn = f'변동 수치 하급({overall_pct}%) — 상급/으뜸 매물보다 실거래가 낮음' if (overall_pct is not None and overall_pct < 35) else ''
    elif overall_pct is not None:
        if overall_pct >= 45:
            code = 'tradeable'
            summary = f'{name_ko} — 핵심 변동 수치 {overall_pct}% ({tier}) · 일반 시세 구간'
            warn = ''
        else:
            code = 'self_use'
            summary = f'{name_ko} — 핵심 변동 수치 {overall_pct}% ({tier}) · 하급 구간 (내수용 또는 저가 거래)'
            warn = f'핵심 수치 하급({overall_pct}%) — 상급 매물보다 실거래가 낮을 수 있음'
    else:
        code = 'check_needed'
        summary = f'{name_ko} — 고정 옵션 위주이거나 변동 수치 미확인 (거래소 시세 직접 확인)'
        warn = ''

    if safeguards and code in ('charsi_hint', 'self_use'):
        code = 'check_needed'
        warn = '특수 고가 옵션 감지 — 직접 시세 확인 필요'

    return Appraisal(code, *VERDICT_META[code], slot_label, summary, warn, reasons, safeguards, stats)


def _slot_stat_ref(slot_key, stat_key, item, crafted, *, raw_skill_key=''):
    """Return rarity/craft/base-aware (low_ref, max_val, unit, note) for a slot and stat key."""
    base = SLOT_AFFIX_MAX.get(slot_key, {}).get(stat_key)
    if not base:
        return None
    lo, hi, unit, note = base
    is_magic = item.kind == 'magic'
    base_low = f'{item.base} {item.ko} {item.en}'.casefold()
    if stat_key == 'class_skills' and is_magic and slot_key in ('circlet', 'amulet', 'gloves'):
        # On Magic items, skill TREES roll up to +3, while whole-class skills (+to Amazon/Sorceress Skill Levels) cap at +2!
        if raw_skill_key.startswith('skill_'):
            return (1, 3, '', '매직 스킬트리 최대 +3')
        return (1, 2, '', '매직 직업 전체 스킬 최대 +2 (단일 트리 최대 +3)')
    if slot_key == 'amulet':
        if stat_key == 'fcr' and crafted:
            return (5, 20, '%', '크래프트 캐스터 목걸이 최대 20%')
        if stat_key == 'mana':
            if is_magic:
                return (10, 120, '', '매직 목걸이 마나 최대 +120')
            if crafted:
                return (10, 110, '', '크래프트 캐스터 목걸이 마나 최대 +110')
        if stat_key == 'mf' and is_magic:
            return (5, 50, '%', '매직 목걸이 매찬 접두+접미 합산 최대 50%')
        if stat_key == 'life':
            if is_magic:
                return (10, 100, '', '매직 목걸이 생명력 최대 +100')
            if crafted:
                return (10, 80, '', '크래프트 블러드 목걸이 생명력 최대 +80')
        if stat_key == 'lifedrainmindam' and crafted:
            return (1, 10, '%', '크래프트 블러드 목걸이 라흡 최대 10%')
    if slot_key == 'circlet':
        if stat_key == 'life' and is_magic:
            return (10, 100, '', '매직 써클릿 생명력 최대 +100')
        if stat_key == 'sockets' and is_magic:
            if any(t in base_low for t in ('tiara', 'diadem', '티아라', '다이어뎀')):
                return (1, 3, '', '매직 티아라/다이어뎀 최대 3홈')
            return (1, 2, '', '매직 써클릿/코로니트 최대 2홈')
    if slot_key == 'ring' and crafted:
        if stat_key == 'str':
            return (1, 25, '', '크래프트 블러드 반지 힘 최대 +25')
        if stat_key == 'life':
            return (10, 60, '', '크래프트 블러드 반지 생명력 최대 +60')
        if stat_key == 'lifedrainmindam':
            return (1, 11, '%', '크래프트 블러드 반지 라흡 최대 11%')
    if slot_key == 'gloves' and crafted and stat_key == 'lifedrainmindam':
        return (1, 6, '%', '크래프트 블러드 장갑 라흡 최대 6%')
    if slot_key == 'jewel':
        if is_magic and stat_key == 'max_dmg':
            return (5, 30, '', '매직 주얼 맥뎀 접두+접미 합산 최대 +30')
        if item.kind == 'rare':
            if stat_key == 'ed':
                return (5, 30, '%', '레어 주얼 증뎀 최대 30% (매직 최대 40%)')
            if stat_key == '@res':
                return (5, 10, '', '레어 주얼 올레 최대 +10 (매직 최대 +15)')
    return (lo, hi, unit, note)


def _build_slot_stats(slot_key, item, vals, units, crafted=False, required_missing=()):
    """Build per-option vs slot-maximum table rows with rarity/craft awareness."""
    from pricing import short_label, ROLL_WEIGHTS
    rows = []
    seen = set()

    sk_k, sk_v = _max_class_skill(vals)
    if sk_k and sk_v > 0:
        seen.add(sk_k)
        sref = _slot_stat_ref(slot_key, 'class_skills', item, crafted, raw_skill_key=sk_k)
        if sref:
            lo, hi, unit, note = sref
            pct = min(100, int(round(100.0 * sk_v / max(hi, 1))))
            rows.append(StatBreakdown(sk_k, short_label(sk_k), f'+{sk_v:g}', f'{lo}~{hi} (최대 +{hi})', pct, _grade_for_pct(pct), note))
        else:
            rows.append(StatBreakdown(sk_k, short_label(sk_k), f'+{sk_v:g}', '최대 +2~+3', None, '핵심', '직업/트리 스킬'))

    ordered = sorted(
        ((ROLL_WEIGHTS.get(k, 1.0), k, v) for k, v in vals.items() if k not in seen and v != 0),
        reverse=True,
    )
    for w, k, v in ordered:
        sref = _slot_stat_ref(slot_key, k, item, crafted)
        unit = units.get(k, '')
        if sref:
            lo, hi, u, note = sref
            unit = u or unit
            pct = max(0, min(100, int(round(100.0 * abs(v) / max(hi, 1)))))
            rows.append(StatBreakdown(k, short_label(k), f'{v:g}{unit}', f'최대 {hi:g}{unit}', pct, _grade_for_pct(pct), note))
        else:
            impact = '주요 옵션' if w >= 2.2 else '보조 옵션'
            rows.append(StatBreakdown(k, short_label(k), f'{v:g}{unit}', '-', None, '참고', impact))

    for m_key, m_label, m_max, m_desc in required_missing:
        if m_key not in vals and not (m_key == 'class_skills' and sk_k):
            rows.append(StatBreakdown(m_key, m_label, '없음 (0)', m_max, 0, '미달', m_desc, missing_required=True))

    return rows


HEADER_NON_AFFIX_KEYS = frozenset(('level', 'durability', 'qty'))
HEADER_PREFIXES = (
    '필요힘', '필요민첩', '요구레벨', '필요레벨', '착용가능한레벨', '내구도',
    '한손피해', '양손피해', '투척피해', '막기확률', '수량',
    'requiredstrength', 'requireddexterity', 'requiredlevel', 'levelrequired',
    'durability', 'onehanddamage', 'twohanddamage', 'throwdamage', 'chancetoblock', 'quantity', 'stacksize',
)
USEFUL_AFFIX_KEYS = frozenset((
    'skills', 'fcr', 'frw', 'fhr', 'ias', 'cb', 'sockets', '@res',
    'fire_res', 'cold_res', 'light_res', 'poison_res',
    'str', 'dex', 'life', 'mana', 'ed', 'max_dmg', 'min_dmg', 'ar',
    'lifedrainmindam', 'manadrainmindam', 'mf', 'gf', 'dr', 'flat_dr',
    'magic_damage_reduction', 'mana_kill', 'edef', 'mana_regen',
))


def _affix_capacity_summary(item, slot_key, vals, crafted):
    """Return (short_badge, checklist_reason_text) comparing observed/useful options against D2R max affix slots."""
    from model import option_key
    from pricing import is_skill_key

    def_is_affix = slot_key in ('small_charm', 'large_charm', 'grand_charm', 'jewel')
    obs_lines = 0
    if item.options:
        for row in item.options:
            if not row or not str(row[0]).strip():
                continue
            lbl = str(row[0]).strip()
            c = compact(lbl)
            if c.startswith(HEADER_PREFIXES):
                continue
            k = option_key(lbl)
            if k in HEADER_NON_AFFIX_KEYS or (k == 'def' and not def_is_affix):
                continue
            obs_lines += 1
    else:
        obs_lines = sum(1 for k, v in vals.items() if k not in HEADER_NON_AFFIX_KEYS and (k != 'def' or def_is_affix) and v != 0)

    useful_n = sum(1 for k, v in vals.items() if v > 0 and (k in USEFUL_AFFIX_KEYS or is_skill_key(k) or (k == 'def' and def_is_affix)))

    if crafted:
        badge = f'고정 3~4 + 랜덤 최대 4접사 · {obs_lines}줄 (유효 {useful_n})'
        text = f'크래프트(레시피 고정 3~4 + 랜덤 최대 4접사 · 접두 최대 3/접미 최대 3) · 현재 {obs_lines}줄 인식 · 핵심 유효옵 {useful_n}개'
        return badge, text
    if slot_key == 'jewel':
        if item.kind == 'rare':
            cap = 4
            extra = ' (복합 접사·합산 표기 포함)' if obs_lines > cap else ''
            badge = f'최대 4접사 · {obs_lines}줄 (유효 {useful_n})'
            text = f'레어 주얼 최대 4접사(접두·접미 합산) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개'
            return badge, text
        if item.kind == 'magic':
            cap = 2
            extra = ' (복합 접사·합산 표기 포함)' if obs_lines > cap else ''
            badge = f'최대 2접사 · {obs_lines}줄 (유효 {useful_n})'
            text = f'매직 주얼 최대 2접사(접두 1 · 접미 1) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개'
            return badge, text
        # Generic kind='jewel' without confirmed rarity: never guess rare from line count (compound affixes can have 3+ lines!)
        badge = f'매직 2 / 레어 4접사 · {obs_lines}줄 (유효 {useful_n})'
        text = f'주얼(매직 최대 2접사 / 레어 최대 4접사) · 현재 {obs_lines}줄 인식 · 핵심 유효옵 {useful_n}개'
        return badge, text
    if item.kind == 'rare':
        cap = 6
        extra = ' (복합 접사·합산 표기 포함)' if obs_lines > cap else ''
        badge = f'최대 6접사 · {obs_lines}줄 (유효 {useful_n})'
        text = f'레어 장비 최대 6접사(접두 최대 3 · 접미 최대 3) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개'
        return badge, text
    if item.kind in ('magic', 'charm'):
        cap = 2
        kind_lbl = '매직 부적' if item.kind == 'charm' else '매직 장비'
        extra = ' (복합 접사 포함)' if obs_lines > cap else ''
        badge = f'최대 2접사 · {obs_lines}줄 (유효 {useful_n})'
        text = f'{kind_lbl} 최대 2접사(접두 1 · 접미 1) · 현재 {obs_lines}줄 인식{extra} · 핵심 유효옵 {useful_n}개'
        return badge, text
    return '', ''


def appraise_item(item):
    """Appraise any D2R item into Verdict + Reasons + Safeguards + Stat-vs-Max Breakdown."""
    if not (item.ko or item.en or item.options):
        return Appraisal(
            'check_needed', *VERDICT_META['check_needed'], '아이템 없음',
            '스크린샷을 붙여넣거나 아이템을 입력하면 상세 판별 결과가 표시됩니다.',
            '', [], [], [],
        )

    vals, units = _stat_map(item)
    if item.kind in NAMED or item.kind == 'rune':
        return _build_named_appraisal(item, vals)

    slot_key, slot_ko = detect_slot(item)
    crafted = _is_crafted(item, slot_key, vals)
    kind_ko = '크래프트' if crafted else {'rare': '레어', 'magic': '매직', 'charm': '부적', 'jewel': '주얼', 'base': '재료', 'other': '기타'}.get(item.kind, item.kind)
    slot_label = f'{kind_ko} {slot_ko}'.strip() if slot_ko else f'{kind_ko} · {item.ko or item.en}'
    safeguards = _special_safeguards(item, vals, slot_key)
    reasons = []
    missing_req = []
    affix_badge, affix_text = _affix_capacity_summary(item, slot_key, vals, crafted)
    if affix_badge:
        slot_label = f'{slot_label}  ·  {affix_badge}'
    if affix_text:
        reasons.append(('접사 수', affix_text))

    if item.kind == 'base':
        sock = max(item.sockets or 0, int(vals.get('sockets', 0)))
        if item.ethereal:
            reasons.append(('가산점', '무형(에테리얼) 재료 — 용병용/파괴불가 룬워드 베이스 프리미엄'))
        if item.superior:
            reasons.append(('가산점', '고급(슈페리어) 베이스 — 15% 증뎀/방상 여부 확인'))
        if sock:
            reasons.append(('정보', f'{sock}홈 보유 — 인기 룬워드 홈 수와 일치 시 거래 가치 상승'))
        code = 'tradeable' if (item.ethereal or item.superior or sock in (3, 4, 5)) else 'check_needed'
        summary = f'{slot_label} — 베이스/홈/무형/고급 조합에 따라 시세가 크게 달라집니다.'
        return Appraisal(code, *VERDICT_META[code], slot_label, summary, '', reasons, safeguards, _build_slot_stats(slot_key, item, vals, units, crafted))

    _, sk = _max_class_skill(vals)
    sock = max(item.sockets or 0, int(vals.get('sockets', 0)))
    fcr = vals.get('fcr', 0)
    frw = vals.get('frw', 0)
    ias = vals.get('ias', 0)
    fhr = vals.get('fhr', 0)
    all_res = vals.get('@res', 0)
    tri_res = _tri_res_sum(vals)
    max_single_res = max(vals.get('fire_res', 0), vals.get('cold_res', 0), vals.get('light_res', 0), vals.get('poison_res', 0))
    life = vals.get('life', 0)
    mana = vals.get('mana', 0)
    str_v = vals.get('str', 0)
    dex_v = vals.get('dex', 0)
    ll = vals.get('lifedrainmindam', 0)
    ml = vals.get('manadrainmindam', 0)
    ed = vals.get('ed', 0)
    mf = vals.get('mf', 0)
    gf = vals.get('gf', 0)
    ar = vals.get('ar', 0)
    max_dmg = vals.get('max_dmg', 0)
    cb = vals.get('cb', 0)

    code = 'check_needed'
    summary = ''
    warn = ''

    if slot_key == 'circlet':
        if sk >= 2:
            reasons.append(('충족', f'스킬 컷라인 충족 (+{sk:g}스킬)'))
        else:
            reasons.append(('미달', f'스킬 컷라인 미달 (현재 +{sk:g} · 거래 기준 +2스킬)'))
            missing_req.append(('class_skills', '직업/트리 스킬', '레어 최대 +2 (매직 +3)', '써클릿 거래 필수 컷라인 (+2스킬)'))

        if fcr >= 20:
            reasons.append(('충족', f'캐스터 필수 컷라인 충족 (패캐 {fcr:g}%)'))
        elif frw >= 30:
            reasons.append(('충족', f'물리/이동 핵심 컷라인 충족 (달려 {frw:g}%)'))
        elif item.kind == 'magic' and sk >= 3 and life >= 75:
            reasons.append(('충족', f'매직 3스킬 트리 + 고생명력 (+{life:g}) 조합'))
        else:
            reasons.append(('미달', '속도 컷라인 미달 (20패캐 또는 30달려 없음 — 거래가 급락 요인)'))
            missing_req.append(('fcr', '시전 속도(패캐)', '최대 20%', '캐스터 써클릿 필수 컷라인 (20패캐)'))

        bonus_n = 0.0
        if sock >= 2:
            bonus_n += 2.0
            reasons.append(('가산점', f'{sock}홈 보유 (최상급 프리미엄 옵션)'))
        if frw >= 20 and fcr >= 20:
            bonus_n += 1.5
            reasons.append(('가산점', f'패캐 20% + 달려 {frw:g}% 동시 보유 (고급 조합)'))
        if all_res >= 12:
            bonus_n += 1.0
            reasons.append(('가산점', f'모든 저항 +{all_res:g} (최대 20 중 {int(round(all_res/20*100))}%)'))
        if str_v >= 15 or dex_v >= 15:
            bonus_n += 1.0
            reasons.append(('가산점', f'고스탯 보유 (힘 {str_v:g} / 민첩 {dex_v:g})'))
        if life >= 30 or mana >= 50:
            bonus_n += 0.8
            reasons.append(('가산점', f'생명/마나 보강 (생명 {life:g} / 마나 {mana:g})'))

        if (sk >= 2 and (fcr >= 20 or (frw >= 30 and (sock >= 2 or bonus_n >= 2)))) or (item.kind == 'magic' and ((sk >= 3 and (fcr >= 20 or life >= 80)) or (sock >= 3 and (frw >= 30 or fcr >= 20)))):
            if bonus_n >= 2.0 or sock >= 2 or sk >= 3:
                code = 'jackpot'
                summary = f'{slot_label} — 핵심 컷라인 충족 + 고가 유효옵 조합 (거래 가치 높음)'
            else:
                code = 'tradeable'
                summary = f'{slot_label} — 2스킬 + 핵심 속도 컷라인 충족 (실거래 가능 구간)'
        elif sk >= 2 and (frw >= 20 or all_res >= 15 or sock >= 2):
            code = 'self_use'
            summary = f'{slot_label} — 2스킬이지만 20패캐/30달려 미달 (내수용 또는 저가 거래)'
            warn = '필수 컷라인 미달(20패캐 없음) — 2/20 매물 시세와 큰 차이 가능'
        else:
            code = 'charsi_hint'
            summary = f'{slot_label} — 2스킬 및 20패캐/30달려 필수 컷라인 미달 (내수/환 참고)'
            warn = '필수 컷라인 미달(2스킬·20패캐 부족) — 내수용/시세 낮음 가능'

    elif slot_key == 'amulet':
        if sk >= 2:
            reasons.append(('충족', f'스킬 컷라인 충족 (+{sk:g}스킬)'))
        else:
            reasons.append(('미달', f'스킬 컷라인 미달 (현재 +{sk:g} · 거래 기준 +2스킬)'))
            missing_req.append(('class_skills', '직업/트리 스킬', '레어/크래프트 +2 (매직 +3)', '목걸이 거래 필수 컷라인 (+2스킬)'))
        if fcr >= 17:
            reasons.append(('충족', f'크래프트 고패캐 {fcr:g}% (최상급 브레이크포인트)'))
        elif fcr >= 10:
            reasons.append(('충족', f'패캐 {fcr:g}% 충족'))
        elif item.kind == 'magic' and sk >= 3 and (life >= 80 or mf >= 25 or gf >= 60):
            reasons.append(('충족', f'매직 3스킬 + 고생명/매찬/골찬 조합'))
        else:
            reasons.append(('주의', '패캐 없음 (마라의 만화경 대비 스탯·레지·쌍흡이 크게 우월해야 거래 가능)'))
            missing_req.append(('fcr', '시전 속도(패캐)', '레어 10% / 크래프트 20%', '캐스터 목걸이 핵심 옵션'))

        bonus_n = int(all_res >= 14) + int(str_v >= 18 or dex_v >= 15) + int(life >= 35) + int(mana >= 50) + int(ll >= 4 and ml >= 4)
        if (sk >= 2 and (fcr >= 17 or (fcr >= 10 and bonus_n >= 2))) or (item.kind == 'magic' and sk >= 3 and (fcr >= 10 or life >= 85)):
            code = 'jackpot'
            summary = f'{slot_label} — 2~3스킬 + 고패캐/고생명/유효옵 충족 (거래 가치 높음)'
        elif (sk >= 2 and (fcr >= 10 or bonus_n >= 2)) or (item.kind == 'magic' and sk >= 3 and (mf >= 25 or gf >= 60)):
            code = 'tradeable'
            summary = f'{slot_label} — 스킬 기반 실사용/거래 가능 구간'
        elif sk >= 2:
            code = 'self_use'
            summary = f'{slot_label} — 2스킬이지만 패캐·유효옵 부족 (마라 대비 내수용)'
            warn = '2스킬 외 패캐/스탯 부족 — 내수용 가능'
        else:
            code = 'charsi_hint'
            summary = f'{slot_label} — 2스킬 미달 (특수 저렙듀얼/극옵 아니면 내수/환 참고)'
            warn = '2스킬 컷라인 미달 — 시세 낮음 가능'

    elif slot_key == 'ring':
        pts = 0.0
        if fcr >= 10:
            pts += 1.0
            reasons.append(('충족', '10패캐 (1포인트 · 캐스터링 핵심)'))
        if str_v >= 14:
            pts += 1.0 if str_v >= 17 else 0.5
            reasons.append(('가산점', f'힘 +{str_v:g}'))
        if dex_v >= 10:
            pts += 1.0 if dex_v >= 12 else 0.5
            reasons.append(('가산점', f'민첩 +{dex_v:g}'))
        if life >= 28:
            pts += 1.0 if life >= 33 else 0.5
            reasons.append(('가산점', f'생명력 +{life:g}'))
        if mana >= 60:
            pts += 1.0 if mana >= 70 else 0.5
            reasons.append(('가산점', f'마나 +{mana:g}'))
        if all_res >= 8:
            pts += 1.0 if all_res >= 9 else 0.5
            reasons.append(('가산점', f'모든 저항 +{all_res:g} (최대 11)'))
        for rk, rlbl in (('fire_res', '화저'), ('cold_res', '냉저'), ('light_res', '번저')):
            if vals.get(rk, 0) >= 20:
                pts += 1.0 if vals[rk] >= 24 else 0.5
                reasons.append(('가산점', f'{rlbl} +{vals[rk]:g}% (최대 30%)'))
        if ar >= 85:
            pts += 1.0 if ar >= 100 else 0.5
            reasons.append(('가산점', f'명중률 +{ar:g} (최대 120)'))
        if ll >= 5 and ml >= 4:
            pts += 1.5
            reasons.append(('충족', f'쌍흡(라흡 {ll:g}% + 마흡 {ml:g}%) 충족'))
        elif ll >= 6 or ml >= 5:
            pts += 0.5
            reasons.append(('정보', f'단일 흡수 (라흡 {ll:g}% / 마흡 {ml:g}%)'))

        reasons.insert(0, ('포인트', f'유효옵 환산 약 {pts:g}포인트 (4pt+ 거래 / 5pt+ 최상급)'))
        if pts >= 4.5:
            code = 'jackpot'
            summary = f'{slot_label} — 약 {pts:g}포인트 고효율 반지 (거래 가치 높음)'
        elif pts >= 3.5:
            code = 'tradeable'
            summary = f'{slot_label} — 약 {pts:g}포인트 중상급 반지 (거래 가능)'
        elif pts >= 2.0:
            code = 'self_use'
            summary = f'{slot_label} — 약 {pts:g}포인트 (내수용 추천 · 4포인트 이상부터 고가 형성)'
            warn = f'유효옵 약 {pts:g}포인트 — 4~5포인트 상급 반지와 시세 차이 큼'
        else:
            code = 'charsi_hint'
            summary = f'{slot_label} — 유효옵 부족 (약 {pts:g}포인트 · 내수/환 참고)'
            warn = '유효옵 부족 — 시세 형성 어려움'

    elif slot_key == 'gloves':
        if ias >= 20:
            reasons.append(('충족', '공속 20% 필수 컷라인 충족'))
        else:
            reasons.append(('미달', f'공속 20% 미달 (현재 {ias:g}% — 20공속 없으면 거래가 급락)'))
            missing_req.append(('ias', '공격 속도(공속)', '최대 20%', '레어/매직/크래프트 장갑 거래 필수 컷라인'))

        # Branch A: Crafted Blood / Melee Crushing Blow Gloves (no skills required!)
        if cb >= 7:
            reasons.append(('충족', f'크래프트 강타 확률 +{cb:g}% (최대 10% · 밀리 강타장갑 핵심)'))
            melee_bonus = int(str_v >= 10) + int(dex_v >= 10) + int(life >= 15) + int(ll >= 3) + int(tri_res >= 25) + int(sk >= 2)
            if ias >= 20 and cb >= 9 and melee_bonus >= 2:
                code = 'jackpot'
                summary = f'{slot_label} — 20공속 + 강타 {cb:g}% + 고스탯/생명력 (밀리 최상급 강타장갑)'
            elif ias >= 20 and (cb >= 8 or melee_bonus >= 1):
                code = 'tradeable'
                summary = f'{slot_label} — 20공속 + 강타 {cb:g}% 크래프트 강타장갑 (거래 가능)'
            else:
                code = 'self_use'
                summary = f'{slot_label} — 강타 {cb:g}% 보유이나 20공속 미달 (내수용)'
                warn = '강타 장갑 20공속 미달'
        else:
            # Branch B: Skill Gloves (Java / Bow / Martial Arts)
            if sk >= 2:
                reasons.append(('충족', f'스킬 +{sk:g} 충족'))
            else:
                reasons.append(('미달', f'2스킬 미달 (현재 +{sk:g} · 투창/활/무술 2스킬 기준)'))
                missing_req.append(('class_skills', '장갑 스킬(투창/활/무술)', '레어 +2 (매직 +3)', '스킬 장갑 필수 컷라인'))
            bonus_n = int(str_v >= 10) + int(dex_v >= 10) + int(ll >= 3 or ml >= 3) + int(tri_res >= 25) + int(mf >= 18)
            if sk >= 2 and ias >= 20:
                if sk >= 3 or bonus_n >= 2:
                    code = 'jackpot'
                    summary = f'{slot_label} — {sk:g}스킬 + 20공속 + 유효 스탯/저항 (거래 가치 높음)'
                else:
                    code = 'tradeable'
                    summary = f'{slot_label} — 2스킬 + 20공속 필수 컷라인 충족 (거래 가능)'
            elif ias >= 20 and bonus_n >= 2:
                code = 'self_use'
                summary = f'{slot_label} — 20공속은 있으나 2스킬/강타 미달 (내수용/안수 대용)'
                warn = '2스킬·강타 미달 — 2/20 장갑 시세와 차이 큼'
            else:
                code = 'charsi_hint'
                summary = f'{slot_label} — 2스킬·20공속 컷라인 미달 (내수/환 참고)'
                warn = '2스킬·20공속 필수 컷라인 미달'

    elif slot_key == 'boots':
        if frw >= 30:
            reasons.append(('충족', '달려 30% 핵심 컷라인 충족'))
        else:
            reasons.append(('미달', f'달려 30% 미달 (현재 {frw:g}%)'))
            missing_req.append(('frw', '달리기/걷기 속도', '최대 30%', '레어 부츠 핵심 컷라인 (30달려)'))
        res_cnt = sum(1 for k in ('fire_res', 'cold_res', 'light_res') if vals.get(k, 0) >= 20)
        if tri_res >= 90 and res_cnt >= 3:
            reasons.append(('충족', f'삼중 저항 합계 {tri_res:g}% (3줄 모두 20%+ · 최상급)'))
        elif tri_res >= 70 and res_cnt >= 2:
            reasons.append(('충족', f'이중/삼중 저항 합계 {tri_res:g}% ({res_cnt}줄)'))
        else:
            reasons.append(('미달', f'화/냉/번 저항 합계 {tri_res:g}% (거래 기준 보통 80~100%+ 삼중 저항)'))
        if fhr >= 10:
            reasons.append(('가산점', '패힛 10% 보유 (부츠 최상급 보조옵)'))
        if mf >= 20 or gf >= 60:
            reasons.append(('가산점', f'매찬/골찬 보강 (매찬 {mf:g}% / 골찬 {gf:g}%)'))
        if dex_v >= 7:
            reasons.append(('가산점', f'민첩 +{dex_v:g} (부츠 최대 9)'))

        extra_good = int(fhr >= 10) + int(mf >= 20 or gf >= 60) + int(dex_v >= 7)
        if frw >= 30 and res_cnt >= 3 and tri_res >= 90:
            code = 'jackpot'
            summary = f'{slot_label} — 30달려 + 삼중 저항 합 {tri_res:g}% (거래 가치 높음)'
        elif (frw >= 30 and tri_res >= 70) or (res_cnt >= 3 and tri_res >= 95 and (frw >= 20 or extra_good >= 2)):
            code = 'tradeable'
            summary = f'{slot_label} — 초고 삼중 저항({tri_res:g}%) + 유효옵 조합 (거래 가능 · 달려 유무 시세 확인)'
            if frw < 30:
                warn = f'30달려 미달(현재 {frw:g}%) — 30달려 삼중저항 부츠 대비 시세 차이 있음'
        elif res_cnt >= 3 and tri_res >= 80:
            code = 'self_use'
            summary = f'{slot_label} — 삼중 저항({tri_res:g}%) 우수하나 달려 미달 (내수용/저가 거래)'
            warn = '30달려 미달 — 30달려 삼중저항 부츠와 시세 차이 큼'
        elif frw >= 20 and tri_res >= 45:
            code = 'self_use'
            summary = f'{slot_label} — 저항 합계/달려 컷라인 다소 부족 (내수용 추천)'
            warn = '30달려·삼중저항 컷라인 미달 — 상급 부츠와 시세 차이 큼'
        else:
            code = 'charsi_hint'
            summary = f'{slot_label} — 30달려 및 다중 저항 미달 (내수/환 참고)'
            warn = '30달려·삼중저항 미달'

    elif slot_key == 'grand_charm':
        if sk >= 1:
            reasons.append(('충족', '직업/트리 스킬 +1 (스킬참)'))
            if life >= 35:
                code = 'jackpot'
                reasons.append(('가산점', f'고급 피참 생명력 +{life:g} (최대 45 중 {int(round(life/45*100))}%)'))
                summary = f'{slot_label} — 스킬 +1 / 생명력 +{life:g} 고급 피참 (거래 가치 높음)'
            elif life >= 20 or fhr >= 12 or frw >= 7:
                code = 'tradeable'
                reasons.append(('가산점', f'유효 접미사 보유 (생명 {life:g} / 패힛 {fhr:g}% / 달려 {frw:g}%)'))
                summary = f'{slot_label} — 스킬 +1 + 유효 접미사 (거래 가능)'
            else:
                code = 'tradeable'
                summary = f'{slot_label} — 무옵/저옵 스킬참 (기본 스킬참 시세 · 피참 대비 저가)'
                warn = '무옵/저피 스킬참 — 35+ 피참 시세와 차이 큼'
        elif max_dmg >= 9 and ar >= 45 and (life >= 25 or frw >= 7 or fhr >= 12 or gf >= 30):
            code = 'jackpot' if (max_dmg >= 10 and (life >= 35 or frw >= 7 or fhr >= 12)) else 'tradeable'
            reasons.append(('충족', f'맥어레 복합 그랜드참 (최대 피해 {max_dmg:g} / 명중 {ar:g} / 생명 {life:g} · 달려 {frw:g}% · 패힛 {fhr:g}%)'))
            summary = f'{slot_label} — {max_dmg:g}맥/{ar:g}어레 핵심 전투 그랜드참 (거래 가치 높음)'
        elif all_res >= 13 or (max_dmg >= 10 and ar >= 50) or (ar >= 50 and life >= 30) or gf >= 35:
            code = 'tradeable'
            reasons.append(('충족', '비-스킬참 고옵션 (올레/맥어레/골찬)'))
            summary = f'{slot_label} — 유효 고옵션 거대 부적 (거래소 시세 확인)'
        else:
            code = 'self_use'
            reasons.append(('주의', '스킬 +1 또는 핵심 맥어레/올레/골찬 옵션 미확인'))
            summary = f'{slot_label} — 핵심 접사 부족 (내수용/시세 확인 필요)'

    elif slot_key == 'small_charm':
        max_ar_top = max_dmg >= 3 and ar >= 12 and (life >= 14 or frw >= 3 or fhr >= 5 or mf >= 5 or gf >= 8 or str_v >= 2 or dex_v >= 2)
        max_ar_mid = max_dmg >= 3 and ar >= 10
        hit_top = (
            max_ar_top
            or (life >= 18 and (mana >= 14 or all_res >= 4 or max_single_res >= 10))
            or (all_res >= 5 and (mf >= 5 or frw >= 3 or fhr >= 5 or life >= 15 or gf >= 8))
            or (mf >= 7 and (all_res >= 4 or mana >= 12 or max_single_res >= 10))
            or ((frw >= 3 or fhr >= 5) and (all_res >= 4 or max_single_res >= 10 or mana >= 15))
        )
        hit_mid = max_ar_mid or life >= 18 or all_res >= 4 or mf >= 7 or max_single_res >= 10 or (gf >= 10 and (all_res >= 3 or max_single_res >= 8 or ar >= 20))
        if hit_top:
            code = 'jackpot'
            reasons.append(('충족', '스몰참 최상급 복합 유효옵 조합 (맥어레+속도/피 · 피마나 · 올레복합 · 달려/패힛레지)'))
            summary = f'{slot_label} — 최상급 복합 옵션 스몰참 (거래 가치 높음)'
        elif hit_mid:
            code = 'tradeable'
            reasons.append(('충족', '거래 가능 스몰참 기준 충족 (3맥어레/20피/5올레/7매찬/11단일레지)'))
            summary = f'{slot_label} — 기본 거래 가능 스몰참'
        else:
            code = 'self_use'
            reasons.append(('미달', '스몰참 주요 기준(3맥어레/20피/5올레/7매찬/11단일레지) 미달'))
            summary = f'{slot_label} — 주요 최대치 미달 (내수용 참고)'
            warn = '스몰참 상급 기준 미달'

    elif slot_key == 'jewel':
        if ias >= 15 and (ed >= 30 or max_dmg >= 12 or all_res >= 12 or max_single_res >= 25):
            code = 'jackpot'
            reasons.append(('충족', f'15공속 + 핵심 접두사 (증뎀 {ed:g}% / 맥뎀 {max_dmg:g} / 올레 {all_res:g} / 단일레지 {max_single_res:g}%)'))
            summary = f'{slot_label} — 15공속 복합 최상급 주얼 (거래 가치 높음)'
        elif (
            ed >= 35 or all_res >= 14 or max_dmg >= 20
            or (ias >= 15 and (ed >= 15 or max_dmg >= 8 or all_res >= 8 or max_single_res >= 15))
            or (fhr >= 7 and (str_v >= 7 or dex_v >= 7 or all_res >= 8 or max_single_res >= 24 or ed >= 25))
            or (ed >= 25 and (str_v >= 7 or dex_v >= 7 or max_dmg >= 10 or vals.get('min_dmg', 0) >= 8))
        ):
            code = 'tradeable'
            reasons.append(('충족', '주얼 주요 유효 옵션 충족 (15공속·고증뎀·고맥뎀·올레·7패힛 PVP)'))
            summary = f'{slot_label} — 거래 가능 주얼 구간'
        else:
            code = 'self_use'
            reasons.append(('미달', '15공속 복합 / 35+증뎀 / 14+올레 / 7패힛 복합 기준 미달'))
            summary = f'{slot_label} — 핵심 주얼 컷라인 미달 (크래프트 재료/내수용)'
            warn = '주얼 핵심 컷라인 미달'

    else:
        code = 'check_needed'
        reasons.append(('정보', '전용 컷라인 규칙이 없는 부위/종류입니다. 옵션별 수치와 거래소 매물을 직접 비교해 주세요.'))
        summary = f'{slot_label} — 세부 기준 미등록 부위 (판별 보류 · 거래소 직접 확인)'

    # Never-Charsi safeguard override!
    if safeguards and code in ('charsi_hint', 'self_use'):
        code = 'check_needed'
        reasons.append(('고가 보호', '특수 고가 조건이 감지되어 저가/환 판정을 보류했습니다. 반드시 시세를 확인하세요!'))
        summary = f'{slot_label} — 특수 고가 옵션 감지 (직접 시세 확인 필수)'
        warn = '특수 고가 옵션 감지 — 직접 시세 확인 필요'

    stats = _build_slot_stats(slot_key, item, vals, units, crafted=crafted, required_missing=missing_req)
    return Appraisal(code, *VERDICT_META[code], slot_label, summary, warn, reasons, safeguards, stats)
