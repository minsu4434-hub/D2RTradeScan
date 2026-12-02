"""Key price-driving roll extraction, listing similarity scoring, and comparable price summary."""
from collections import defaultdict
from dataclasses import dataclass
import re
from statistics import median

from model import LABELS, OPTIONS, SITES, compact, item_rolls, number, option_key
from game_data import NAMED, load_game

# Distinct skill-tree and class-skill rules (checked in order: specific trees BEFORE whole-class skills)
SKILL_TREE_RULES = (
    ('skill_warlock_eldritch', '기괴 기술', ('기괴', 'eldritch')),
    ('skill_warlock_demon', '악마 기술', ('악마기술', 'demonskills')),
    ('skill_warlock_chaos', '혼돈 기술', ('혼돈', 'chaosskills')),
    ('skill_sor_fire', '화염 기술', ('화염기술', 'fireskills')),
    ('skill_sor_ltng', '번개 기술', ('번개기술', 'lightningskills')),
    ('skill_sor_cold', '냉기 기술', ('냉기기술', 'coldskills')),
    ('skill_pal_combat', '성기사 전투', ('전투기술성기사', '전투기술팔라딘', 'combatskillspaladin')),
    ('skill_pal_off', '공격 오라', ('공격오라', 'offensiveauras')),
    ('skill_pal_def', '방어 오라', ('방어오라', 'defensiveauras')),
    ('skill_ama_bow', '활과 쇠뇌', ('활과쇠뇌', 'bowandcrossbow')),
    ('skill_ama_pass', '지속효과', ('지속효과', 'passiveandmagic')),
    ('skill_ama_jav', '창과 투창', ('창과투창', 'javelinandspear')),
    ('skill_asn_trap', '덫 기술', ('덫기술', '덫암살자', 'traps')),
    ('skill_asn_shadow', '그림자 단련', ('그림자단련', 'shadowdisciplines')),
    ('skill_asn_ma', '무술', ('무술', 'martialarts')),
    ('skill_nec_curse', '저주', ('저주', 'curses')),
    ('skill_nec_pb', '독과 뼈', ('독과뼈', 'poisonandbone')),
    ('skill_nec_sum', '강령 소환', ('소환기술강령', '소환기술네크', 'summoningskillsnecromancer')),
    ('skill_bar_combat', '야만 전투', ('전투기술야만', '전투기술바바', 'combatskillsbarbarian')),
    ('skill_bar_warcries', '함성', ('함성기술', '함성야만', '함성바바', 'warcries')),
    ('skill_bar_mastery', '전투 숙련', ('전투숙련', 'combatmasteries', 'masteries')),
    ('skill_dru_sum', '드루 소환', ('소환기술드루', 'summoningskillsdruid')),
    ('skill_dru_shape', '변신 기술', ('변신기술', 'shapeshifting')),
    ('skill_dru_elem', '원소 기술', ('원소기술', 'elementalskills', 'elemental')),
)

CLASS_SKILL_RULES = (
    ('class_skills_warlock', '악마술사 스킬', ('악마술사', 'warlock')),
    ('class_skills_sor', '원소술사 스킬', ('원소술사', '소서리스', 'sorceress')),
    ('class_skills_pal', '성기사 스킬', ('성기사', '팔라딘', 'paladin')),
    ('class_skills_nec', '강령술사 스킬', ('강령술사', '네크로맨서', 'necromancer')),
    ('class_skills_dru', '드루이드 스킬', ('드루이드', 'druid')),
    ('class_skills_bar', '야만용사 스킬', ('야만용사', '바바리안', 'barbarian')),
    ('class_skills_asn', '암살자 스킬', ('암살자', '어쌔신', 'assassin')),
    ('class_skills_ama', '아마존 스킬', ('아마존', 'amazon')),
)

