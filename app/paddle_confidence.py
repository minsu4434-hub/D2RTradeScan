"""Conservative display-only confidence for PP-OCRv5 Korean tooltips."""
from collections import Counter
import re

from game_data import NAMED, token
from model import compact
from ocr_rows import PALETTE, clean_header, is_boundary, rune_sequence


def assess(item, dictionary, evidence):
    """Never promote or rewrite an identity. Count whole-image views, not row retries."""
    no = {'reason': 'legacy_not_high'}
    if item.confidence != '높음':
        return no
    name = compact(item.ko)
    game = dictionary.game
    groups = evidence.get('evidence', [])
    if not name or not groups or not re.search('[가-힣]', item.ko):
        return {'reason': 'no_korean_header_evidence'}
    kind = item.kind
    if kind in NAMED:
        # Do not treat compatibility/search aliases as exact canonical identities.
        matches = game.names.get(token(item.ko), ())
        if not any(ident[0] == kind and compact(ident[1]) == name for ident in matches):
            return {'reason': 'not_canonical_named_title'}
    elif kind in ('base', 'rune'):
        code = game.base_code(item.ko)
        if not code or game.all_bases[code][0] != kind:
            return {'reason': 'not_exact_game_base'}
    elif kind not in ('rare', 'magic', 'jewel', 'charm'):
        return {'reason': 'unsupported_kind'}

    # Anchor on the first observed title row; a base subtitle or rune recipe is
    # not independent proof of the elected title. Ignore targeted row retries
    # and the fused title: count only the already observed whole-image views.
    top = groups[0]['reads']
    votes = Counter()
    tones = Counter()
    by_view = {}
    for raw, box, view, tone in top:
        if view >= 5 or not re.search('[가-힣]', raw) or is_boundary(raw):
            continue
        title = clean_header(raw)
        key = compact(title)
        if key:
            by_view.setdefault(view, []).append((key, tone, box[2] - box[0]))
    for alternatives in by_view.values():
        # Det can split the title; a short exact base fragment must not outvote
        # a longer observed title. Select the widest detection in each view.
        key, tone, _ = max(alternatives, key=lambda row: row[2])
        votes[key] += 1
        if key == name and tone in PALETTE:
            tones[tone] += 1
    same = votes[name]
    runner = max((count for key, count in votes.items() if key != name), default=0)
    features = dict(exact_views=same, runner_views=runner, exact_tones=dict(tones))
    if same < 3 or same - runner < 2:
        return dict(reason='insufficient_exact_title_margin', **features)
    valid_colors = sum(n for tone, n in tones.items() if kind in PALETTE[tone])
    if sum(tones.values()) != valid_colors or (kind not in ('base',) and not valid_colors):
        return dict(reason='missing_or_conflicting_title_color', **features)
    if kind in ('unique', 'runeword'):
        # Gold is shared. If kind is ambiguous by name, demand an observed
        # rune sequence for runewords; do not label unique on conflicting runes.
        recipes = {seq for group in groups[1:4] for raw, _, view, _ in group['reads']
                   if view < 5 and (seq := rune_sequence(raw, game))}
        ambiguous = len({ident[0] for ident in matches}) > 1
        if (kind == 'unique' and (recipes or ambiguous) or kind == 'runeword'
                and (any(compact(seq[1]) != name for seq in recipes) or (ambiguous and not recipes))):
            return dict(reason='gold_kind_not_corroborated', **features)
    return dict(reason='exact_title_and_kind_supported', **features)


def apply_confidence(item, dictionary, diagnostics):
    info = assess(item, dictionary, diagnostics)
    keep = info['reason'] == 'exact_title_and_kind_supported'
    old = item.confidence
    if old == '높음' and not keep:
        item.confidence = '보통'
    diagnostics['confidence_gate'] = dict(previous=old, current=item.confidence, **info)
    return item
