// D2R 시세검색 (Rust + Tauri v2) — Vanilla JS UI Controller
'use strict';

const invoke = window.__TAURI__?.core?.invoke;
const tauriListen = window.__TAURI__?.event?.listen;

// Mobile (Android WebView): camera/gallery input instead of clipboard/drag-drop, touch crop, no pin.
// Confirmed again from `cmd_bootstrap().platform`; UA check applies the layout before first paint.
const IS_MOBILE = /Android|iPhone|iPad/i.test(navigator.userAgent);
if (IS_MOBILE) document.documentElement.classList.add('is-mobile');
// Live check (bootstrap may add `is-mobile` later from platform === 'android'); desktop never matches.
const isMobileUi = () => document.documentElement.classList.contains('is-mobile');

const LABELS = {
  traderie: '트레더리', chaoscube: '카오스큐브',
  all: '전체', both: '둘 다', buy: '구매', sell: '판매',
  ladder: '래더', nonladder: '비래더', sc: '소프트코어', hc: '하드코어',
  pc: 'PC', ps: 'PlayStation', xbox: 'Xbox', switch: 'Switch',
  multi: '복수 기기', unknown: '미표기',
  unique: '유니크', set: '세트', runeword: '룬워드', rune: '룬',
  base: '재료', charm: '부적', jewel: '주얼', rare: '레어', magic: '매직', other: '기타',
};

const state = {
  settings: null,
  tooltips: {},
  optionsCatalog: [],
  optionsAliases: [],
  optionKeyMap: new Map(),
  item: null,
  imageBytes: null,
  imageEl: null,
  zoomed: false,
  crop: null,          // {x1,y1,x2,y2} in natural image pixels
  dragStart: null,
  results: [],         // [{listing, score}]
  statuses: {},
  links: {},
  runs: [],
  netBusy: false,
  nextJobId: 1,
  activeProgressId: 0,
  ocrProgressId: 0,
  itemRev: 0,
  appraiseGen: 0,
  historyGen: 0,
  lookupTimer: null,
  appraiseTimer: null,
  lookupItems: [],
  lookupSel: -1,
  lookupGen: 0,
  ocrGen: 0,
  ocrBusy: false,    // one OCR in flight; OCR buttons are disabled meanwhile
  ocrQueued: null,   // { useCrop } requested while busy (e.g. a new image), run when the current one ends
  lastAppraisal: null,
  lastSummaryPrice: '',
  pinned: false,
};

const $ = (id) => document.getElementById(id);

function setStatus(text) {
  $('status-main').textContent = text;
}

function bumpItemRev(clearPrice = true) {
  state.itemRev++;
  state.historyGen++;
  if (clearPrice) {
    state.lastSummaryPrice = '';
  }
}

function invalidateDerivedChecks() {
  if (!state.item) return;
  state.item.option_checks = {};
  state.item.roll_state = {};
}

function setNetBusy(busy) {
  state.netBusy = !!busy;
  $('btn-search').disabled = state.netBusy;
  $('btn-search-force').disabled = state.netBusy;
  $('btn-fetch-completed').disabled = state.netBusy;
  $('btn-cancel').disabled = !state.netBusy;
}

// ── Unified Fixed-Height Summary / Live Progress Strip ──────────────────────

let progressTimer = null;
let progressStartMs = 0;

function updateSummaryStrip() {
  const ap = state.lastAppraisal;
  const it = state.item;
  const hasItem = !!(it && (it.ko || it.en || it.base));
  const verdictEl = $('strip-verdict');
  const accentEl = $('strip-accent');
  const itemEl = $('strip-item');
  const sepEl = $('strip-sep');
  const priceEl = $('strip-price');
  const hintEl = $('strip-hint');

  if (!hasItem) {
    accentEl.style.background = 'var(--lo)';
    verdictEl.style.display = 'none';
    itemEl.textContent = '';
    sepEl.style.display = 'none';
    priceEl.textContent = '';
    hintEl.style.display = 'inline';
    return;
  }

  hintEl.style.display = 'none';
  if (ap && ap.slot_label !== '아이템 없음') {
    const shortLbl = {
      jackpot: '득템 ★', tradeable: '거래 가능', self_use: '내수용',
      charsi_hint: '환 참고', check_needed: '판별 보류',
    }[ap.code] || ap.label;
    verdictEl.textContent = shortLbl;
    verdictEl.style.color = ap.fg || '#111';
    verdictEl.style.background = ap.bg || '#eee';
    verdictEl.style.display = 'inline-block';
    accentEl.style.background = ap.fg || 'var(--navy)';
  } else {
    verdictEl.style.display = 'none';
    accentEl.style.background = 'var(--navy)';
  }

  const name = it.ko || it.en || '아이템';
  const baseShort = it.base ? it.base.split('/')[0].trim() : '';
  const baseTag = baseShort && baseShort !== name ? ` · ${baseShort}` : '';
  const sockTag = it.sockets > 0 ? ` ${it.sockets}홈` : '';
  itemEl.textContent = `${name}${baseTag}${sockTag}`;

  if (state.lastSummaryPrice) {
    sepEl.style.display = 'inline';
    priceEl.textContent = `${state.lastSummaryPrice} (매물 ${state.results.length}건)`;
  } else if (ap?.short_warning) {
    sepEl.style.display = 'inline';
    priceEl.textContent = `⚠ ${ap.short_warning}`;
  } else {
    sepEl.style.display = 'inline';
    priceEl.textContent = 'F5 또는 [시세 검색]으로 실시간 시세를 조회하세요.';
  }
}

$('strip-verdict').addEventListener('click', () => switchTab('appraisal'));
$('strip-price').addEventListener('click', () => switchTab(state.results.length ? 'results' : 'appraisal'));

function startProgress(label, { indeterminate = true, pct = null, cancellable = false } = {}) {
  clearInterval(progressTimer);
  progressTimer = null;
  progressStartMs = Date.now();
  const jobId = state.nextJobId++;
  state.activeProgressId = jobId;
  const strip = $('live-strip');
  const fill = $('progress-fill');
  $('progress-label').textContent = label;
  $('btn-progress-cancel').style.display = cancellable ? 'inline-block' : 'none';
  if (indeterminate || pct == null) {
    fill.classList.add('indeterminate');
    fill.style.width = '34%';
    $('progress-pct').textContent = '0.0s';
    progressTimer = setInterval(() => {
      if (state.activeProgressId !== jobId) {
        clearInterval(progressTimer);
        progressTimer = null;
        return;
      }
      const sec = ((Date.now() - progressStartMs) / 1000).toFixed(1);
      $('progress-pct').textContent = `${sec}s`;
    }, 100);
  } else {
    fill.classList.remove('indeterminate');
    const clamped = Math.max(4, Math.min(100, Math.round(pct)));
    fill.style.width = `${clamped}%`;
    $('progress-pct').textContent = `${clamped}%`;
  }
  strip.classList.add('busy');
  return jobId;
}

function updateProgress(label, pct = null, jobId = null) {
  const strip = $('live-strip');
  if (!strip.classList.contains('busy')) return;
  if (jobId != null && jobId !== 0 && jobId !== state.activeProgressId) return;
  if (label) $('progress-label').textContent = label;
  if (pct != null) {
    clearInterval(progressTimer);
    progressTimer = null;
    const fill = $('progress-fill');
    fill.classList.remove('indeterminate');
    const clamped = Math.max(4, Math.min(100, Math.round(pct)));
    fill.style.width = `${clamped}%`;
    $('progress-pct').textContent = `${clamped}%`;
  }
}

function stopProgress(jobId = null) {
  if (jobId != null && jobId !== state.activeProgressId) return;
  clearInterval(progressTimer);
  progressTimer = null;
  state.activeProgressId = 0;
  $('live-strip').classList.remove('busy');
  $('btn-progress-cancel').style.display = 'none';
  updateSummaryStrip();
}

$('btn-progress-cancel').addEventListener('click', () => invoke?.('cmd_cancel_search'));

// ── Always-On-Top Pin Button ────────────────────────────────────────────────

async function applyPinState(onTop) {
  state.pinned = !!onTop;
  const btn = $('btn-pin');
  btn.classList.toggle('pinned', state.pinned);
  btn.textContent = state.pinned ? '📌 고정됨' : '📌 항상 위';
  try { localStorage.setItem('d2r_pinned', state.pinned ? '1' : '0'); } catch {}
  if (invoke) {
    try { await invoke('cmd_set_always_on_top', { onTop: state.pinned }); } catch {}
  }
}
$('btn-pin').addEventListener('click', () => applyPinState(!state.pinned));