INDIVIDUAL_SKILL_EXCLUSIONS = ('전투의함성', 'battlecry', '전투지시', 'battleorders', '전투명령', 'battlecommand')
ALL_SKILL_KEYS = frozenset([k for k, _, _ in SKILL_TREE_RULES] + [k for k, _, _ in CLASS_SKILL_RULES] + ['class_skills'])
CANONICAL_CHECK_ALIASES = {
    'item_fasterattackrate': 'ias',
    'item_fastercastrate': 'fcr',
    'item_fasterhitrecovery': 'fhr',
    'item_fastermovevelocity': 'frw',
    'item_normaldamage': 'dmg',
    'item_magicbonus': 'mf',
    'item_goldbonus': 'gf',
    'item_crushingblow': 'cb',
    'class_sor': 'class_skills_sor',
    'class_pal': 'class_skills_pal',
    'class_ama': 'class_skills_ama',
    'class_asn': 'class_skills_asn',
    'class_nec': 'class_skills_nec',
    'class_bar': 'class_skills_bar',
    'class_dru': 'class_skills_dru',
    'class_warlock': 'class_skills_warlock',
}


def class_skill_key(text, context=''):
    """Return a specific skill-tree key (e.g. 'skill_sor_ltng') or class-skill key (e.g. 'class_skills_sor')."""
    blob = re.sub(r'[+\-−]?\d+', '', compact(text))
    if any(ex in blob for ex in INDIVIDUAL_SKILL_EXCLUSIONS):
        return f'staffmod:{blob}'
    for key, _, needles in SKILL_TREE_RULES:
        if any(n in blob for n in needles):
            return key
    for key, _, needles in CLASS_SKILL_RULES:
        if any(n in blob for n in needles):
            return key
    if context:
        cblob = re.sub(r'[+\-−]?\d+', '', compact(context))
        for key, _, needles in SKILL_TREE_RULES:
            if any(n in cblob for n in needles):
                return key
        for key, _, needles in CLASS_SKILL_RULES:
            if any(n in cblob for n in needles):
                return key
    return 'class_skills'


def is_skill_key(key):
    return key in ALL_SKILL_KEYS or key.startswith(('skill_', 'class_skills'))


ROLL_WEIGHTS = {
    'skills': 3.6, 'class_skills': 3.5, 'dmg': 3.5, 'fcr': 3.4, 'aura': 3.5,
    'oskill': 3.2, 'oskill:Battle Orders': 3.5,
    **{k: 3.5 for k, _, _ in SKILL_TREE_RULES},
    **{k: 3.5 for k, _, _ in CLASS_SKILL_RULES},
    'sockets': 3.2, 'bonus_def': 3.2, '@res': 3.1, 'cb': 3.0,
    'ias': 3.0, 'mf': 3.0, 'ed': 3.0, 'dr': 3.0, 'max_dmg': 2.8, 'min_dmg': 2.2,
    'passive_ltng_pierce': 3.5, 'passive_cold_pierce': 3.5, 'passive_fire_pierce': 3.5,
    'passive_ltng_mastery': 3.0, 'passive_cold_mastery': 3.0, 'passive_fire_mastery': 3.0,
    'life': 2.7, 'frw': 2.6, 'str': 2.5, 'edef': 2.5, 'dex': 2.4,
    'cold_res': 2.4, 'fire_res': 2.4, 'light_res': 2.4, 'poison_res': 2.2,
    'vit': 2.2, 'max_res': 2.2, 'fhr': 2.1,
    'def': 2.0, 'gf': 1.8, 'mana': 1.7, 'ar': 1.6,
    'lifedrainmindam': 1.7, 'manadrainmindam': 1.5,
    'heal_kill': 0.9, 'mana_kill': 0.8, 'passive_pois_pierce': 1.0,
    'flat_dr': 1.0, 'magic_damage_reduction': 1.0, 'energy': 0.8,
}

SHORT_LABELS = {
    'ias': '공속', 'dmg': '피해', 'max_dmg': '최대 피해', 'min_dmg': '최소 피해', 'cb': '강타',
    'fcr': '패캐', 'mf': '매찬', 'gf': '골찬',
    '@res': '올레', 'ed': '증뎀', 'edef': '방증', 'bonus_def': '추방', 'def': '방어',
    'dr': '피감', 'fhr': '패힛', 'frw': '달려', 'ar': '명중', 'life': '생명',
    'mana': '마나', 'str': '힘', 'dex': '민첩', 'vit': '활력', 'energy': '마력',
    'sockets': '홈', 'skills': '올스킬', 'class_skills': '직업스킬', 'aura': '오라',
    'oskill:Battle Orders': '전투 지시(BO)',
    **{k: lbl for k, lbl, _ in SKILL_TREE_RULES},
    **{k: lbl for k, lbl, _ in CLASS_SKILL_RULES},
    'heal_kill': '적처생', 'mana_kill': '적처마', 'flat_dr': '물피감',
    'magic_damage_reduction': '마피감',
    'passive_pois_pierce': '독깎', 'passive_ltng_pierce': '라깎',
    'passive_cold_pierce': '냉깎', 'passive_fire_pierce': '화깎',
    'passive_ltng_mastery': '라피', 'passive_cold_mastery': '냉피', 'passive_fire_mastery': '화피',
    'cold_res': '냉저', 'fire_res': '화저', 'light_res': '번저', 'poison_res': '독저',
    'lifedrainmindam': '라흡', 'manadrainmindam': '마흡',
}

SIGNED_MAGNITUDE_KEYS = frozenset((
    'passive_pois_pierce', 'passive_ltng_pierce', 'passive_cold_pierce', 'passive_fire_pierce',
))

IGNORED_NON_ROLL = frozenset(('level', 'durability', 'qty', '한손피해', '양손피해', '투척피해'))


@dataclass(frozen=True)
class KeyRoll:
    key: str
    label: str
    value: float
    low: float | None
    high: float | None
    unit: str
    weight: float

    @property
    def pct(self):
        if self.low is None or self.high is None or self.high <= self.low:
            return None
        v = abs(self.value) if self.key in SIGNED_MAGNITUDE_KEYS else self.value
        return max(0.0, min(1.0, (v - self.low) / (self.high - self.low)))

    def fmt_value(self):
        v = self.value
        if self.key in SIGNED_MAGNITUDE_KEYS and v > 0:
            return f'-{v:g}{self.unit}'
        return f'{v:g}{self.unit}'


@dataclass(frozen=True)
class MatchScore:
    similarity: int | None
    matched_count: int
    total_key: int
    same_base: bool | None
    roll_text: str
    tier_note: str = ''


def short_label(key, fallback=''):
    if key in SHORT_LABELS:
        return SHORT_LABELS[key]
    if key in OPTIONS:
        return OPTIONS[key][0]
    return fallback or key


def _canonical_specs(item):
    rolls = item_rolls(item)
    if rolls:
        return rolls
    if item.kind in NAMED:
        game = load_game()
        ident = game.identity_for(item.kind, item.ko, item.en)
        if ident:
            bcode = game.base_code(item.base.split('/')[0].strip()) if item.base else ''
            specs = {s.key: s for s in game.specs(ident, bcode, item.sockets) if not s.fixed}
            if specs:
                return specs
    return None