function escapeHtml(s) {
  return String(s ?? '')
    .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function fmtNum(v) {
  if (v == null || Number.isNaN(Number(v))) return '';
  return Math.round(Number(v)).toLocaleString('ko-KR');
}

// ── Tabs ────────────────────────────────────────────────────────────────────

function switchTab(name) {
  document.querySelectorAll('.tab-btn').forEach((b) => {
    const active = b.dataset.tab === name;
    b.classList.toggle('active', active);
    b.setAttribute('aria-selected', active ? 'true' : 'false');
  });
  document.querySelectorAll('.tab-pane').forEach((p) => p.classList.toggle('active', p.id === `pane-${name}`));
  if (name === 'history') loadPriceHistory();
  if (name === 'runs') loadRuns();
}

document.querySelectorAll('.tab-btn').forEach((btn) => {
  btn.addEventListener('click', () => switchTab(btn.dataset.tab));
});

// ── Floating Win98 Tooltip + Status Help Bar ────────────────────────────────

const tipEl = $('floating-tip');
let tipTimer = null;

function showTip(code, x, y) {
  const entry = state.tooltips[code];
  if (!entry || entry.length < 3) return;
  const [title, , desc] = entry;
  $('status-help').textContent = `[${title}] ${desc}`;
  clearTimeout(tipTimer);
  tipTimer = setTimeout(() => {
    tipEl.innerHTML = `<strong>${escapeHtml(title)}</strong>${escapeHtml(desc)}`;
    tipEl.style.display = 'block';
    const r = tipEl.getBoundingClientRect();
    const left = Math.min(window.innerWidth - r.width - 10, x + 14);
    const top = Math.min(window.innerHeight - r.height - 10, y + 18);
    tipEl.style.left = `${Math.max(6, left)}px`;
    tipEl.style.top = `${Math.max(6, top)}px`;
  }, 700);
}

function hideTip() {
  clearTimeout(tipTimer);
  tipEl.style.display = 'none';
}

document.addEventListener('mouseover', (e) => {
  const target = e.target.closest?.('[data-tip]');
  if (target) showTip(target.dataset.tip, e.clientX, e.clientY);
  else hideTip();
});
document.addEventListener('mouseout', (e) => {
  if (e.target.closest?.('[data-tip]')) hideTip();
});
document.addEventListener('mousedown', hideTip);

// ── Item Form <-> Model Sync ────────────────────────────────────────────────

function emptyItem() {
  return {
    ko: '', en: '', kind: 'other', base: '', sockets: 0, ethereal: false,
    options: [], raw: '', confidence: '미확인', tier: '', quantity: null,
    superior: false, level: null, durability: '', option_checks: {},
    annotations: [], roll_state: {},
  };
}

function readItemFromForm() {
  const base = state.item ? structuredClone(state.item) : emptyItem();
  base.ko = $('f-ko').value.trim();
  base.en = $('f-en').value.trim();
  base.kind = $('f-kind').value || 'other';
  base.base = $('f-base').value.trim();
  base.sockets = Math.max(0, Math.min(6, parseInt($('f-sockets').value || '0', 10) || 0));
  base.ethereal = $('f-ethereal').checked;
  base.superior = $('f-superior').checked;
  base.tier = $('f-tier').value.trim();
  const qty = parseInt($('f-qty').value || '0', 10) || 0;
  base.quantity = qty > 0 ? qty : null;
  const lvl = parseInt($('f-level').value || '0', 10) || 0;
  base.level = lvl > 0 ? lvl : null;

  const opts = [];
  const filters = [];
  $('opts-tbody').querySelectorAll('tr').forEach((tr) => {
    const lbl = tr.querySelector('.opt-lbl')?.value.trim() || '';
    const val = tr.querySelector('.opt-val')?.value.trim() || '';
    const unit = tr.querySelector('.opt-unit')?.value.trim() || '';
    const loS = tr.querySelector('.opt-lo')?.value.trim() || '';
    const hiS = tr.querySelector('.opt-hi')?.value.trim() || '';
    if (lbl) {
      opts.push([lbl, val, unit]);
      const lo = loS !== '' && !Number.isNaN(Number(loS)) ? Number(loS) : null;
      const hi = hiS !== '' && !Number.isNaN(Number(hiS)) ? Number(hiS) : null;
      if (lo !== null || hi !== null) {
        filters.push([lbl, lo, hi]);
      }
    }
  });
  base.options = opts;
  state.item = base;
  return { item: base, filters };
}

function writeItemToForm(item, warnings = [], filters = []) {
  state.item = structuredClone(item || emptyItem());
  $('f-ko').value = state.item.ko || '';
  $('f-en').value = state.item.en || '';
  $('f-kind').value = state.item.kind || 'other';
  $('f-base').value = state.item.base || '';
  $('f-sockets').value = state.item.sockets || 0;
  $('f-ethereal').checked = !!state.item.ethereal;
  $('f-superior').checked = !!state.item.superior;
  $('f-tier').value = state.item.tier || '';
  $('f-qty').value = state.item.quantity || 0;
  $('f-level').value = state.item.level || 0;

  const conf = state.item.confidence || '미확인';
  const cb = $('conf-badge');
  cb.textContent = `신뢰도: ${conf}`;
  cb.className = 'badge ' + (conf === '높음' ? 'badge-high' : conf === '보통' ? 'badge-mid' : conf === '낮음' ? 'badge-low' : 'badge-muted');

  $('btn-raw-text').disabled = !state.item.raw;
  $('raw-text-area').value = state.item.raw || '';

  const wbox = $('item-warnings');
  if (warnings && warnings.length) {
    wbox.style.display = 'block';
    wbox.innerHTML = '<strong>⚠ 게임 데이터 대조 경고:</strong><br>' + warnings.map(escapeHtml).join('<br>');
  } else {
    wbox.style.display = 'none';
  }

  renderOptionsTable(state.item.options || [], filters);
  const histName = state.item.ko || state.item.en || '아이템 미선택';
  $('hist-item-label').textContent = `${histName} (${LABELS[state.item.kind] || state.item.kind})`;
}

function optionCatalogLabel(key) {
  const hit = (state.optionsCatalog || []).find(([k]) => k === key);
  return hit ? hit[1] : key;
}

function compactOptText(s) {
  return String(s || '').toLowerCase().replace(/[\s+%\-_:()\[\]·•]+/g, '');
}

function rebuildOptionKeyMap() {
  const map = new Map();
  for (const [key, aliases] of state.optionsAliases || []) {
    map.set(compactOptText(key), key);
    for (const a of aliases || []) {
      const ca = compactOptText(a);
      if (ca && !map.has(ca)) map.set(ca, key);
    }
  }
  for (const [key, lbl] of state.optionsCatalog || []) {
    if (!map.has(compactOptText(key))) map.set(compactOptText(key), key);
    if (lbl && !map.has(compactOptText(lbl))) map.set(compactOptText(lbl), key);
  }
  state.optionKeyMap = map;
}

function canonicalOptionKey(raw) {
  const s = String(raw || '').trim();
  if (!s) return '';
  const low = s.toLowerCase();
  if (low.includes(':')) return low;
  const c = compactOptText(s);
  return state.optionKeyMap.get(c) || c;
}

function renderOptionsTable(options, filters = []) {
  const tbody = $('opts-tbody');
  tbody.innerHTML = '';
  const flaggedLabels = new Set();
  const checks = state.item?.option_checks || {};
  for (const rec of Object.values(checks)) {
    if (rec && ['out_of_range', 'unreadable', 'ambiguous'].includes(rec.status)) {
      if (rec.label) flaggedLabels.add(rec.label);
    }
  }
  const unusedFilters = (filters || []).map((f) => [...f]);
  const takeFilterFor = (lbl) => {
    const lblCanon = canonicalOptionKey(lbl);
    if (!lblCanon) return null;
    const idx = unusedFilters.findIndex(([fk]) => {
      const fkCanon = canonicalOptionKey(fk);
      return fkCanon !== '' && fkCanon === lblCanon;
    });
    if (idx >= 0) {
      return unusedFilters.splice(idx, 1)[0];
    }
    return null;
  };
  options.forEach(([lbl, val, unit]) => {
    const lowConf = flaggedLabels.has(lbl) || (val !== '' && Number.isNaN(Number(val)) && !/^\d+\s*[-–/]\s*\d+$/.test(val));
    const mf = takeFilterFor(lbl);
    const lo = mf && mf[1] != null ? String(mf[1]) : '';
    const hi = mf && mf[2] != null ? String(mf[2]) : '';
    tbody.appendChild(createOptionRow(lbl, val, unit, lowConf, lo, hi));
  });
  unusedFilters.forEach(([fk, lo, hi]) => {
    if (!fk) return;
    tbody.appendChild(createOptionRow(
      optionCatalogLabel(fk),
      '',
      '',
      false,
      lo != null ? String(lo) : '',
      hi != null ? String(hi) : '',
    ));
  });
}

function createOptionRow(lbl = '', val = '', unit = '', lowConf = false, lo = '', hi = '') {
  const tr = document.createElement('tr');
  const valCls = lowConf ? 'opt-input opt-val low-conf' : 'opt-input opt-val';
  const valTitle = lowConf ? '⚠ OCR 수치가 허용 범위를 벗어나거나 불확실합니다. 원본과 대조해 확인하세요.' : '클릭해 수치 수정';
  tr.innerHTML = `
    <td><input class="opt-input opt-lbl" type="text" value="${escapeHtml(lbl)}" placeholder="옵션명"></td>
    <td><input class="${valCls}" type="text" value="${escapeHtml(val)}" placeholder="수치" title="${escapeHtml(valTitle)}"></td>
    <td><input class="opt-input opt-unit" type="text" value="${escapeHtml(unit)}" placeholder="-"></td>
    <td><input class="opt-input opt-lo" type="number" value="${escapeHtml(lo)}" placeholder="최소"></td>
    <td><input class="opt-input opt-hi" type="number" value="${escapeHtml(hi)}" placeholder="최대"></td>
    <td class="center"><button class="small danger opt-del" title="삭제">×</button></td>
  `;
  tr.querySelector('.opt-del').addEventListener('click', () => {
    tr.remove();
    invalidateDerivedChecks();
    bumpItemRev(true);
    updateSummaryStrip();
    scheduleAppraise();
  });
  tr.querySelectorAll('.opt-lbl, .opt-val, .opt-unit').forEach((inp) => {
    const onOptEdit = () => {
      inp.classList.remove('low-conf');
      invalidateDerivedChecks();
      bumpItemRev(true);
      updateSummaryStrip();
      scheduleAppraise();
    };
    inp.addEventListener('input', onOptEdit);
    inp.addEventListener('change', onOptEdit);
  });
  tr.querySelectorAll('.opt-lo, .opt-hi').forEach((inp) => {
    const onRangeEdit = () => {
      bumpItemRev(true);
      updateSummaryStrip();
    };
    inp.addEventListener('input', onRangeEdit);
    inp.addEventListener('change', onRangeEdit);
  });
  return tr;
}

$('btn-add-opt').addEventListener('click', () => {
  const tr = createOptionRow();
  $('opts-tbody').appendChild(tr);
  tr.querySelector('.opt-lbl').focus();
});

const ITEM_TEXT_FIELDS = new Set(['f-ko', 'f-en', 'f-base', 'f-sockets', 'f-tier', 'f-qty', 'f-level']);
const ITEM_IDENTITY_FIELDS = new Set(['f-ko', 'f-en', 'f-kind', 'f-base']);
['f-ko', 'f-en', 'f-kind', 'f-base', 'f-sockets', 'f-ethereal', 'f-superior', 'f-tier', 'f-qty', 'f-level'].forEach((id) => {
  const el = $(id);
  const onEdit = () => {
    if (ITEM_IDENTITY_FIELDS.has(id)) invalidateDerivedChecks();
    bumpItemRev(true);
    readItemFromForm();
    updateSummaryStrip();
    scheduleAppraise();
  };
  el.addEventListener('change', onEdit);
  if (ITEM_TEXT_FIELDS.has(id)) {
    el.addEventListener('input', onEdit);
  }
});
$('btn-reappraise').addEventListener('click', runAppraiseNow);

function scheduleAppraise() {
  clearTimeout(state.appraiseTimer);
  state.appraiseTimer = setTimeout(runAppraiseNow, 220);
}

async function runAppraiseNow() {
  if (!invoke) return;
  const rev = state.itemRev;
  const gen = ++state.appraiseGen;
  const { item } = readItemFromForm();
  try {
    const res = await invoke('cmd_appraise', { item });
    if (rev !== state.itemRev || gen !== state.appraiseGen) return;
    renderAppraisal(res.appraisal);
    const wbox = $('item-warnings');
    if (res.warnings?.length) {
      wbox.style.display = 'block';
      wbox.innerHTML = '<strong>⚠ 게임 데이터 대조 경고:</strong><br>' + res.warnings.map(escapeHtml).join('<br>');
    } else {
      wbox.style.display = 'none';
    }
  } catch (e) {
    console.error(e);
  }
}

// ── Appraisal Tab Rendering ─────────────────────────────────────────────────

function renderAppraisal(ap) {
  if (!ap) return;
  state.lastAppraisal = ap;
  updateSummaryStrip();
  const banner = $('appr-banner');
  banner.style.color = ap.fg || '#111';
  banner.style.background = ap.bg || '#eee';
  $('appr-label').textContent = ap.label || '판별 결과';
  $('appr-summary').textContent = ap.summary || '';
  $('appr-slot').textContent = ap.slot_label || '';

  const tabBadge = $('tab-appr-badge');
  const shortCode = {
    jackpot: '득템', tradeable: '거래', self_use: '내수', charsi_hint: '환참고', check_needed: '확인',
  }[ap.code] || '';
  if (shortCode && ap.slot_label !== '아이템 없음') {
    tabBadge.style.display = 'inline-block';
    tabBadge.textContent = shortCode;
    tabBadge.style.background = ap.fg || '#000080';
  } else {
    tabBadge.style.display = 'none';
  }

  const warnEl = $('appr-warn');
  if (ap.short_warning) {
    warnEl.style.display = 'block';
    warnEl.textContent = `⚠ 핵심 주의: ${ap.short_warning}`;
  } else {
    warnEl.style.display = 'none';
  }

  const sgEl = $('appr-safeguards');
  if (ap.safeguards?.length) {
    sgEl.style.display = 'block';
    sgEl.innerHTML = '<strong>🛡 특수 고가 옵션 보호 감지:</strong> ' + ap.safeguards.map(escapeHtml).join(' · ');
  } else {
    sgEl.style.display = 'none';
  }

  const rEl = $('appr-reasons');
  rEl.innerHTML = (ap.reasons || []).map(([tag, txt]) =>
    `<div class="reason-item"><span class="reason-tag">${escapeHtml(tag)}</span><span>${escapeHtml(txt)}</span></div>`
  ).join('') || '<div class="muted">표시할 상세 근거가 없습니다.</div>';

  const stBody = $('appr-stats-tbody');
  stBody.innerHTML = (ap.stats || []).map((s) => {
    const pctHtml = s.pct != null
      ? `<span class="meter"><span class="meter-fill ${s.pct >= 80 ? 'hi' : s.pct < 45 ? 'lo' : ''}" style="width:${Math.max(0, Math.min(100, s.pct))}%"></span></span>${s.pct}%`
      : '-';
    const gCls = s.missing_required ? 'badge-err' : (s.pct != null && s.pct >= 80 ? 'badge-high' : s.pct != null && s.pct < 45 ? 'badge-low' : 'badge-muted');
    if (isMobileUi()) {
      // 2-line block: label + value (range) + grade / meter + impact — no horizontal clipping.
      return `<tr class="m-row"><td colspan="6"><div class="m-stat">
        <div class="m-stat-top">
          <strong class="m-stat-label">${escapeHtml(s.label)}</strong>
          <span class="m-stat-val">${escapeHtml(s.value_text)}</span>
          <span class="m-stat-range">(${escapeHtml(s.range_text)})</span>
          <span class="badge ${gCls} m-push">${escapeHtml(s.grade)}</span>
        </div>
        <div class="m-stat-bottom">
          <span class="m-stat-pct">${pctHtml}</span>
          <span class="m-stat-impact">${escapeHtml(s.impact)}</span>
        </div>
      </div></td></tr>`;
    }
    return `<tr>
      <td><strong>${escapeHtml(s.label)}</strong></td>
      <td>${escapeHtml(s.value_text)}</td>
      <td>${escapeHtml(s.range_text)}</td>
      <td>${pctHtml}</td>
      <td><span class="badge ${gCls}">${escapeHtml(s.grade)}</span></td>
      <td>${escapeHtml(s.impact)}</td>
    </tr>`;
  }).join('') || '<tr><td colspan="6" class="empty-msg">분석된 옵션 수치가 없습니다.</td></tr>';
}

// ── Quick Manual Slang/Name Lookup ──────────────────────────────────────────

const lookupInput = $('lookup-input');
const lookupList = $('lookup-list');

function recentLookupCandidates() {
  const seen = new Set();
  const out = [];
  for (const run of state.runs || []) {
    const it = run.query?.item;
    if (!it || (!it.ko && !it.en)) continue;
    const key = `${it.kind}:${it.ko}:${it.en}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({
      kind: it.kind || 'other',
      kind_label: `최근 · ${LABELS[it.kind] || it.kind || '기타'}`,
      ko: it.ko || '',
      en: it.en || '',
      tier: it.tier || '',
    });
    if (out.length >= 8) break;
  }
  return out;
}

lookupInput.addEventListener('focus', () => {
  if (!lookupInput.value.trim() && !lookupList.classList.contains('open')) {
    const rec = recentLookupCandidates();
    if (rec.length) {
      state.lookupItems = rec;
      state.lookupSel = 0;
      renderLookupDropdown();
    }
  }
});

lookupInput.addEventListener('input', () => {
  clearTimeout(state.lookupTimer);
  // Immediately invalidate previous candidates so pressing Enter/Go never picks a stale item
  state.lookupItems = [];
  state.lookupSel = -1;
  const gen = ++state.lookupGen;
  const q = lookupInput.value.trim();
  if (!q) {
    const rec = recentLookupCandidates();
    if (rec.length) {
      state.lookupItems = rec;
      state.lookupSel = 0;
      renderLookupDropdown();
    } else {
      lookupList.classList.remove('open');
    }
    return;
  }
  state.lookupTimer = setTimeout(async () => {
    if (!invoke) return;
    try {
      const res = await invoke('cmd_lookup_item', { queryText: q, kind: null });
      if (gen !== state.lookupGen || lookupInput.value.trim() !== q) return;
      state.lookupItems = res.candidates || [];
      state.lookupSel = state.lookupItems.length ? 0 : -1;
      renderLookupDropdown();
    } catch (e) {
      console.error(e);
    }
  }, 110);
});

function renderLookupDropdown() {
  if (!state.lookupItems.length) {
    lookupList.classList.remove('open');
    return;
  }
  lookupList.innerHTML = state.lookupItems.map((c, idx) => `
    <div class="lookup-item ${idx === state.lookupSel ? 'sel' : ''}" data-idx="${idx}">
      <span><strong>${escapeHtml(c.ko)}</strong> <small>${escapeHtml(c.en)}</small></span>
      <small>${escapeHtml(c.kind_label)}${c.tier ? ' · ' + escapeHtml(c.tier) : ''}</small>
    </div>
  `).join('');
  lookupList.querySelectorAll('.lookup-item').forEach((el) => {
    el.addEventListener('mousedown', (e) => {
      e.preventDefault();
      applyLookupCandidate(state.lookupItems[Number(el.dataset.idx)], !e.shiftKey);
    });
  });
  lookupList.classList.add('open');
}

function applyLookupCandidate(c, autoSearch = false) {
  if (!c) return;
  clearTimeout(state.lookupTimer);
  state.lookupGen++;
  const it = emptyItem();
  it.ko = c.ko;
  it.en = c.en;
  it.kind = c.kind;
  it.tier = c.tier || '';
  it.confidence = '직접 선택';
  if (it.kind === 'rune') it.quantity = 1;
  bumpItemRev(true);
  writeItemToForm(it);
  updateSummaryStrip();
  lookupList.classList.remove('open');
  lookupInput.value = `${c.ko}${c.en ? ` (${c.en})` : ''}`;
  setStatus(`선택됨: ${c.ko || c.en}`);
  runAppraiseNow();
  if (autoSearch) {
    if (state.netBusy) {
      setStatus(`선택됨: ${c.ko || c.en} · 이전 조회 진행 중 (Esc로 중지 후 F5로 검색)`);
    } else {
      runSearch(false);
    }
  }
}

lookupInput.addEventListener('keydown', (e) => {
  if (e.isComposing || e.keyCode === 229) return;
  if (!lookupList.classList.contains('open')) {
    if (e.key === 'Enter') {
      e.preventDefault();
      triggerLookupGo(!e.shiftKey);
    }
    return;
  }
  if (e.key === 'ArrowDown') {
    e.preventDefault();
    state.lookupSel = Math.min(state.lookupItems.length - 1, state.lookupSel + 1);
    renderLookupDropdown();
  } else if (e.key === 'ArrowUp') {
    e.preventDefault();
    state.lookupSel = Math.max(0, state.lookupSel - 1);
    renderLookupDropdown();
  } else if (e.key === 'Enter') {
    e.preventDefault();
    applyLookupCandidate(state.lookupItems[Math.max(0, state.lookupSel)], !e.shiftKey);
  } else if (e.key === 'Escape') {
    lookupList.classList.remove('open');
  }
});

async function triggerLookupGo(autoSearch = true) {
  if (state.lookupItems.length && state.lookupSel >= 0) {
    applyLookupCandidate(state.lookupItems[state.lookupSel], autoSearch);
    return;
  }
  const q = lookupInput.value.trim();
  if (!q || !invoke) return;
  clearTimeout(state.lookupTimer);
  const gen = ++state.lookupGen;
  const rev = state.itemRev;
  const res = await invoke('cmd_lookup_item', { queryText: q, kind: null });
  if (gen !== state.lookupGen || rev !== state.itemRev || lookupInput.value.trim() !== q) return;
  if (res.candidates?.length) {
    applyLookupCandidate(res.candidates[0], autoSearch);
  } else {
    setStatus(`"${q}"와 일치하는 사전을 찾지 못했습니다. 아래 칸에 직접 입력해 검색하세요.`);
  }
}

$('btn-lookup-go').addEventListener('click', (e) => triggerLookupGo(!e.shiftKey));

document.addEventListener('click', (e) => {
  if (!e.target.closest?.('.lookup-wrap')) lookupList.classList.remove('open');
});

// ── Image Input, Canvas Preview, Drag-to-Crop & Raw Binary IPC OCR ──────────

const canvas = $('preview-canvas');
const ctx = canvas.getContext('2d');
const dropzone = $('dropzone');

// Canvas backing size is set only when the image changes (resizing reallocates/clears the whole
// buffer, which per drag frame is expensive for large photos).
function sizeCanvasToImage() {
  const img = state.imageEl;
  if (!img) return;
  canvas.width = img.naturalWidth;
  canvas.height = img.naturalHeight;
}

function drawPreview() {
  const img = state.imageEl;
  if (!img) return;
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(img, 0, 0);
  if (state.crop) {
    const { x1, y1, x2, y2 } = state.crop;
    ctx.fillStyle = 'rgba(0, 0, 0, 0.45)';
    ctx.fillRect(0, 0, canvas.width, y1);
    ctx.fillRect(0, y2, canvas.width, canvas.height - y2);
    ctx.fillRect(0, y1, x1, y2 - y1);
    ctx.fillRect(x2, y1, canvas.width - x2, y2 - y1);
    ctx.strokeStyle = '#ffd54f';
    ctx.lineWidth = Math.max(2, Math.round(canvas.width / 220));
    ctx.strokeRect(x1, y1, x2 - x1, y2 - y1);
  }
}

function canvasPoint(e) {
  const r = canvas.getBoundingClientRect();
  const sx = canvas.width / Math.max(1, r.width);
  const sy = canvas.height / Math.max(1, r.height);
  return {
    x: Math.max(0, Math.min(canvas.width, Math.round((e.clientX - r.left) * sx))),
    y: Math.max(0, Math.min(canvas.height, Math.round((e.clientY - r.top) * sy))),
  };
}

function beginCrop(e) {
  state.dragStart = canvasPoint(e);
  state.crop = null;
  $('btn-crop-ocr').disabled = true;
  drawPreview();
}

function moveCrop(e) {
  const p = canvasPoint(e);
  state.crop = {
    x1: Math.min(state.dragStart.x, p.x),
    y1: Math.min(state.dragStart.y, p.y),
    x2: Math.max(state.dragStart.x, p.x),
    y2: Math.max(state.dragStart.y, p.y),
  };
  drawPreview();
}

canvas.addEventListener('mousedown', (e) => {
  if (!state.imageEl || e.button !== 0) return;
  beginCrop(e);
});

canvas.addEventListener('mousemove', (e) => {
  if (!state.dragStart) return;
  moveCrop(e);
});

window.addEventListener('mouseup', endCrop);

// Touch: one-finger drag on the preview selects the crop region (Touch has clientX/clientY like MouseEvent).
// While zoomed, touch pans the scroll area instead (CSS `touch-action: pan-x pan-y`); "맞춤" to select again.
canvas.addEventListener('touchstart', (e) => {
  if (!state.imageEl || e.touches.length !== 1 || state.zoomed) return;
  e.preventDefault();
  beginCrop(e.touches[0]);
}, { passive: false });
canvas.addEventListener('touchmove', (e) => {
  if (!state.dragStart || e.touches.length !== 1) return;
  e.preventDefault();
  moveCrop(e.touches[0]);
}, { passive: false });
canvas.addEventListener('touchend', endCrop);
canvas.addEventListener('touchcancel', endCrop);

function endCrop() {
  if (!state.dragStart) return;
  state.dragStart = null;
  if (state.crop && (state.crop.x2 - state.crop.x1) >= 8 && (state.crop.y2 - state.crop.y1) >= 8) {
    $('btn-crop-ocr').disabled = state.ocrBusy;
  } else {
    state.crop = null;
    $('btn-crop-ocr').disabled = true;
    drawPreview();
  }
}

async function loadImageBytesAndOcr(bytes, autoOcr = true) {
  const gen = ++state.ocrGen;
  state.imageBytes = bytes;
  state.crop = null;
  $('btn-crop-ocr').disabled = true;
  const blob = new Blob([bytes]);
  const url = URL.createObjectURL(blob);
  const img = new Image();
  img.onload = async () => {
    URL.revokeObjectURL(url);
    if (gen !== state.ocrGen) return;
    state.imageEl = img;
    $('dropzone-hint').style.display = 'none';
    $('canvas-scroll').classList.add('visible');
    canvas.style.display = 'block';
    $('btn-zoom').disabled = false;
    $('btn-reocr').disabled = state.ocrBusy;
    $('btn-clear-img').disabled = false;
    sizeCanvasToImage();
    drawPreview();
    if (autoOcr) await runOcr(false);
  };
  img.onerror = () => {
    URL.revokeObjectURL(url);
    if (gen !== state.ocrGen) return;
    setStatus('지원하지 않는 이미지 형식입니다.');
  };
  img.src = url;
}

function setOcrBusy(busy) {
  state.ocrBusy = busy;
  const c = state.crop;
  $('btn-reocr').disabled = busy || !state.imageBytes;
  $('btn-crop-ocr').disabled = busy || !state.imageBytes || !c || (c.x2 - c.x1) < 8 || (c.y2 - c.y1) < 8;
}

// Android's IPC turns a Uint8Array body into a JSON number array (~3.6× + per-byte objects); send base64.
function bytesToDataUrl(bytes) {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result));
    r.onerror = () => reject(r.error || new Error('이미지 인코딩 실패'));
    r.readAsDataURL(new Blob([bytes]));
  });
}

async function runOcr(useCrop) {
  if (!state.imageBytes || !invoke) return;
  if (state.ocrBusy) {
    state.ocrQueued = { useCrop };
    return;
  }
  setOcrBusy(true);
  const gen = ++state.ocrGen;
  const startRev = state.itemRev;
  const msg = useCrop ? '📷 선택 영역 OCR 분석 중… (PP-OCRv5)' : '📷 스크린샷 OCR 분석 중… (PP-OCRv5)';
  setStatus(msg);
  $('ocr-meta-info').textContent = 'PP-OCRv5 (Rust ONNX) 분석 중…';
  const progId = startProgress(msg, { indeterminate: true, cancellable: false });
  state.ocrProgressId = progId;
  try {
    const langs = [];
    if (state.settings?.ko !== false) langs.push('ko');
    if (state.settings?.en !== false) langs.push('en');
    const crop = useCrop && state.crop ? { ...state.crop } : null;
    let res;
    if (IS_MOBILE) {
      const data = await bytesToDataUrl(state.imageBytes);
      if (gen !== state.ocrGen) return;
      res = await invoke('cmd_ocr_base64', { data, crop, langs: langs.length ? langs : ['ko', 'en'] });
    } else {
      const headers = { 'x-d2r-langs': (langs.length ? langs : ['ko', 'en']).join(',') };
      if (crop) headers['x-d2r-crop'] = `${crop.x1},${crop.y1},${crop.x2},${crop.y2}`;
      res = await invoke('cmd_ocr_bytes', state.imageBytes, { headers });
    }
    if (gen !== state.ocrGen || startRev !== state.itemRev) return;
    bumpItemRev(true);
    writeItemToForm(res.item, res.warnings);
    renderAppraisal(res.appraisal);
    $('ocr-meta-info').textContent = `${res.engine_info} · ${res.elapsed_ms}ms · 옵션 ${res.item.options.length}줄`;
    $('ocr-status-badge').textContent = 'OCR 준비됨';
    $('ocr-status-badge').classList.add('ready');
    setStatus(`인식 완료 (${res.elapsed_ms}ms) · ${res.item.ko || res.item.en || '(이름 미확정)'}`);
  } catch (e) {
    if (gen !== state.ocrGen || startRev !== state.itemRev) return;
    $('ocr-meta-info').textContent = `OCR 오류: ${e}`;
    setStatus(`OCR 실패: ${e}`);
  } finally {
    if (state.ocrProgressId === progId) state.ocrProgressId = 0;
    stopProgress(progId);
    setOcrBusy(false);
    const queued = state.ocrQueued;
    state.ocrQueued = null;
    if (queued && state.imageBytes) runOcr(queued.useCrop);
  }
}

// Mobile camera/gallery photos (often 12MP+): decode via <img> (applies EXIF orientation like the preview),
// cap the long side and re-encode as JPEG, so IPC, preview canvas and the Rust decode stay small.
const MOBILE_MAX_SIDE = 1920;
async function shrinkPhotoForMobile(file) {
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    await img.decode();
    const w = img.naturalWidth;
    const h = img.naturalHeight;
    const scale = Math.min(1, MOBILE_MAX_SIDE / Math.max(w, h));
    if (scale >= 1) return new Uint8Array(await file.arrayBuffer()); // Rust applies EXIF itself
    const c = document.createElement('canvas');
    c.width = Math.max(1, Math.round(w * scale));
    c.height = Math.max(1, Math.round(h * scale));
    const cx = c.getContext('2d');
    cx.imageSmoothingQuality = 'high';
    cx.drawImage(img, 0, 0, c.width, c.height);
    const blob = await new Promise((resolve) => c.toBlob(resolve, 'image/jpeg', 0.92));
    c.width = c.height = 0;
    if (!blob) return new Uint8Array(await file.arrayBuffer());
    return new Uint8Array(await blob.arrayBuffer());
  } catch {
    return new Uint8Array(await file.arrayBuffer());
  } finally {
    URL.revokeObjectURL(url);
  }
}

$('btn-open-file').addEventListener('click', () => $('file-input').click());
dropzone.addEventListener('click', (e) => {
  if (!state.imageEl && e.target === dropzone) $('file-input').click();
});
async function onImageInputChange(e) {
  const file = e.target.files?.[0];
  if (!file) return;
  e.target.value = '';
  switchTab('search');
  if (IS_MOBILE) setStatus('📷 사진 준비 중…');
  const buf = IS_MOBILE ? await shrinkPhotoForMobile(file) : new Uint8Array(await file.arrayBuffer());
  await loadImageBytesAndOcr(buf, true);
}
$('file-input').addEventListener('change', onImageInputChange);
// Mobile: `capture="environment"` opens the rear camera; the gallery uses the plain image picker.
$('camera-input').addEventListener('change', onImageInputChange);
for (const id of ['btn-camera', 'btn-top-camera']) {
  $(id).addEventListener('click', () => $('camera-input').click());
}
for (const id of ['btn-gallery', 'btn-top-gallery']) {
  $(id).addEventListener('click', () => $('file-input').click());
}

// Enable drag-and-drop anywhere on the window (not only inside the small dropzone box)
window.addEventListener('dragover', (e) => {
  e.preventDefault();
  if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
  dropzone.classList.add('dragover');
});
window.addEventListener('dragleave', (e) => {
  if (!e.relatedTarget) dropzone.classList.remove('dragover');
});
window.addEventListener('drop', async (e) => {
  e.preventDefault();
  dropzone.classList.remove('dragover');
  const file = [...(e.dataTransfer?.files || [])].find((f) =>
    f.type.startsWith('image/') || /\.(png|jpe?g|bmp|webp)$/i.test(f.name)
  ) || e.dataTransfer?.files?.[0];
  if (!file) return;
  switchTab('search');
  const buf = new Uint8Array(await file.arrayBuffer());
  await loadImageBytesAndOcr(buf, true);
});

async function handleClipboardPasteEvent(e) {
  const items = e.clipboardData?.items || [];
  for (const it of items) {
    if (it.type.startsWith('image/')) {
      e.preventDefault();
      const file = it.getAsFile();
      if (file) {
        const buf = new Uint8Array(await file.arrayBuffer());
        switchTab('search');
        await loadImageBytesAndOcr(buf, true);
      }
      return;
    }
  }
}
window.addEventListener('paste', handleClipboardPasteEvent);

$('btn-paste').addEventListener('click', async () => {
  try {
    const items = await navigator.clipboard.read();
    for (const item of items) {
      const imgType = item.types.find((t) => t.startsWith('image/'));
      if (imgType) {
        const blob = await item.getType(imgType);
        const buf = new Uint8Array(await blob.arrayBuffer());
        await loadImageBytesAndOcr(buf, true);
        return;
      }
    }
    setStatus('클립보드에 이미지가 없습니다. Print Screen 또는 Win+Shift+S 후 Ctrl+V를 누르세요.');
  } catch {
    setStatus('키보드 Ctrl+V를 눌러 클립보드 스크린샷을 붙여넣어 주세요.');
  }
});

$('btn-zoom').addEventListener('click', () => {
  state.zoomed = !state.zoomed;
  canvas.classList.toggle('zoomed', state.zoomed);
  $('btn-zoom').textContent = state.zoomed ? '맞춤' : '확대';
  if (IS_MOBILE && state.zoomed) setStatus('확대 중: 손가락으로 이동합니다. 영역 선택은 "맞춤" 상태에서 하세요.');
});
$('btn-crop-ocr').addEventListener('click', () => runOcr(true));
$('btn-reocr').addEventListener('click', () => runOcr(false));
$('btn-clear-img').addEventListener('click', () => {
  state.ocrGen++;
  if (state.ocrProgressId) {
    const pid = state.ocrProgressId;
    state.ocrProgressId = 0;
    stopProgress(pid);
  }
  state.imageBytes = null;
  state.imageEl = null;
  state.crop = null;
  state.ocrQueued = null;
  canvas.style.display = 'none';
  $('canvas-scroll').classList.remove('visible');
  $('dropzone-hint').style.display = 'block';
  $('btn-zoom').disabled = true;
  $('btn-crop-ocr').disabled = true;
  $('btn-reocr').disabled = true;
  $('btn-clear-img').disabled = true;
  $('ocr-meta-info').textContent = '대기 중';
  bumpItemRev(true);
  state.lastAppraisal = null;
  writeItemToForm(emptyItem());
  runAppraiseNow();
  updateSummaryStrip();
  setStatus('이미지와 입력이 초기화되었습니다.');
});

// ── Build Query & Trade Search ──────────────────────────────────────────────

function buildQueryFromUi() {
  const { item, filters } = readItemFromForm();
  const sites = [];
  if ($('s-chaoscube').checked) sites.push('chaoscube');
  if ($('s-traderie').checked) sites.push('traderie');
  return {
    item,
    sites,
    side: $('f-side').value,
    season: $('f-season').value,
    mode: $('f-mode').value,
    platform: $('f-platform').value,
    unknown_season: $('f-unknown-market').checked,
    unknown_mode: $('f-unknown-market').checked,
    sort: 'latest',
    limit: 30,
    dedup: $('f-dedup').checked,
    filters,
    ignore_options: $('f-ignore-opts').checked,
    completed: $('f-completed').checked,
    keyword_options: true,
    strict_runeword_base: $('f-strict-base').checked,
    strict_ocr_traits: false,
  };
}

async function runSearch(force = false) {
  if (!invoke || state.netBusy) return;
  const query = buildQueryFromUi();
  if (!query.item.ko && !query.item.en && !query.item.base) {
    setStatus('먼저 스크린샷을 붙여넣거나 아이템 이름을 입력해 주세요.');
    return;
  }
  if (!query.sites.length) {
    setStatus('최소 한 개 이상의 검색 사이트를 선택해 주세요.');
    return;
  }
  const rev = state.itemRev;
  setNetBusy(true);
  setStatus('시세 조회 중… (카오스큐브 / 트레더리)');
  const jobId = startProgress('🔍 시세 검색 시작 중…', { indeterminate: false, pct: 8, cancellable: true });
  try {
    const res = await invoke('cmd_search', { query, force, allowTraderie: true, jobId });
    loadRuns();
    if (rev !== state.itemRev) {
      setStatus('이전 시세 검색이 완료되었지만 다른 아이템으로 변경되어 화면에 반영하지 않았습니다.');
      return;
    }
    state.results = res.rows || [];
    state.statuses = res.statuses || {};
    state.links = res.links || {};
    $('res-summary-my').textContent = res.summary_my || '';
    $('res-summary-price').textContent = res.summary_price || '';
    state.lastSummaryPrice = res.summary_price || '';
    $('tab-result-cnt').textContent = String(state.results.length);
    $('btn-export-csv').disabled = state.results.length === 0;
    renderSiteCards();
    renderResultsTable();
    renderAppraisal(res.appraisal);
    updateSummaryStrip();
    switchTab('results');
    setStatus(`검색 완료 · 매물 ${state.results.length}건`);
  } catch (e) {
    setStatus(`검색 오류: ${e}`);
  } finally {
    setNetBusy(false);
    stopProgress(jobId);
  }
}

$('btn-search').addEventListener('click', () => runSearch(false));
$('btn-search-force').addEventListener('click', () => runSearch(true));
$('btn-cancel').addEventListener('click', () => invoke?.('cmd_cancel_search'));

$('btn-open-browser').addEventListener('click', async () => {
  if (!invoke) return;
  const query = buildQueryFromUi();
  if (!query.item.ko && !query.item.en && !query.item.base) {
    setStatus('아이템을 먼저 선택하거나 인식해 주세요.');
    return;
  }
  try {
    const links = await invoke('cmd_links', { query });
    const firstLink = links.chaoscube?.[0] || links.traderie?.[0];
    if (!firstLink) {
      setStatus('열 수 있는 거래소 링크가 없습니다.');
      return;
    }
    await invoke('cmd_open_url', { url: firstLink.url });
    setStatus(`브라우저로 열기: ${firstLink.label}`);
  } catch (e) {
    setStatus(`브라우저 열기 실패: ${e}`);
  }
});

// ── Results Rendering ───────────────────────────────────────────────────────

// Mobile only: exchange shortcut cards start collapsed behind a one-line summary toggle.
let siteCardsOpen = false;

function collapseSiteCardsForMobile(wrap, summaryParts) {
  const body = document.createElement('div');
  body.className = 'site-cards-body';
  while (wrap.firstChild) body.appendChild(wrap.firstChild);
  const toggle = document.createElement('button');
  toggle.type = 'button';
  toggle.className = 'site-toggle';
  toggle.innerHTML = `<span class="site-toggle-sum">${escapeHtml(summaryParts.join(' · '))}</span>`
    + '<span class="site-toggle-act">거래소 바로가기 <span class="site-toggle-arrow">▾</span></span>';
  const apply = () => {
    wrap.classList.toggle('collapsed', !siteCardsOpen);
    toggle.setAttribute('aria-expanded', String(siteCardsOpen));
  };
  toggle.addEventListener('click', () => { siteCardsOpen = !siteCardsOpen; apply(); });
  wrap.append(toggle, body);
  apply();
}

function renderSiteCards() {
  const wrap = $('res-site-cards');
  wrap.innerHTML = '';
  wrap.classList.remove('collapsed');
  const summaryParts = [];
  for (const siteKey of ['chaoscube', 'traderie']) {
    const st = state.statuses[siteKey];
    const links = state.links[siteKey] || [];
    if (!st && !links.length) continue;
    const statusCode = st?.status || 'info';
    const bCls = statusCode === 'ok' ? 'badge-high' : statusCode === 'empty' ? 'badge-low' : statusCode === 'limited' ? 'badge-err' : 'badge-muted';
    const stText = {
      ok: '조회됨', empty: '매물 없음', blocked: '자동조회 꺼짐',
      limited: 'Cloudflare 차단', unsupported: '미지원', error: '오류',
    }[statusCode] || statusCode;
    let msg = st?.message || '';
    if (siteKey === 'traderie' && statusCode === 'limited') {
      msg = '트레더리 서버 보안(Cloudflare 403)으로 자동 API 조회가 차단되었습니다. 아래 브라우저 직행 버튼으로 바로 확인하세요.';
    }
    const card = document.createElement('div');
    card.className = 'site-card';
    card.innerHTML = `
      <div class="site-card-head">
        <strong>${LABELS[siteKey] || siteKey}</strong>
        <span class="badge ${bCls}">${stText} (${st?.result_count ?? 0}건)</span>
      </div>
      <div style="color:var(--muted);">${escapeHtml(msg)}</div>
      <div class="site-links"></div>
    `;
    const linkRow = card.querySelector('.site-links');
    if (siteKey === 'traderie' && statusCode === 'blocked') {
      const cfgBtn = document.createElement('button');
      cfgBtn.className = 'link-btn';
      cfgBtn.textContent = '⚙ 설정에서 켜기';
      cfgBtn.addEventListener('click', openSettings);
      linkRow.appendChild(cfgBtn);
    }
    links.forEach((lk, idx) => {
      const btn = document.createElement('button');
      btn.className = 'link-btn' + (siteKey === 'traderie' && idx === 0 && statusCode !== 'ok' ? ' primary' : '');
      btn.textContent = lk.label;
      btn.title = lk.note || lk.url;
      btn.addEventListener('click', () => {
        if (lk.copy) navigator.clipboard?.writeText(lk.copy).catch(() => {});
        invoke?.('cmd_open_url', { url: lk.url });
        setStatus(`열기: ${lk.label}${lk.copy ? ` (검색어 "${lk.copy}" 복사됨)` : ''}`);
      });
      linkRow.appendChild(btn);
    });
    wrap.appendChild(card);
    summaryParts.push(`${LABELS[siteKey] || siteKey} ${!st ? '링크' : statusCode === 'ok' ? `${st.result_count ?? 0}건` : stText}`);
  }
  if (isMobileUi() && wrap.children.length) collapseSiteCardsForMobile(wrap, summaryParts);
}

function listingStamp(r) {
  return r.updated || r.posted || '';
}

function parseListingEpoch(stamp) {
  if (!stamp) return 0;
  const s = String(stamp).trim();
  if (!s) return 0;
  // ISO 8601 / RFC3339 (with Z or ±HH:MM offset) parses as exact UTC instant;
  // bare local timestamp ("YYYY-MM-DD HH:MM:SS") with 'T' parses in local timezone (KST in Korea).
  const norm = s.includes('T') ? s : s.replace(' ', 'T');
  const ms = Date.parse(norm);
  return Number.isNaN(ms) ? 0 : ms;
}

function formatLocalStamp(stamp) {
  if (!stamp) return '';
  const ms = parseListingEpoch(stamp);
  if (!ms) return String(stamp).replace('T', ' ').slice(0, 19);
  const d = new Date(ms);
  const pad = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

function formatRelativeTime(stamp) {
  if (!stamp) return '';
  const ms = parseListingEpoch(stamp);
  if (!ms) return String(stamp).slice(5, 16);
  const diffSec = Math.floor((Date.now() - ms) / 1000);
  if (diffSec < 60) return '방금 전';
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}분 전`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}시간 전`;
  const diffDay = Math.floor(diffHr / 24);
  if (diffDay < 30) return `${diffDay}일 전`;
  return formatLocalStamp(stamp).slice(5, 10);
}

function renderResultsTable() {
  const sortBy = $('res-sort').value;
  const onlySim = $('res-only-sim').checked;
  let rows = [...state.results];
  if (onlySim) {
    rows = rows.filter((x) => (x.score?.similarity ?? -1) >= 70);
  }
  if (sortBy === 'sim') {
    rows.sort((a, b) => {
      const sa = a.score?.similarity ?? -1;
      const sb = b.score?.similarity ?? -1;
      if (sb !== sa) return sb - sa;
      return parseListingEpoch(listingStamp(b.listing)) - parseListingEpoch(listingStamp(a.listing));
    });
  } else if (sortBy === 'latest') {
    rows.sort((a, b) => parseListingEpoch(listingStamp(b.listing)) - parseListingEpoch(listingStamp(a.listing)));
  } else if (sortBy === 'low' || sortBy === 'high') {
    const dir = sortBy === 'high' ? -1 : 1;
    rows.sort((a, b) => {
      const na = a.listing.price == null ? 1 : 0;
      const nb = b.listing.price == null ? 1 : 0;
      if (na !== nb) return na - nb;
      if (a.listing.currency !== b.listing.currency) return a.listing.currency.localeCompare(b.listing.currency);
      return dir * ((a.listing.price || 0) - (b.listing.price || 0));
    });
  }

  let ladd = 0, nl = 0, sc = 0, hc = 0;
  rows.forEach(({ listing: r }) => {
    if (r.season === 'ladder') ladd++;
    else if (r.season === 'nonladder') nl++;
    if (r.mode === 'sc') sc++;
    else if (r.mode === 'hc') hc++;
  });
  $('res-counts').textContent = `표시 ${rows.length}건 · 래더 ${ladd}/비래더 ${nl} · 소프트 ${sc}/하드 ${hc}`;

  const tbody = $('res-tbody');
  if (!rows.length) {
    tbody.innerHTML = '<tr><td colspan="7" class="empty-msg">조건에 맞는 매물이 없습니다.</td></tr>';
    return;
  }
  const wantSeason = $('f-season').value;
  const wantMode = $('f-mode').value;
  const wantPlat = $('f-platform').value;

  tbody.innerHTML = '';
  const mobile = isMobileUi();
  rows.forEach(({ listing: r, score }) => {
    const sim = score?.similarity;
    let simHtml = '';
    if (sim != null) {
      const cls = sim >= 80 ? 'badge-high' : sim >= 70 ? 'badge-mid' : sim >= 50 ? 'badge-low' : 'badge-muted';
      simHtml = `<span class="badge ${cls}">유사 ${sim}%</span> `;
    }
    const tierWarn = score?.tier_note ? `<span class="warn-tag">⚠ ${escapeHtml(score.tier_note)}</span>` : '';
    const rollLine = score?.roll_text ? `<div style="font-size:11px; color:var(--muted); margin-top:2px;">${escapeHtml(score.roll_text)}</div>` : '';
    const noteLine = r.match_note ? `<span class="badge badge-muted" style="margin-left:4px;">${escapeHtml(r.match_note)}</span>` : '';
    const sideText = (LABELS[r.side] || r.side) + (r.completed ? '(완료)' : '');

    const sShort = r.season === 'ladder' ? '래더' : r.season === 'nonladder' ? '비래더' : '미표기';
    const mShort = r.mode === 'sc' ? '소프트' : r.mode === 'hc' ? '하드' : '미표기';
    const pShort = LABELS[r.platform] || r.platform;
    const condDiff = (wantSeason !== 'all' && r.season !== wantSeason)
      || (wantMode !== 'all' && r.mode !== wantMode)
      || (wantPlat !== 'all' && r.platform !== wantPlat);
    const condText = `${sShort}·${mShort}·${pShort}`;

    const priceMain = r.price_raw || (r.price != null ? fmtNum(r.price) : '-');
    const curTag = r.currency && r.currency !== 'unknown' ? `<span class="price-cur">${escapeHtml(r.currency)}</span>` : '';
    const rawTime = listingStamp(r);
    const localTime = formatLocalStamp(rawTime);
    const relTime = formatRelativeTime(rawTime);

    if (mobile) {
      // Card: [site][side][cond] ··· time / price + similarity / title + key rolls. Single tap opens.
      const siteCls = r.site === 'chaoscube' ? 'm-site-cc' : r.site === 'traderie' ? 'm-site-tr' : '';
      const card = document.createElement('tr');
      card.className = 'm-row m-listing';
      card.innerHTML = `<td colspan="7"><div class="m-card">
        <div class="m-card-top">
          <span class="m-site ${siteCls}">${escapeHtml(LABELS[r.site] || r.site)}</span>
          <span class="m-side">${escapeHtml(sideText)}</span>
          <span class="cond-chip ${condDiff ? 'diff' : ''}">${escapeHtml(condText)}</span>
          <span class="m-time m-push" title="${escapeHtml(localTime)}">${escapeHtml(relTime)}</span>
        </div>
        <div class="m-card-mid">
          <span class="m-price">${escapeHtml(priceMain)}${curTag}</span>
          ${simHtml}
        </div>
        <div class="m-card-title"><strong>${escapeHtml(r.title)}</strong>${noteLine}${tierWarn}${rollLine}</div>
      </div></td>`;
      card.addEventListener('click', () => invoke?.('cmd_open_url', { url: r.url }));
      tbody.appendChild(card);
      return;
    }

    const tr = document.createElement('tr');
    tr.title = '더블클릭하면 원문 링크를 브라우저에서 엽니다';
    tr.innerHTML = `
      <td>${escapeHtml(LABELS[r.site] || r.site)}</td>
      <td class="center">${escapeHtml(sideText)}</td>
      <td class="center"><span class="cond-chip ${condDiff ? 'diff' : ''}">${escapeHtml(condText)}</span></td>
      <td>${simHtml}<strong>${escapeHtml(r.title)}</strong>${noteLine}${tierWarn}${rollLine}</td>
      <td class="num"><span class="price-cell">${escapeHtml(priceMain)}</span>${curTag}</td>
      <td style="white-space:nowrap;" title="${escapeHtml(localTime)}">${escapeHtml(relTime)}</td>
      <td class="center"><button class="small open-row-btn" title="브라우저에서 열기">↗</button></td>
    `;
    tr.addEventListener('dblclick', () => invoke?.('cmd_open_url', { url: r.url }));
    tr.querySelector('.open-row-btn').addEventListener('click', (ev) => {
      ev.stopPropagation();
      invoke?.('cmd_open_url', { url: r.url });
    });
    tbody.appendChild(tr);
  });
}

$('res-sort').addEventListener('change', renderResultsTable);
$('res-only-sim').addEventListener('change', renderResultsTable);

$('btn-export-csv').addEventListener('click', async () => {
  if (!invoke || !state.results.length) return;
  try {
    const path = await invoke('cmd_export_csv', { rows: state.results.map((x) => x.listing) });
    setStatus(`CSV 저장됨: ${path}`);
  } catch (e) {
    setStatus(`CSV 내보내기 실패: ${e}`);
  }
});

// ── Price History Tab + Inline SVG Chart ────────────────────────────────────

function currentItemKey() {
  const { item } = readItemFromForm();
  const target = (item.en || item.ko || '').trim().toLowerCase();
  if (!target) return '';
  const slug = target.replace(/[^\p{L}\p{N}_]+/gu, '_').replace(/^_+|_+$/g, '');
  return `${item.kind}:${slug}`;
}

function selectedHistorySources() {
  const out = [];
  if ($('hist-src-site').checked) out.push('site');
  if ($('hist-src-local').checked) out.push('local');
  return out;
}

async function loadPriceHistory() {
  if (!invoke) return;
  const hgen = ++state.historyGen;
  const rev = state.itemRev;
  const key = currentItemKey();
  if (!key) {
    renderHistoryData([], []);
    return;
  }
  const days = parseInt($('hist-days').value, 10) || 30;
  const sources = selectedHistorySources();
  const season = $('hist-season').value;
  const mode = $('hist-mode').value;
  try {
    const res = await invoke('cmd_price_history', { itemKey: key, days, sources, season, mode });
    if (hgen !== state.historyGen || rev !== state.itemRev) return;
    renderHistoryData(res.history || [], res.traderie_history || []);
  } catch (e) {
    if (hgen !== state.historyGen || rev !== state.itemRev) return;
    $('hist-status').textContent = `기록 조회 오류: ${e}`;
  }
}

$('btn-fetch-completed').addEventListener('click', async () => {
  if (!invoke || state.netBusy) return;
  const { item } = readItemFromForm();
  if (!item.ko && !item.en && !item.base) {
    setStatus('아이템을 먼저 선택하거나 인식해 주세요.');
    return;
  }
  const rev = state.itemRev;
  const hgen = ++state.historyGen;
  setNetBusy(true);
  $('hist-status').textContent = '카오스큐브 실제 거래완료 내역을 조회 중…';
  const jobId = startProgress('📈 카오스큐브 실제 거래완료 내역 조회 중…', { indeterminate: false, pct: 12, cancellable: true });
  try {
    const days = parseInt($('hist-days').value, 10) || 30;
    const sources = selectedHistorySources();
    const season = $('hist-season').value;
    const mode = $('hist-mode').value;
    const platform = $('f-platform').value === 'all' ? 'pc' : $('f-platform').value;
    const res = await invoke('cmd_completed_history', {
      item, season, mode, platform, days, sources, force: false, jobId,
    });
    if (rev !== state.itemRev || hgen !== state.historyGen) {
      $('hist-status').textContent = '이전 거래완료 조회가 완료되었지만 아이템 또는 필터가 변경되어 반영하지 않았습니다.';
      return;
    }
    $('hist-status').textContent = res.status?.message || '';
    renderHistoryData(res.history || [], res.traderie_history || []);
  } catch (e) {
    if (rev === state.itemRev && hgen === state.historyGen) {
      $('hist-status').textContent = `조회 오류: ${e}`;
    }
  } finally {
    setNetBusy(false);
    stopProgress(jobId);
  }
});

['hist-days', 'hist-src-site', 'hist-src-local', 'hist-season', 'hist-mode'].forEach((id) => {
  $(id).addEventListener('change', loadPriceHistory);
});
$('btn-refresh-hist').addEventListener('click', loadPriceHistory);

function renderHistoryData(rows, trRows) {
  const tbody = $('hist-tbody');
  if (!rows.length) {
    tbody.innerHTML = '<tr><td colspan="12" class="empty-msg">저장된 시세 이력이 없습니다.</td></tr>';
  } else {
    tbody.innerHTML = rows.map((r) => `
      <tr>
        <td>${escapeHtml(r.day)}</td>
        <td>${escapeHtml(LABELS[r.site] || r.site)}</td>
        <td>${escapeHtml(LABELS[r.season] || r.season)}</td>
        <td>${escapeHtml(LABELS[r.mode] || r.mode)}</td>
        <td>${r.source === 'site' ? '실제 거래완료' : '내 검색 기록'}</td>
        <td>${escapeHtml(r.variant || '-')}</td>
        <td>${escapeHtml(r.currency)}</td>
        <td class="num"><strong>${fmtNum(r.median)}</strong></td>
        <td class="num">${fmtNum(r.avg)}</td>
        <td class="num">${fmtNum(r.min)}</td>
        <td class="num">${fmtNum(r.max)}</td>
        <td class="num">${r.n}</td>
      </tr>
    `).join('');
  }
  renderHistoryChart(rows);

  const trBox = $('tr-hist-box');
  if (trRows.length) {
    trBox.style.display = 'block';
    $('tr-hist-tbody').innerHTML = trRows.map((r) => `
      <tr>
        <td>${escapeHtml(r.day)}</td>
        <td>${escapeHtml(LABELS[r.season] || r.season)}</td>
        <td>${escapeHtml(LABELS[r.mode] || r.mode)}</td>
        <td>${escapeHtml(LABELS[r.side] || r.side)}</td>
        <td>${r.completed ? '완료' : '진행'}</td>
        <td>${escapeHtml(r.terms)}</td>
      </tr>
    `).join('');
  } else {
    trBox.style.display = 'none';
  }
}

function renderHistoryChart(rows) {
  const box = $('hist-chart');
  // Group chronologically by day (take daily weighted median across rows for crisp trend)
  const byDay = new Map();
  rows.forEach((r) => {
    const cur = byDay.get(r.day) || { meds: [], min: Infinity, max: -Infinity };
    cur.meds.push(r.median);
    cur.min = Math.min(cur.min, r.min);
    cur.max = Math.max(cur.max, r.max);
    byDay.set(r.day, cur);
  });
  const pts = [...byDay.entries()]
    .sort((a, b) => a[0].localeCompare(b[0]))
    .map(([day, v]) => {
      v.meds.sort((a, b) => a - b);
      const med = v.meds[Math.floor(v.meds.length / 2)];
      return { day, med, min: v.min, max: v.max };
    });
  if (!pts.length) {
    box.innerHTML = '<span class="empty-msg">표시할 시세 차트 데이터가 없습니다.</span>';
    return;
  }
  const W = 760, H = 190, PL = 72, PR = 20, PT = 18, PB = 28;
  const minV = Math.min(...pts.map((p) => p.min));
  const maxV = Math.max(...pts.map((p) => p.max));
  const span = Math.max(1, maxV - minV);
  const loY = Math.max(0, minV - span * 0.1);
  const hiY = maxV + span * 0.1;
  const xAt = (i) => pts.length === 1 ? (PL + W - PR) / 2 : PL + (i / (pts.length - 1)) * (W - PL - PR);
  const yAt = (v) => H - PB - ((v - loY) / Math.max(1e-6, hiY - loY)) * (H - PT - PB);

  const gridLines = [0, 0.5, 1].map((t) => {
    const val = loY + t * (hiY - loY);
    const y = yAt(val).toFixed(1);
    return `<line x1="${PL}" y1="${y}" x2="${W - PR}" y2="${y}" stroke="#e2e8f0" stroke-width="1"/>
            <text x="${PL - 6}" y="${Number(y) + 4}" text-anchor="end" font-size="11" fill="#475569">${fmtNum(val)}</text>`;
  }).join('');

  const linePts = pts.map((p, i) => `${xAt(i).toFixed(1)},${yAt(p.med).toFixed(1)}`).join(' ');
  const dots = pts.map((p, i) => {
    const cx = xAt(i).toFixed(1);
    const cy = yAt(p.med).toFixed(1);
    const yLo = yAt(p.min).toFixed(1);
    const yHi = yAt(p.max).toFixed(1);
    return `<line x1="${cx}" y1="${yLo}" x2="${cx}" y2="${yHi}" stroke="#93c5fd" stroke-width="3"/>
            <circle cx="${cx}" cy="${cy}" r="4" fill="#000080"><title>${p.day}: 중앙값 ${fmtNum(p.med)} CP (${fmtNum(p.min)}~${fmtNum(p.max)})</title></circle>
            <text x="${cx}" y="${H - 8}" text-anchor="middle" font-size="10.5" fill="#475569">${p.day.slice(5)}</text>`;
  }).join('');

  box.innerHTML = `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="none">
    ${gridLines}
    ${pts.length > 1 ? `<polyline fill="none" stroke="#000080" stroke-width="2" points="${linePts}"/>` : ''}
    ${dots}
  </svg>`;
}

// ── Search Runs History Tab ─────────────────────────────────────────────────

async function loadRuns() {
  if (!invoke) return;
  try {
    state.runs = await invoke('cmd_get_runs');
    renderRunsTable();
  } catch (e) {
    console.error(e);
  }
}

function renderRunsTable() {
  const tbody = $('runs-tbody');
  if (!state.runs.length) {
    tbody.innerHTML = '<tr><td colspan="7" class="empty-msg">저장된 검색 기록이 없습니다.</td></tr>';
    return;
  }
  tbody.innerHTML = '';
  state.runs.forEach((run) => {
    const it = run.query?.item || {};
    const name = [it.ko, it.en].filter(Boolean).join(' / ') || '(이름 없음)';
    const cond = `${LABELS[run.query.season] || run.query.season} · ${LABELS[run.query.mode] || run.query.mode} · ${LABELS[run.query.side] || run.query.side}`;
    const tr = document.createElement('tr');
    tr.innerHTML = `
      <td class="center"><input type="checkbox" class="run-chk" value="${run.id}"></td>
      <td style="white-space:nowrap;">${escapeHtml(formatLocalStamp(run.time))}</td>
      <td><strong>${escapeHtml(name)}</strong></td>
      <td>${escapeHtml(LABELS[it.kind] || it.kind || '')}</td>
      <td>${escapeHtml(cond)}</td>
      <td class="num">${run.count}</td>
      <td class="center"><button class="small run-load">불러오기</button></td>
    `;
    const restore = () => {
      const q = run.query || {};
      bumpItemRev(true);
      writeItemToForm(q.item, [], q.filters || []);
      if (Array.isArray(q.sites)) {
        $('s-chaoscube').checked = q.sites.includes('chaoscube');
        $('s-traderie').checked = q.sites.includes('traderie');
      }
      $('f-side').value = q.side || 'sell';
      $('f-season').value = q.season || 'all';
      $('f-mode').value = q.mode || 'all';
      $('f-platform').value = q.platform || 'pc';
      if (typeof q.completed === 'boolean') $('f-completed').checked = q.completed;
      if (typeof q.dedup === 'boolean') $('f-dedup').checked = q.dedup;
      if (typeof q.unknown_season === 'boolean' || typeof q.unknown_mode === 'boolean') {
        $('f-unknown-market').checked = !!(q.unknown_season || q.unknown_mode);
      }
      if (typeof q.ignore_options === 'boolean') $('f-ignore-opts').checked = q.ignore_options;
      if (typeof q.strict_runeword_base === 'boolean') $('f-strict-base').checked = q.strict_runeword_base;
      saveFilterPrefs();
      updateSummaryStrip();
      switchTab('search');
      runAppraiseNow();
      setStatus(`검색 기록 복원됨: ${name}`);
    };
    tr.querySelector('.run-load').addEventListener('click', restore);
    tr.addEventListener('dblclick', restore);
    tbody.appendChild(tr);
  });
}

$('btn-runs-reload').addEventListener('click', loadRuns);
$('btn-runs-del-sel').addEventListener('click', async () => {
  const ids = [...document.querySelectorAll('.run-chk:checked')].map((el) => Number(el.value));
  if (!ids.length || !invoke) return;
  state.runs = await invoke('cmd_delete_runs', { ids });
  renderRunsTable();
  setStatus(`선택한 기록 ${ids.length}건 삭제됨`);
});
$('btn-runs-clear').addEventListener('click', async () => {
  if (!invoke || !confirm('모든 검색 기록을 삭제할까요? (시세 이력 DB는 유지됩니다)')) return;
  state.runs = await invoke('cmd_delete_runs', { ids: null });
  renderRunsTable();
  setStatus('검색 기록이 모두 삭제되었습니다.');
});

// ── Modals (Settings & Raw OCR Text) ────────────────────────────────────────

function openSettings() {
  const s = state.settings || {};
  $('st-site-gap').value = s.site_gap ?? 3;
  $('st-ttl').value = s.ttl ?? 10;
  $('st-log-days').value = String(s.log_days ?? 30);
  $('st-ko').checked = s.ko !== false;
  $('st-en').checked = s.en !== false;
  $('st-traderie-enabled').checked = !!s.traderie_enabled;
  $('modal-settings').classList.add('open');
}

function closeSettings() { $('modal-settings').classList.remove('open'); }

$('btn-settings').addEventListener('click', openSettings);
$('btn-settings-x').addEventListener('click', closeSettings);
$('btn-settings-cancel').addEventListener('click', closeSettings);
function syncTraderieCheckboxHint() {
  const enabled = state.settings?.traderie_enabled !== false;
  const hint = $('s-traderie-state');
  if (hint) {
    hint.textContent = enabled ? '' : '(설정에서 꺼짐)';
  }
}

$('btn-settings-save').addEventListener('click', async () => {
  if (!invoke) return;
  const next = {
    ...(state.settings || {}),
    site_gap: Math.max(3, Math.min(15, parseInt($('st-site-gap').value, 10) || 3)),
    ttl: Math.max(1, Math.min(120, parseInt($('st-ttl').value, 10) || 10)),
    log_days: parseInt($('st-log-days').value, 10) || 30,
    ko: $('st-ko').checked,
    en: $('st-en').checked,
    traderie_enabled: $('st-traderie-enabled').checked,
  };
  try {
    state.settings = await invoke('cmd_save_settings', { settings: next });
    syncTraderieCheckboxHint();
    closeSettings();
    setStatus('설정이 저장되었습니다.');
  } catch (e) {
    setStatus(`설정 저장 실패: ${e}`);
  }
});

$('btn-clear-cache').addEventListener('click', async () => {
  if (!invoke) return;
  await invoke('cmd_clear_cache');
  setStatus('캐시가 비워졌습니다.');
});

$('btn-backup-db').addEventListener('click', async () => {
  if (!invoke) return;
  try {
    const path = await invoke('cmd_backup_db');
    setStatus(`DB 백업 완료: ${path}`);
  } catch (e) {
    setStatus(`DB 백업 실패: ${e}`);
  }
});

$('btn-raw-text').addEventListener('click', () => $('modal-raw').classList.add('open'));
$('btn-raw-x').addEventListener('click', () => $('modal-raw').classList.remove('open'));
$('btn-raw-close').addEventListener('click', () => $('modal-raw').classList.remove('open'));
$('btn-raw-copy').addEventListener('click', () => {
  navigator.clipboard?.writeText($('raw-text-area').value).catch(() => {});
  setStatus('OCR 원문이 클립보드에 복사되었습니다.');
});

// ── Persist Market Filter Preferences + Global Keyboard Shortcuts ───────────

const FILTER_PREF_IDS = [
  's-chaoscube', 's-traderie', 'f-side', 'f-season', 'f-mode', 'f-platform',
  'f-completed', 'f-dedup', 'f-unknown-market', 'f-ignore-opts', 'f-strict-base',
];

function saveFilterPrefs() {
  try {
    const obj = {};
    for (const id of FILTER_PREF_IDS) {
      const el = $(id);
      if (!el) continue;
      obj[id] = el.type === 'checkbox' ? el.checked : el.value;
    }
    localStorage.setItem('d2r_filter_prefs', JSON.stringify(obj));
  } catch {}
}

function loadFilterPrefs() {
  try {
    const raw = localStorage.getItem('d2r_filter_prefs');
    if (!raw) return;
    const obj = JSON.parse(raw);
    for (const id of FILTER_PREF_IDS) {
      const el = $(id);
      if (!el || !(id in obj)) continue;
      if (el.type === 'checkbox') el.checked = !!obj[id];
      else el.value = String(obj[id]);
    }
  } catch {}
}

FILTER_PREF_IDS.forEach((id) => $(id)?.addEventListener('change', () => {
  saveFilterPrefs();
  bumpItemRev(true);
  updateSummaryStrip();
}));

['f-ko', 'f-en', 'f-base', 'f-sockets'].forEach((id) => {
  $(id)?.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Enter') {
      e.preventDefault();
      runSearch(false);
    }
  });
});

window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') {
    if (state.netBusy) {
      e.preventDefault();
      invoke?.('cmd_cancel_search');
      setStatus('조회 중지 요청됨…');
      return;
    }
    if ($('modal-settings').classList.contains('open')) { closeSettings(); return; }
    if ($('modal-raw').classList.contains('open')) { $('modal-raw').classList.remove('open'); return; }
    lookupList.classList.remove('open');
    return;
  }
  if (e.key === 'F5') {
    e.preventDefault();
    runSearch(e.ctrlKey || e.shiftKey);
    return;
  }
  if (e.ctrlKey && !e.altKey && !e.shiftKey) {
    if (e.key.toLowerCase() === 'f') {
      e.preventDefault();
      switchTab('search');
      lookupInput.focus();
      lookupInput.select();
      return;
    }
    const tabMap = { '1': 'search', '2': 'results', '3': 'appraisal', '4': 'history', '5': 'runs' };
    if (tabMap[e.key]) {
      e.preventDefault();
      switchTab(tabMap[e.key]);
    }
  }
});

// ── Bootstrap on Load ───────────────────────────────────────────────────────

function applyMobileHints() {
  const hint = $('dropzone-hint');
  hint.querySelector('strong').textContent = '📷 사진 촬영 또는 🖼️ 갤러리 선택';
  hint.querySelector('span').innerHTML = '게임 화면의 아이템 툴팁을 정면에서 크게 찍어 주세요<br>미리보기를 손가락으로 드래그하면 툴팁 영역만 잘라 인식합니다';
  $('res-open-hint').textContent = '항목을 탭하여 원문 열기';
  // Short tab labels so all five tabs fit a phone width (first text node only; pills stay).
  const shortTabs = { appraisal: '판별 ', runs: '기록' };
  document.querySelectorAll('.tab-btn').forEach((btn) => {
    const label = shortTabs[btn.dataset.tab];
    if (label && btn.firstChild?.nodeType === Node.TEXT_NODE) btn.firstChild.nodeValue = label;
  });
}

async function bootstrap() {
  loadFilterPrefs();
  if (IS_MOBILE) applyMobileHints();
  try {
    if (!IS_MOBILE && localStorage.getItem('d2r_pinned') === '1') {
      await applyPinState(true);
    }
  } catch {}
  if (!invoke) {
    setStatus('Tauri 런타임 대기 중 (미리보기 모드)');
    return;
  }
  try {
    const data = await invoke('cmd_bootstrap');
    if (data.platform === 'android' && !isMobileUi()) {
      document.documentElement.classList.add('is-mobile');
      applyMobileHints();
    }
    state.settings = data.settings;
    state.tooltips = data.tooltips || {};
    state.optionsCatalog = data.options_catalog || [];
    state.optionsAliases = data.options_aliases || [];
    rebuildOptionKeyMap();
    state.runs = data.runs || [];

    const kindSel = $('f-kind');
    kindSel.innerHTML = (data.kinds || []).map(([k, lbl]) =>
      `<option value="${escapeHtml(k)}">${escapeHtml(lbl)}</option>`
    ).join('');

    $('status-ver').textContent = `Rust v${data.app_version}`;
    const shortVer = String(data.app_version || '').replace(/-rust$/i, '');
    if ($('app-sub-ver') && shortVer) {
      $('app-sub-ver').textContent = `아이템 스샷 인식 · 카오스큐브 / 트레더리 시세 비교 · Rust Native v${shortVer}`;
    }
    $('st-traderie-notice').textContent = data.traderie_notice || '';
    $('st-data-dir').textContent = `데이터 경로: ${data.data_dir}`;
    syncTraderieCheckboxHint();

    const updateOcrBadge = (d) => {
      if (d.ocr_ready) {
        $('ocr-status-badge').textContent = 'OCR 준비됨';
        $('ocr-status-badge').classList.add('ready');
        return true;
      }
      if (d.ocr_error) {
        $('ocr-status-badge').textContent = 'OCR 로드 오류';
        $('ocr-status-badge').title = d.ocr_error;
        setStatus(d.ocr_error);
        return true;
      }
      return false;
    };

    if (!updateOcrBadge(data)) {
      let tries = 0;
      // Phones need longer to load the PP-OCRv5 models on first launch.
      const maxTries = IS_MOBILE ? 90 : 20;
      const poll = setInterval(async () => {
        tries++;
        try {
          const d2 = await invoke('cmd_bootstrap');
          if (updateOcrBadge(d2) || tries >= maxTries) clearInterval(poll);
        } catch {
          if (tries >= maxTries) clearInterval(poll);
        }
      }, 400);
    }

    writeItemToForm(emptyItem());
    updateSummaryStrip();
    renderRunsTable();
    if (tauriListen) {
      tauriListen('d2r-progress', (ev) => {
        const p = ev?.payload;
        if (!p) return;
        const icon = p.phase === 'history' ? '📈' : '🔍';
        const siteTag = p.site ? `[${p.site}] ` : '';
        updateProgress(`${icon} ${siteTag}${p.message}`, p.pct, p.job_id);
      }).catch(() => {});
    }
    setStatus(IS_MOBILE
      ? '준비 완료 · 📷 사진 촬영 / 🖼️ 갤러리 선택 또는 아이템 이름을 검색하세요.'
      : '준비 완료 · Ctrl+V로 스크린샷을 붙여넣거나 아이템 이름을 검색하세요.');
  } catch (e) {
    setStatus(`초기화 오류: ${e}`);
  }
}

window.addEventListener('DOMContentLoaded', bootstrap);