def _item_option_map(item):
    """Map canonical keys to observed numeric values from item.options and option_checks."""
    values = {}
    units = {}
    for row in item.options:
        if len(row) < 2:
            continue
        label, raw_val = row[0], row[1]
        unit = row[2] if len(row) > 2 else ''
        val = number(raw_val)
        if val is None or '캐릭터 레벨에 비례' in label or 'Based on Character Level' in label:
            continue
        c = compact(label)
        low = label.casefold()
        if c.startswith('적의독저항') or 'enemy poison resistance' in low:
            k = 'passive_pois_pierce'
        elif c.startswith('적의번개저항') or 'enemy lightning resistance' in low:
            k = 'passive_ltng_pierce'
        elif c.startswith('적의냉기저항') or 'enemy cold resistance' in low:
            k = 'passive_cold_pierce'
        elif c.startswith('적의화염저항') or 'enemy fire resistance' in low:
            k = 'passive_fire_pierce'
        elif '번개기술피해' in c or 'lightning skill damage' in low:
            k = 'passive_ltng_mastery'
        elif '냉기기술피해' in c or 'cold skill damage' in low:
            k = 'passive_cold_mastery'
        elif '화염기술피해' in c or 'fire skill damage' in low:
            k = 'passive_fire_mastery'
        elif '독기술피해' in c or 'poison skill damage' in low:
            k = 'passive_pois_mastery'
        elif c == '추가방어력' or (low.startswith('+') and 'defense' in low and '%' not in low):
            k = 'bonus_def'
        elif c == '적처치시생명력':
            k = 'heal_kill'
        elif c == '적처치시마나':
            k = 'mana_kill'
        elif '전투지시' in c or 'battle orders' in low:
            k = 'oskill:Battle Orders'
        elif '전투명령' in c or 'battle command' in low:
            k = 'oskill:Battle Command'
        elif '전투의함성' in c or 'battle cry' in low:
            k = 'oskill:Battle Cry'
        elif (
            (('기술' in c and ('전용' in c or '레벨' in c or c.endswith('기술') or '기술+' in label or '기술 +' in label))
             or ('skill' in low and 'all skills' not in low and 'skill damage' not in low)
             or any(t in c for t in ('공격오라', '방어오라', '함성', '저주', '무술', '그림자단련', '전투숙련', '독과뼈', '창과투창', '활과쇠뇌', '지속효과', '변신기술', '덫'))
             or any(t in low for t in ('traps (', 'curses (', 'warcries (', 'martial arts (', 'shadow disciplines (', 'offensive auras (', 'defensive auras (')))
            and not c.startswith('모든기술')
        ):
            k = class_skill_key(label, item.raw)
        elif '생명력흡수' in c or 'life stolen' in low:
            k = 'lifedrainmindam'
        elif '마나흡수' in c or 'mana stolen' in low:
            k = 'manadrainmindam'
        elif c.startswith(('필요힘', '필요민첩', '대상의', '악마에게', '언데드에게', '한손피해', '양손피해')):
            continue
        else:
            k = option_key(label)
        k = CANONICAL_CHECK_ALIASES.get(k, k)
        if is_skill_key(k):
            values[k] = max(values.get(k, 0.0), val)
        else:
            values.setdefault(k, val)
        units.setdefault(k, unit)
    # Only fall back to option_checks when item.options is empty AND item has no raw OCR text (deliberate deletion stays empty!)
    if not item.options and not item.raw:
        for k, rec in (item.option_checks or {}).items():
            if rec.get('status') == 'variable' and rec.get('value') is not None:
                ck = CANONICAL_CHECK_ALIASES.get(k, k)
                values[ck] = float(rec['value'])
                units.setdefault(ck, rec.get('unit', ''))
    return values, units


def item_key_rolls(item):
    """Return price-driving KeyRoll list for the scanned item, sorted by importance."""
    values, units = _item_option_map(item)
    specs = _canonical_specs(item)
    out = []
    seen = set()
    if specs:
        for key, spec in specs.items():
            ck = CANONICAL_CHECK_ALIASES.get(key, key)
            val = values.get(ck)
            if val is None:
                val = values.get(key)
            if val is None:
                opt_k = option_key(spec.label)
                if opt_k != 'dmg' or ck == 'dmg':
                    val = values.get(opt_k)
            if val is None:
                continue
            w = ROLL_WEIGHTS.get(ck, ROLL_WEIGHTS.get(key, 1.5))
            out.append(KeyRoll(ck, short_label(ck, spec.label), val, float(spec.low), float(spec.high), spec.unit or units.get(ck, ''), w))
            seen.add(ck)
    # Include armor total defense if unique/set armor has no other variable rolls (e.g. Shako 98-141)
    if item.kind in ('unique', 'set') and not out and 'def' in values:
        out.append(KeyRoll('def', short_label('def'), values['def'], None, None, '', ROLL_WEIGHTS['def']))
        seen.add('def')
    # For rare/magic/charm/jewel/other, use observed numeric stats directly
    if item.kind not in NAMED:
        non_def_count = sum(1 for k in values if k not in seen and k not in IGNORED_NON_ROLL and k != 'def' and not k.startswith(('필요', '착용')))
        for k, val in values.items():
            if k in seen or k in IGNORED_NON_ROLL or k.startswith(('필요', '착용')):
                continue
            if k == 'def' and non_def_count >= 2:
                continue
            w = ROLL_WEIGHTS.get(k, 1.2)
            out.append(KeyRoll(k, short_label(k), val, None, None, units.get(k, ''), w))
            seen.add(k)
    out.sort(key=lambda r: (-r.weight, r.key))
    return out


def roll_grade(key_rolls):
    """Compute weighted perfection percentage (0-100) and Korean tier label."""
    num = den = 0.0
    for kr in key_rolls:
        p = kr.pct
        if p is not None:
            num += p * kr.weight
            den += kr.weight
    if den <= 0:
        return None, ''
    pct = round(100 * num / den)
    tier = '으뜸급' if pct >= 90 else ('최상급' if pct >= 75 else ('상급' if pct >= 55 else ('중급' if pct >= 35 else '하급')))
    return pct, tier


def _listing_val(listing, key):
    opts = listing.options or {}
    if key in opts:
        return number(opts[key])
    # Check common aliases stored in listing.options
    alt = {
        'ias': ('item_fasterattackrate',),
        'fcr': ('item_fastercastrate',),
        'fhr': ('item_fasterhitrecovery',),
        'frw': ('item_fastermovevelocity',),
        'mf': ('item_magicbonus',),
        'gf': ('item_goldbonus',),
        'dmg': ('item_normaldamage',),
        'cb': ('item_crushingblow',),
        'oskill:Battle Orders': ('oskill', '전투지시'),
        'passive_pois_pierce': ('적의독저항',),
        'bonus_def': ('추가방어력',),
        'heal_kill': ('적처치시생명력',),
    }.get(key, ())
    for a in alt:
        if a in opts:
            return number(opts[a])
    return None


def format_listing_rolls(listing, key_rolls):
    """Build concise Korean roll summary from listing.options (works for both Traderie & ChaosCube)."""
    parts = []
    seen = set()
    # First show rolls matching the scanned item's key rolls (in importance order)
    for kr in key_rolls:
        v = _listing_val(listing, kr.key)
        if v is None:
            continue
        seen.add(kr.key)
        disp = f'-{abs(v):g}{kr.unit}' if (kr.key in SIGNED_MAGNITUDE_KEYS and v != 0) else f'{v:g}{kr.unit}'
        parts.append(f'{kr.label} {disp}')
        if len(parts) >= 6:
            break
    # Also surface notable extra stats on the listing itself (e.g. sockets/life/str/res on rare items)
    if len(parts) < 6:
        pct_keys = ('ias', 'fcr', 'mf', 'gf', 'ed', 'edef', 'dr', 'fhr', 'frw', 'cold_res', 'fire_res', 'light_res', 'poison_res', 'passive_pois_pierce', 'lifedrainmindam', 'manadrainmindam')
        skip = {'ethereal', 'superior', 'level', 'durability', 'qty', 'def'}
        if listing.kind in NAMED:
            skip.add('sockets')
        candidates = []
        for k, v in (listing.options or {}).items():
            if k in seen or k in skip:
                continue
            if k not in ROLL_WEIGHTS:
                continue
            nv = number(v)
            if nv is None or nv == 0:
                continue
            candidates.append((ROLL_WEIGHTS[k], k, nv))
        candidates.sort(reverse=True)
        for _, k, nv in candidates[:6 - len(parts)]:
            unit = '%' if k in pct_keys else ''
            parts.append(f'{short_label(k)} {nv:g}{unit}')
    return ' · '.join(parts)


def score_listing(listing, item, key_rolls):
    """Score how close a listing's key rolls and traits are to the scanned item (0-100), enforcing tier/breakpoint caps."""
    from appraisal import listing_tier_gap
    roll_text = format_listing_rolls(listing, key_rolls)
    tier_gap = listing_tier_gap(listing, item)
    tier_note = tier_gap.reason if tier_gap else ''
    same_base = None
    if item.kind == 'runeword' and item.base:
        my_bases = {compact(s) for s in item.base.split('/') if compact(s)}
        if listing.base:
            same_base = compact(listing.base) in my_bases
        elif listing.names:
            same_base = any(compact(n) in my_bases for n in listing.names)
    if not key_rolls:
        if same_base is True:
            base_score = min(85, tier_gap.cap) if tier_gap else 85
            return MatchScore(base_score, 0, 0, True, roll_text, tier_note=tier_note)
        return MatchScore(None, 0, 0, same_base, roll_text, tier_note=tier_note)
    # Reject explicitly incompatible class/tree skills (e.g. Cold vs Lightning GC, Amazon vs Assassin gloves)
    my_skills = {kr.key for kr in key_rolls if is_skill_key(kr.key)}
    l_skills = {k for k, v in (listing.options or {}).items() if is_skill_key(k) and (number(v) or 0) > 0}
    if my_skills and l_skills and not (my_skills & l_skills):
        return MatchScore(None, 0, len(key_rolls), same_base, roll_text, tier_note='다른 직업/트리 스킬')
    sim_num = sim_den = 0.0
    matched = 0
    matched_major = False
    has_major = any(kr.weight >= 2.5 for kr in key_rolls)
    for kr in key_rolls:
        lv = _listing_val(listing, kr.key)
        if lv is None:
            continue
        matched += 1
        if kr.weight >= 2.5:
            matched_major = True
        mv = abs(kr.value) if kr.key in SIGNED_MAGNITUDE_KEYS else kr.value
        cv = abs(lv) if kr.key in SIGNED_MAGNITUDE_KEYS else lv
        if kr.low is not None and kr.high is not None and kr.high > kr.low:
            span = kr.high - kr.low
        else:
            span = max(abs(mv), 10.0)
        dist = abs(cv - mv) / max(span, 1.0)
        stat_sim = max(0.0, 1.0 - dist)
        sim_num += stat_sim * kr.weight
        sim_den += kr.weight
    if sim_den <= 0:
        return MatchScore(None, 0, len(key_rolls), same_base, roll_text, tier_note=tier_note)
    total_w = sum(kr.weight for kr in key_rolls)
    coverage = (sim_den / total_w) if total_w > 0 else 1.0
    # Named items with multiple major price-driving rolls require at least one major roll and adequate coverage.
    if item.kind in NAMED and has_major and (not matched_major or coverage < 0.35):
        return MatchScore(None, matched, len(key_rolls), same_base, roll_text, tier_note=tier_note)
    score = 100.0 * (sim_num / sim_den)
    if len(key_rolls) >= 2 and coverage < 1.0:
        if item.kind in NAMED:
            score *= (0.70 + 0.30 * coverage)
        else:
            score *= (0.55 + 0.45 * coverage)
    if has_major and not matched_major:
        score = min(score, 75.0)
    # Apply gentle tie-breaking adjustments for different runeword base or ethereal mismatch
    if same_base is False:
        score = max(0.0, score - 12.0)
    if 'ethereal' in (listing.options or {}) and bool(listing.options['ethereal']) != bool(item.ethereal):
        score = max(0.0, score - 15.0)
    # Hard-cap similarity when listing and item sit on different price-cliff tiers (e.g. 2os vs 0os, 35 FCR vs 32 FCR, 20 FCR vs none)
    if tier_gap is not None:
        score = min(score, float(tier_gap.cap))
    return MatchScore(int(round(score)), matched, len(key_rolls), same_base, roll_text, tier_note=tier_note)


def summarize_prices(rows, item, key_rolls, scores):
    """Build two concise Korean summary lines: (my_item_line, price_estimate_line)."""
    # Line 1: My scanned item's key rolls and grade
    name = item.ko or item.en or '아이템'
    base_ko = item.base.split('/')[0].strip() if item.base else ''
    if item.kind in ('rare', 'magic') and base_ko:
        rk = '레어' if item.kind == 'rare' else '매직'
        head = f'{rk} {base_ko} ({name})' if compact(base_ko) != compact(name) else f'{rk} {base_ko}'
    else:
        head = f'{name} ({base_ko})' if base_ko and compact(base_ko) != compact(name) else name
    if item.ethereal:
        head = '[무형] ' + head
    if key_rolls:
        bits = []
        for kr in key_rolls[:7]:
            rng = f' ({kr.low:g}~{kr.high:g})' if (kr.low is not None and kr.high is not None) else ''
            bits.append(f'{kr.label} {kr.fmt_value()}{rng}')
        pct, tier = roll_grade(key_rolls)
        grade_s = f'  ·  핵심 옵션 {tier} ({pct}%)' if pct is not None else ''
        my_line = f'내 아이템  ·  {head}   |   ' + ' · '.join(bits) + grade_s
    else:
        my_line = f'내 아이템  ·  {head}'

    if not rows:
        return my_line, '조회된 매물이 없어 시세를 추정할 수 없습니다.'

    # Pick comparable listings (similarity >= 70 first, else >= 50, else all priced)
    sim_rows = [r for r in rows if (sc := scores.get((r.site, r.id))) and sc.similarity is not None and sc.similarity >= 70]
    threshold = 70
    if not sim_rows:
        sim_rows = [r for r in rows if (sc := scores.get((r.site, r.id))) and sc.similarity is not None and sc.similarity >= 50]
        threshold = 50
    pool = sim_rows or rows
    scope_label = f'비슷한 매물 {len(sim_rows)}건 (유사도 {threshold}%+)' if sim_rows else f'전체 매물 {len(rows)}건 기준'

    # Summarize numeric CP prices by (season, mode, side, completed) so buy offers and sell asks never mix
    cp_buckets = defaultdict(list)
    tr_quotes = []
    for r in pool:
        if r.price is not None and r.currency != 'unknown':
            side_lbl = f' {LABELS[r.side]}' if r.side in ('buy', 'sell') else ''
            tag = f'{LABELS[r.season]} {LABELS[r.mode]}{side_lbl}' + (' 완료' if r.completed else '')
            cp_buckets[(tag, r.currency)].append(r.price)
        elif r.site == 'traderie' and r.price_raw:
            sc = scores.get((r.site, r.id))
            sim_tag = f' ({sc.similarity}%)' if sc and sc.similarity is not None else ''
            tr_quotes.append((sc.similarity if sc and sc.similarity is not None else -1, f'{r.price_raw}{sim_tag}'))

    parts = [scope_label]
    for (tag, cur), vals in sorted(cp_buckets.items(), key=lambda kv: -len(kv[1]))[:3]:
        med = median(vals)
        lo, hi = min(vals), max(vals)
        if len(vals) == 1:
            parts.append(f'{tag} {med:,.0f} {cur} (1건)')
        else:
            parts.append(f'{tag} 중앙값 {med:,.0f} {cur} ({lo:,.0f}~{hi:,.0f}, {len(vals)}건)')
    if tr_quotes:
        tr_quotes.sort(key=lambda x: -x[0])
        top_q = ' / '.join(q for _, q in tr_quotes[:3])
        parts.append(f'트레더리 호가 {top_q}')

    if item.kind == 'runeword' and base_ko:
        same_b = sum(1 for r in pool if (sc := scores.get((r.site, r.id))) and sc.same_base is True)
        if same_b == 0:
            parts.append(f"같은 베이스({base_ko}) 매물 없음 · 타 베이스 참고가")
        else:
            parts.append(f"같은 베이스({base_ko}) {same_b}건 포함")

    from appraisal import appraise_item
    appr = appraise_item(item)
    if appr.short_warning:
        parts.append(f'⚠ {appr.short_warning} (아이템 판별 탭 확인)')

    return my_line, '  |  '.join(parts)
