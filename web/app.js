'use strict';

const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => [...root.querySelectorAll(selector)];

const state = {
  categories: [],
  profiles: [],
  profile: null,
  months: [],
  month: null,
  detail: null,
  rules: [],
  budgets: [],
  settings: { household_size: 3, ward_profile: null },
  guardianMonth: null,
  guardianPeriod: null,
  guardianTab: 'month',
  drawer: { mode: 'all', category: null, rows: [], q: '', reviewOnly: false, share: '' },
};

/* --- vormindus ---------------------------------------------------------- */

const nf = new Intl.NumberFormat('et-EE', {
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
});

const num = (value) => Number(value ?? 0);
const fmt = (value) => nf.format(Math.abs(num(value)));
const signed = (value, direction) => (direction === 'D' ? '−' : '+') + fmt(value);

const ESCAPES = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
const esc = (value) => String(value ?? '').replace(/[&<>"']/g, (char) => ESCAPES[char]);

const dayMonth = (iso) => {
  const [, month, day] = String(iso).slice(0, 10).split('-');
  return `${day}.${month}`;
};

const shortDate = (iso) => {
  const [year, month, day] = String(iso).slice(0, 10).split('-');
  return `${day}.${month}.${year}`;
};

const formatPeriod = (start, end) => {
  if (!start || !end) return '';
  const [sy, sm, sd] = start.split('-');
  const [ey, em, ed] = end.split('-');
  if (sy === ey && sm === em) return `${sd}.${sm}–${ed}.${sm}.${sy}`;
  if (sy === ey) return `${sd}.${sm}–${ed}.${em}.${sy}`;
  return `${sd}.${sm}.${sy}–${ed}.${em}.${ey}`;
};

const plural = (count, one, many) => `${count} ${count === 1 ? one : many}`;

const MONTHS_SHORT = [
  'jaan', 'veebr', 'märts', 'apr', 'mai', 'juuni',
  'juuli', 'aug', 'sept', 'okt', 'nov', 'dets',
];

const MONTHS_LONG = [
  'jaanuar', 'veebruar', 'märts', 'aprill', 'mai', 'juuni',
  'juuli', 'august', 'september', 'oktoober', 'november', 'detsember',
];

const monthShort = (month) => MONTHS_SHORT[Number(month.slice(5, 7)) - 1] || month;
const monthLabel = (month) =>
  `${MONTHS_LONG[Number(month.slice(5, 7)) - 1] || month} ${month.slice(0, 4)}`;

function previousMonthKey(month) {
  const [year, index] = month.split('-').map(Number);
  const date = new Date(Date.UTC(year, index - 2, 1));
  return `${date.getUTCFullYear()}-${String(date.getUTCMonth() + 1).padStart(2, '0')}`;
}

/* --- API ---------------------------------------------------------------- */

function endpoint(path, profileOverride = null) {
  const profile = profileOverride || state.profile;
  if (!profile || path.startsWith('/api/profiles') || path.startsWith('/api/health')) {
    return path;
  }
  const separator = path.includes('?') ? '&' : '?';
  return `${path}${separator}profile=${encodeURIComponent(profile)}`;
}

async function api(path, options = {}, profileOverride = null) {
  const response = await fetch(endpoint(path, profileOverride), options);
  if (!response.ok) {
    let message = `Server vastas ${response.status}`;
    try {
      const payload = await response.json();
      if (payload && payload.detail) message = payload.detail;
    } catch {
      /* vaikimisi sõnum jääb */
    }
    throw new Error(message);
  }
  return response.json();
}

const jsonPost = (body) => ({
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify(body),
});

/* --- laadimine ---------------------------------------------------------- */

async function boot() {
  state.profiles = await api('/api/profiles');
  const saved = localStorage.getItem('kuluraamat:profile');
  const active = state.profiles.find((profile) => profile.slug === saved) || state.profiles[0];
  state.profile = active?.slug || null;
  renderProfileSelect();

  state.categories = await api('/api/categories');
  await loadRules();
  await loadBudgets();
  await loadSettings();
  await loadMonths();

  const month = pickMonth();
  if (month) {
    await selectMonth(month);
  } else {
    showEmpty();
  }
}

function pickMonth() {
  const saved = localStorage.getItem(`kuluraamat:month:${state.profile}`);
  if (saved && state.months.some((item) => item.month === saved)) return saved;
  return state.months[0]?.month || null;
}

async function loadMonths() {
  state.months = await api('/api/months');
  renderMonthSelect();
}

async function loadRules() {
  state.rules = await api('/api/rules');
}

async function loadBudgets() {
  state.budgets = await api('/api/budgets');
}

async function loadSettings() {
  state.settings = await api('/api/settings');
}

function periodEnd(startIso) {
  const [year, month, day] = startIso.split('-').map(Number);
  const end = new Date(Date.UTC(year + 1, month - 1, day));
  end.setUTCDate(end.getUTCDate() - 1);
  return `${String(end.getUTCDate()).padStart(2, '0')}.${String(
    end.getUTCMonth() + 1
  ).padStart(2, '0')}.${end.getUTCFullYear()}`;
}

async function selectMonth(month) {
  state.month = month;
  localStorage.setItem(`kuluraamat:month:${state.profile}`, month);

  if ($('#drawer').open) $('#drawer').close();

  state.detail = await api(`/api/months/${month}`);
  renderAll();
}

async function refreshDetail() {
  if (!state.month) return;
  const [detail] = await Promise.all([api(`/api/months/${state.month}`), loadMonths()]);
  state.detail = detail;
  renderHead();
  renderLedger();
  renderNote();
  renderRail();
  renderBudgets();
  renderMovements();
  renderTrends();
}

async function switchProfile(slug) {
  state.profile = slug;
  localStorage.setItem('kuluraamat:profile', slug);
  renderProfileSelect();

  if ($('#drawer').open) $('#drawer').close();

  await loadRules();
  await loadBudgets();
  await loadMonths();
  const month = pickMonth();
  if (month) {
    await selectMonth(month);
  } else {
    showEmpty();
  }
}

/* --- päis ja kuu valik -------------------------------------------------- */

function renderProfileSelect() {
  const select = $('#profile-select');
  select.innerHTML =
    state.profiles
      .map(
        (profile) =>
          `<option value="${esc(profile.slug)}">${esc(profile.name)}</option>`
      )
      .join('') + '<option value="__new">＋ Uus profiil…</option>';
  select.value = state.profile;
}

function renderMonthSelect() {
  const select = $('#month-select');
  select.innerHTML = state.months
    .map((month) => {
      const extra = month.unreviewed ? ` · ${month.unreviewed} kategoriseerimata` : '';
      return `<option value="${esc(month.month)}">${esc(month.label)}${extra}</option>`;
    })
    .join('');
  if (state.month) select.value = state.month;
}

/* --- renderdus ---------------------------------------------------------- */

function renderAll() {
  $('#empty').hidden = true;
  $('#sheet').hidden = false;

  renderHead();
  renderLedger();
  renderNote();
  renderRail();
  renderBudgets();
  renderMovements();
  renderTrends();
}

function renderHead() {
  const detail = state.detail;
  $('#month-label').textContent = detail.label;

  const dates = (detail.imports || []).flatMap((item) =>
    [item.period_start, item.period_end].filter(Boolean)
  );
  const period = dates.length
    ? `${shortDate(dates[0])} – ${shortDate(dates[dates.length - 1])}`
    : '';

  $('#sheet-meta').textContent = [
    plural(detail.transaction_count, 'tehing', 'tehingut'),
    period,
    plural(detail.imports.length, 'import', 'importi'),
  ]
    .filter(Boolean)
    .join(' · ');

  $('#export-csv').href = endpoint(`/api/months/${state.month}/export.csv`);
  renderSetupHint();
}

function renderSetupHint() {
  const hint = $('#setup-hint');
  if (!hint) return;
  const names = Array.isArray(state.settings.family_names)
    ? state.settings.family_names
    : [];
  hint.hidden = names.length > 0;
}

function lineValue(line, kind) {
  return kind === 'income'
    ? num(line.credit) - num(line.debit)
    : num(line.debit) - num(line.credit);
}

function renderRows(list, lines, kind) {
  if (!lines.length) {
    list.innerHTML = '<li><span class="row"><span class="row-name row-name--empty">—</span></span></li>';
    return;
  }

  const values = lines.map((line) => lineValue(line, kind));
  const max = Math.max(1, ...values.map((value) => Math.abs(value)));

  list.innerHTML = lines
    .map(
      (line, index) => `
      <li>
        <button class="row${line.name === 'Kategoriseerimata' ? ' row--review' : ''}" type="button" data-category="${esc(line.name)}"
                style="--share:${(Math.abs(values[index]) / max).toFixed(4)}"
                title="Kuva kategooria ${esc(line.name)} tehingud">
          <span class="row-name">${esc(line.name)}${line.count > 1 ? `<span class="row-count">${line.count}</span>` : ''}</span>
          <span class="row-amount">${fmt(values[index])}</span>
        </button>
      </li>`
    )
    .join('');
}

function renderLedger() {
  const summary = state.detail.summary;

  renderRows($('#income-rows'), summary.income, 'income');
  renderRows($('#expense-rows'), summary.expense, 'expense');

  $('#income-total').textContent = fmt(summary.income_total);
  $('#expense-total').textContent = fmt(summary.expense_total);

  const incomeCount = summary.income.reduce((sum, line) => sum + line.count, 0);
  const expenseCount = summary.expense.reduce((sum, line) => sum + line.count, 0);
  $('#income-count').textContent = plural(incomeCount, 'kanne', 'kannet');
  $('#expense-count').textContent = plural(expenseCount, 'kanne', 'kannet');
}

function renderNote() {
  const summary = state.detail.summary;
  const income = num(summary.income_total);
  const expense = num(summary.expense_total);
  const transfers = num(summary.transfer_net);

  const parts = [];

  if (expense > 0) {
    const coverage = Math.round((income / expense) * 100);
    parts.push(`Tulud katsid kuludest <b>${coverage}%</b>.`);

    const gap = expense - income;
    if (gap > 0) {
      if (transfers >= gap) {
        parts.push(`Vahe <b>${fmt(gap)}</b> kattis ülekanne pereliikmelt.`);
      } else if (transfers > 0) {
        parts.push(`Vahe <b>${fmt(gap)}</b> kattis osaliselt ülekanne (${fmt(transfers)}).`);
      } else {
        parts.push(`Vahe <b>${fmt(gap)}</b> tuli saldost.`);
      }
    } else if (gap < 0) {
      parts.push(`Kuludest jäi üle <b>${fmt(-gap)}</b>.`);
    }
  }

  const top = [...summary.expense]
    .filter((line) => line.name !== 'Kategoriseerimata')
    .sort((a, b) => num(b.debit) - num(a.debit))[0];
  if (top && expense > 0) {
    const share = Math.round((num(top.debit) / expense) * 100);
    parts.push(`Suurim kulu: <b>${esc(top.name)}</b> ${fmt(top.debit)} (${share}%).`);
  }

  $('#note').innerHTML = parts.length
    ? `<span class="note-label">Kuu märkus</span>${parts.join(' ')}`
    : '';
}

function renderRail() {
  const detail = state.detail;
  const balances = detail.balances;

  $('#balance-open').textContent = balances.opening ? fmt(balances.opening) : '—';
  $('#balance-close').textContent = balances.closing ? fmt(balances.closing) : '—';

  const net =
    balances.opening && balances.closing
      ? num(balances.closing) - num(balances.opening)
      : num(detail.summary.net);
  const delta = $('#balance-delta');
  delta.textContent = (net < 0 ? '−' : '+') + fmt(net);
  delta.dataset.negative = String(net < 0);

  const manualNet = num(detail.manual?.credit) - num(detail.manual?.debit);
  const manualElement = $('#rail-manual');
  if (manualNet !== 0) {
    manualElement.hidden = false;
    manualElement.textContent = `käsitsi ${manualNet < 0 ? '−' : '+'}${fmt(manualNet)}`;
  } else {
    manualElement.hidden = true;
  }

  renderCompare();

  const stamp = $('#stamp');
  const ok = detail.reconciled;
  stamp.innerHTML = ok
    ? '<span class="stamp">Kontrollitud</span>'
    : '<span class="stamp" data-bad="true">Kontrollimata</span>';

  if (ok) {
    $('#rail-checks').textContent = `${detail.checks.length} kontrolli · ${plural(
      detail.transaction_count,
      'rida',
      'rida'
    )}`;
  } else {
    const failed = detail.checks.filter((check) => !check.ok);
    $('#rail-checks').textContent = failed.length
      ? failed.map((check) => `${check.label} ei klapi`).join(' · ')
      : 'Kontrollandmeid ei ole';
  }

  const reviewButton = $('#review-btn');
  if (detail.unreviewed > 0) {
    reviewButton.hidden = false;
    reviewButton.textContent = `${plural(
      detail.unreviewed,
      'tehing vajab',
      'tehingut vajavad'
    )} kategooriat →`;
  } else {
    reviewButton.hidden = true;
  }

  $('#import-list').innerHTML = detail.imports
    .slice()
    .reverse()
    .map((item) => {
      const period = formatPeriod(item.period_start, item.period_end);
      return `
      <li>
        <span class="imp-name" title="${esc(item.filename)}">${esc(item.filename)}</span>
        <span class="imp-meta" title="Imporditud ${shortDate(item.imported_at)}">${item.transaction_count} rida${
          item.bank ? ' · ' + item.bank : ''
        }${period ? ' · ' + period : ''}</span>
      </li>`;
    })
    .join('');
}

function renderCompare() {
  const element = $('#rail-compare');
  const previous = state.months.find(
    (item) => item.month === previousMonthKey(state.month)
  );

  if (!previous) {
    element.textContent = '';
    return;
  }

  const now = num(state.detail.summary.expense_total);
  const before = num(previous.expense_total);
  if (!before) {
    element.textContent = '';
    return;
  }

  const difference = now - before;
  const percent = Math.round((Math.abs(difference) / before) * 100);

  if (percent === 0) {
    element.textContent = `Kulud samas suurusjärgus kui eelmisel kuul (${fmt(before)}).`;
    delete element.dataset.good;
    return;
  }

  const word = difference < 0 ? 'vähem' : 'rohkem';
  element.dataset.good = String(difference <= 0);
  element.innerHTML = `Kulud <b>${percent}% ${word}</b> kui eelmisel kuul (${fmt(before)}).`;
}

function renderBudgets() {
  const budgets = state.detail.budgets;
  const grid = $('#budget-grid');
  const items = budgets?.items || [];

  if (!items.length) {
    grid.innerHTML = '';
    $('#budgets-hint').hidden = false;
    $('#budgets-total').textContent = '';
    return;
  }

  $('#budgets-hint').hidden = true;

  grid.innerHTML = items
    .map((item) => {
      const share = Number(item.share);
      const stateName = share > 1 ? 'over' : share >= 0.8 ? 'warn' : 'ok';
      const remaining = Number(item.remaining);
      const left =
        remaining >= 0
          ? `jäänud ${fmt(remaining)}`
          : `ületatud ${fmt(Math.abs(remaining))}`;

      return `
        <div class="budget" data-state="${stateName}">
          <div class="budget-line">
            <span class="budget-name" title="${esc(item.category)}">${esc(item.category)}</span>
            <span class="budget-numbers">${fmt(item.spent)} / ${fmt(item.limit)}</span>
          </div>
          <div class="budget-bar"><span style="width:${Math.min(100, Math.round(share * 100))}%"></span></div>
          <p class="budget-left">${left}</p>
        </div>`;
    })
    .join('');

  const remaining = Number(budgets.remaining_total);
  const total = $('#budgets-total');
  total.textContent =
    remaining >= 0 ? `jäänud ${fmt(remaining)}` : `ületatud ${fmt(Math.abs(remaining))}`;
  total.dataset.over = String(remaining < 0);
}

function renderMovements() {
  const summary = state.detail.summary;
  const grid = $('#movement-grid');
  const rows = [];

  for (const line of [...summary.transfers, ...summary.savings]) {
    if (num(line.credit)) {
      rows.push({ name: line.name, tag: 'sisse', dir: 'in', amount: '+' + fmt(line.credit) });
    }
    if (num(line.debit)) {
      rows.push({ name: line.name, tag: 'välja', dir: 'out', amount: '−' + fmt(line.debit) });
    }
  }

  if (!rows.length) {
    grid.innerHTML = '<p class="movement-note">Sellel kuul ülekandeid ega säästmist ei olnud.</p>';
    return;
  }

  const total = num(summary.transfer_net) + num(summary.savings_net);
  grid.innerHTML =
    rows
      .map(
        (row) => `
        <button class="movement" type="button" data-category="${esc(row.name)}"
                title="Kuva kategooria ${esc(row.name)} tehingud">
          <span>${esc(row.name)}<span class="movement-tag">${row.tag}</span></span>
          <span class="movement-amount" data-dir="${row.dir}">${row.amount}</span>
        </button>`
      )
      .join('') +
    `<div class="movement movement--total">
      <span>Liikumised kokku</span>
      <span class="movement-amount">${total < 0 ? '−' : '+'}${fmt(total)}</span>
    </div>`;
}

/* --- viimased kuud ------------------------------------------------------ */

function renderTrends() {
  const chart = $('#trend-chart');
  const months = [...state.months]
    .sort((a, b) => a.month.localeCompare(b.month))
    .slice(-6);

  if (!months.length) {
    chart.innerHTML = '';
    return;
  }

  const max = Math.max(
    1,
    ...months.flatMap((item) => [num(item.income_total), num(item.expense_total)])
  );
  const height = (value) => Math.max(2, Math.round((value / max) * 100));

  chart.innerHTML = months
    .map(
      (item) => `
      <button class="trend" type="button" data-month="${esc(item.month)}"
              aria-current="${item.month === state.month}"
              title="${esc(item.label)} · tulud ${fmt(item.income_total)} · kulud ${fmt(item.expense_total)}">
        <span class="trend-bars">
          <span class="trend-bar trend-bar--in" style="height:${height(num(item.income_total))}%"></span>
          <span class="trend-bar trend-bar--out" style="height:${height(num(item.expense_total))}%"></span>
        </span>
        <span class="trend-label">${monthShort(item.month)}<span class="trend-year">${item.month.slice(0, 4)}</span></span>
      </button>`
    )
    .join('');

  $('#trends-hint').hidden = false;
  if (state.months.length < 2) {
    $('#trends-hint').textContent =
      'Trendi näed siis, kui oled impordinud vähemalt kaks kuud.';
  } else {
    const average = (key) =>
      months.reduce((sum, item) => sum + num(item[key]), 0) / months.length;
    $('#trends-hint').textContent = `${months.length} kuu keskmine: tulud ${fmt(
      average('income_total')
    )} · kulud ${fmt(average('expense_total'))}.`;
  }
}

/* --- tehingute sahtel --------------------------------------------------- */

function categoryOptions(placeholder = '— vali kategooria —', allowCreate = false) {
  const groups = [
    ['expense', 'Kulud'],
    ['income', 'Tulud'],
    ['transfer', 'Ülekanded'],
    ['savings', 'Säästmine'],
  ];

  let html = `<option value="">${esc(placeholder)}</option>`;
  for (const [kind, label] of groups) {
    const items = state.categories.filter((category) => category.kind === kind);
    if (!items.length) continue;
    html += `<optgroup label="${label}">`;
    html += items
      .map((category) => `<option value="${esc(category.name)}">${esc(category.name)}</option>`)
      .join('');
    html += '</optgroup>';
  }
  if (allowCreate) {
    html += '<option value="__new">＋ Uus kategooria…</option>';
  }
  return html;
}

async function openDrawer({ category = null, review = false } = {}) {
  state.drawer.category = category;
  state.drawer.mode = category ? 'category' : review ? 'review' : 'all';
  state.drawer.reviewOnly = review;
  state.drawer.q = '';
  state.drawer.share = '';
  $('#drawer-search').value = '';
  $('#drawer-share').value = '';
  $('#drawer-review').checked = review;
  $('#drawer').showModal();
  await reloadDrawer();
}

async function reloadDrawer() {
  const params = new URLSearchParams({ month: state.month });
  if (state.drawer.category) params.set('category', state.drawer.category);
  state.drawer.rows = await api(`/api/transactions?${params}`);
  renderDrawer();
}

function findSummaryLine(name) {
  const summary = state.detail.summary;
  for (const group of [summary.income, summary.expense, summary.transfers, summary.savings]) {
    const line = group.find((item) => item.name === name);
    if (line) return line;
  }
  return null;
}

const SHARE_LABELS = { shared: 'ühine', direct: 'otsene', excluded: 'välja' };
const SHARE_ORDER = ['shared', 'direct', 'excluded'];

const shareLabel = (mode) => SHARE_LABELS[mode] || 'ühine';

function effectiveShare(tx) {
  const category = state.categories.find((item) => item.name === tx.category);
  return tx.share_mode || category?.share_mode || 'excluded';
}

async function cycleShare(button) {
  const id = Number(button.dataset.shareId);
  const current = button.dataset.mode;
  const next = SHARE_ORDER[(SHARE_ORDER.indexOf(current) + 1) % SHARE_ORDER.length];

  button.disabled = true;
  try {
    await api(`/api/transactions/${id}/share`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ mode: next }),
    });

    const tx = state.drawer.rows.find((item) => item.id === id);
    if (tx) tx.share_mode = next;

    button.dataset.mode = next;
    button.dataset.override = 'true';
    button.textContent = shareLabel(next);
  } catch (error) {
    toast(error.message, 'bad');
  } finally {
    button.disabled = false;
  }
}

function renderDrawer() {
  const title =
    state.drawer.category ||
    (state.drawer.mode === 'review' ? 'Kategoriseerimata' : 'Kõik tehingud');
  $('#drawer-title').textContent = title;
  $('#drawer-kicker').textContent = state.detail?.label || '';

  renderDrawerHeader();
  renderBreakdown();
  renderDrawerRows();
}

function renderDrawerHeader() {
  const line = state.drawer.category ? findSummaryLine(state.drawer.category) : null;

  if (line) {
    if (line.kind === 'transfer' || line.kind === 'savings') {
      const net = num(line.credit) - num(line.debit);
      $('#drawer-total').textContent = (net < 0 ? '−' : '+') + fmt(net);
    } else {
      const value =
        line.kind === 'income'
          ? num(line.credit) - num(line.debit)
          : num(line.debit) - num(line.credit);
      $('#drawer-total').textContent = fmt(value);
    }
  } else {
    $('#drawer-total').textContent = '';
  }
  $('#drawer-count').textContent = plural(state.drawer.rows.length, 'tehing', 'tehingut');

  const budget = state.drawer.category
    ? (state.detail?.budgets?.items || []).find(
        (item) => item.category === state.drawer.category
      )
    : null;
  const budgetElement = $('#drawer-budget');

  if (budget) {
    const remaining = Number(budget.remaining);
    budgetElement.hidden = false;
    budgetElement.dataset.over = String(remaining < 0);
    budgetElement.textContent =
      remaining >= 0
        ? `Eelarve ${fmt(budget.limit)} · jäänud ${fmt(remaining)}`
        : `Eelarve ${fmt(budget.limit)} · ületatud ${fmt(Math.abs(remaining))}`;
  } else {
    budgetElement.hidden = true;
  }
}

function renderBreakdown() {
  const container = $('#drawer-breakdown');
  if (!state.drawer.rows.length) {
    container.innerHTML = '';
    return;
  }

  const groups = new Map();
  for (const tx of state.drawer.rows) {
    const name = tx.counterparty || 'Nimetu';
    const group = groups.get(name) || { name, total: 0, count: 0 };
    group.total += num(tx.amount);
    group.count += 1;
    groups.set(name, group);
  }

  const list = [...groups.values()]
    .sort((a, b) => b.total - a.total)
    .slice(0, 6);
  const max = Math.max(1, ...list.map((group) => group.total));

  container.innerHTML =
    '<p class="breakdown-title">Kaupmehed</p>' +
    list
      .map(
        (group) => `
        <div class="bd-row" style="--share:${(group.total / max).toFixed(4)}">
          <span class="bd-name" title="${esc(group.name)}">${esc(group.name)}</span>
          <span class="bd-amount">${fmt(group.total)}<span class="bd-count"> · ${group.count}</span></span>
        </div>`
      )
      .join('');
}

function visibleDrawerRows() {
  const needle = state.drawer.q.trim().toLowerCase();
  return state.drawer.rows.filter((tx) => {
    if (state.drawer.reviewOnly && tx.category) return false;
    if (state.drawer.share && effectiveShare(tx) !== state.drawer.share) return false;
    if (!needle) return true;
    return `${tx.counterparty} ${tx.description}`.toLowerCase().includes(needle);
  });
}

function renderDrawerRows() {
  const body = $('#drawer-list');
  const rows = visibleDrawerRows();
  const options = categoryOptions('— vali kategooria —', true);

  body.innerHTML = rows
    .map((tx) => {
      const category = state.categories.find((item) => item.name === tx.category);
      const effective = effectiveShare(tx);
      const shareable =
        tx.direction === 'D' && (!category || category.kind === 'expense');
      const shareButton = shareable
        ? `<button class="share-btn" type="button" data-share-id="${tx.id}"
                   data-mode="${effective}" data-override="${tx.share_mode ? 'true' : 'false'}"
                   title="Klõpsa: ühine → otsene → välja">${shareLabel(effective)}</button>`
        : '';

      return `
      <li class="drow" data-id="${tx.id}">
        <button class="drow-main" type="button" aria-expanded="false">
          <span class="drow-date">${dayMonth(tx.date)}</span>
          <span class="drow-payee">${tx.manual_entry ? '<span class="drow-dot" title="Käsitsi lisatud"></span>' : ''}${esc(tx.counterparty) || '—'}${(tx.attachments || []).length ? '<span class="drow-tag">tšekk</span>' : ''}</span>
          <span class="drow-amount" data-dir="${tx.direction === 'D' ? 'out' : 'in'}">${signed(tx.amount, tx.direction)}</span>
        </button>
        <div class="drow-sub">
          <span class="drow-desc" title="${esc(tx.description)}">${esc(tx.description)}</span>
          ${shareButton}
          <label class="sr-only" for="cat-${tx.id}">Kategooria</label>
          <select class="cat-select" id="cat-${tx.id}" data-id="${tx.id}" data-empty="${tx.category ? 'false' : 'true'}">
            ${options}
          </select>
        </div>
        <div class="drow-detail" hidden>
          <dl>
            <dt>Selgitus</dt><dd>${esc(tx.description) || '—'}</dd>
            ${tx.receipt ? `<dt>Tšekk</dt><dd>${esc(tx.receipt)}</dd>` : ''}
            <dt>Arhiveerimistunnus</dt><dd>${esc(tx.archive_id) || '—'}</dd>
            <dt>Suund</dt><dd>${tx.direction === 'D' ? 'deebet (välja)' : 'kreedit (sisse)'}</dd>
            <dt>Kategooria allikas</dt><dd>${
              tx.source === 'manual'
                ? 'käsitsi'
                : tx.matched_rule
                  ? 'reegel: ' + esc(tx.matched_rule)
                  : '—'
            }</dd>
          </dl>
          <div class="drow-files">
            ${(tx.attachments || [])
              .map(
                (item) => `
              <span class="file-chip">
                <a href="${endpoint(item.url)}" target="_blank" rel="noopener">${esc(
                  item.filename
                )}</a>
                <button class="file-del" type="button" data-delete-attachment="${
                  item.id
                }" title="Eemalda fail">×</button>
              </span>`
              )
              .join('')}
            <label class="file-add">
              <input type="file" accept="image/*,application/pdf"
                     data-attach-tx="${tx.id}" hidden>
              <span class="mini-btn">Lisa tšekk</span>
            </label>
          </div>
          ${tx.manual_entry ? `<button class="mini-btn" type="button" data-delete-tx="${tx.id}">Kustuta kanne</button>` : ''}
        </div>
      </li>`;
    })
    .join('');

  $$('.cat-select', body).forEach((select) => {
    const tx = state.drawer.rows.find((item) => String(item.id) === select.dataset.id);
    select.value = tx?.category || '';
  });

  $('#drawer-empty').hidden = rows.length > 0;
  $('#drawer-empty').textContent = state.drawer.category
    ? `Kõik kategooria „${state.drawer.category}” tehingud on ümber märgitud.`
    : 'Ükski tehing ei vasta filtrile.';
}

async function onCategoryChange(select) {
  const id = Number(select.dataset.id);
  const category = select.value;
  if (!category) return;

  const tx = state.drawer.rows.find((item) => item.id === id);
  const previous = tx?.category || '';

  select.disabled = true;
  try {
    const updated = await api(`/api/transactions/${id}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ category }),
    });

    if (tx) Object.assign(tx, updated);
    select.dataset.empty = 'false';

    await refreshDetail();

    if (state.drawer.mode === 'category' && category !== state.drawer.category) {
      await reloadDrawer();
    } else {
      renderDrawerHeader();
      renderBreakdown();
      renderDrawerRows();
    }

    toast(`Salvestatud: ${category}`, 'ok', {
      actionLabel: tx?.suggested_pattern ? 'Jäta meelde' : null,
      onAction: () => openRuleDialog(tx, category),
    });
  } catch (error) {
    select.value = previous;
    toast(error.message, 'bad');
  } finally {
    select.disabled = false;
  }
}

/* --- reegli dialoog ----------------------------------------------------- */

function openRuleDialog(tx, category) {
  if (!tx) return;
  $('#rule-pattern').value = tx.suggested_pattern || '';
  const select = $('#rule-category');
  select.innerHTML = categoryOptions('— vali kategooria —');
  select.value = category;
  $('#rule-field').value = 'counterparty';
  $('#rule-apply').checked = true;
  $('#rule-dialog').showModal();
  $('#rule-pattern').focus();
  $('#rule-pattern').select();
}

async function saveRule(event) {
  event.preventDefault();
  const pattern = $('#rule-pattern').value.trim();
  const category = $('#rule-category').value;
  if (!pattern || !category) return;

  try {
    const result = await api(
      '/api/rules',
      jsonPost({
        pattern,
        category,
        field: $('#rule-field').value,
        apply_existing: $('#rule-apply').checked,
      })
    );

    $('#rule-dialog').close();
    toast(
      result.applied
        ? `Reegel salvestatud · ${plural(result.applied, 'tehing uuendatud', 'tehingut uuendatud')}`
        : 'Reegel salvestatud',
      'ok'
    );

    await loadRules();
    await loadMonths();
    await refreshDetail();
    if ($('#drawer').open) await reloadDrawer();
  } catch (error) {
    toast(error.message, 'bad');
  }
}

/* --- käsitsi kanne ------------------------------------------------------ */

function lastDayOfMonth(month) {
  const [year, index] = month.split('-').map(Number);
  const day = new Date(Date.UTC(year, index, 0)).getUTCDate();
  return `${month}-${String(day).padStart(2, '0')}`;
}

function fillManualCategories() {
  const kind = $('#manual-direction').value === 'D' ? 'expense' : 'income';
  $('#manual-category').innerHTML =
    state.categories
      .filter((category) => category.kind === kind)
      .map((category) => `<option value="${esc(category.name)}">${esc(category.name)}</option>`)
      .join('') + '<option value="__new">＋ Uus kategooria…</option>';
}

function openManualDialog() {
  const now = new Date();
  const today = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(
    now.getDate()
  ).padStart(2, '0')}`;
  const currentMonth = today.slice(0, 7);

  $('#manual-date').value =
    state.month === currentMonth ? today : lastDayOfMonth(state.month);
  $('#manual-amount').value = '';
  $('#manual-payee').value = '';
  $('#manual-note').value = '';
  $('#manual-receipt').value = '';
  $('#manual-direction').value = 'D';
  fillManualCategories();
  $('#manual-share').value = 'inherit';

  $('#manual-profile').innerHTML = state.profiles
    .map(
      (profile) => `<option value="${esc(profile.slug)}">${esc(profile.name)}</option>`
    )
    .join('');
  $('#manual-profile').value = state.profile;

  $('#manual-dialog').showModal();
  $('#manual-amount').focus();
}

async function saveManual(event) {
  event.preventDefault();
  const amount = $('#manual-amount').value.trim();
  if (!amount) return;

  const target = $('#manual-profile').value || state.profile;

  try {
    await api(
      '/api/transactions',
      jsonPost({
        date: $('#manual-date').value,
        direction: $('#manual-direction').value,
        amount,
        category: $('#manual-category').value,
        counterparty: $('#manual-payee').value.trim(),
        description: $('#manual-note').value.trim(),
        share_mode: $('#manual-share').value,
        receipt: $('#manual-receipt').value.trim(),
      }),
      target
    );

    $('#manual-dialog').close();

    if (target === state.profile) {
      await loadMonths();
      await refreshDetail();
      toast('Kanne lisatud', 'ok');
    } else {
      const name = state.profiles.find((item) => item.slug === target)?.name || '';
      toast(`Kanne lisatud profiili ${name}`, 'ok');
    }
  } catch (error) {
    toast(error.message, 'bad');
  }
}

async function deleteManualTransaction(id) {
  if (!window.confirm('Kustutada see käsitsi lisatud kanne?')) return;
  try {
    await api(`/api/transactions/${id}`, { method: 'DELETE' });
    await loadMonths();
    await refreshDetail();
    if ($('#drawer').open) await reloadDrawer();
    toast('Kanne kustutatud', 'ok');
  } catch (error) {
    toast(error.message, 'bad');
  }
}

async function uploadAttachment(input) {
  const file = input.files?.[0];
  const txId = input.dataset.attachTx;
  if (!file || !txId) return;

  const body = new FormData();
  body.append('file', file);

  try {
    await api(`/api/transactions/${txId}/attachments`, { method: 'POST', body });
    toast('Tšekk lisatud', 'ok');
    await reloadDrawer();
  } catch (error) {
    toast(error.message, 'bad');
  }
}

async function deleteAttachment(id) {
  if (!window.confirm('Eemalda see fail?')) return;
  try {
    await api(`/api/attachments/${id}`, { method: 'DELETE' });
    await reloadDrawer();
    toast('Fail eemaldatud', 'ok');
  } catch (error) {
    toast(error.message, 'bad');
  }
}

/* --- uus kategooria valiku seest ---------------------------------------- */

let newCategoryContext = null;

function openNewCategoryDialog(context) {
  newCategoryContext = context;
  $('#new-category-kind-dialog').value =
    context.direction === 'K' ? 'income' : 'expense';
  $('#new-category-name-dialog').value = '';
  $('#new-category-note').textContent =
    context.mode === 'drawer'
      ? 'Kategooria määratakse kohe sellele tehingule.'
      : 'Kategooria lisatakse valikusse.';
  $('#new-category-dialog').showModal();
  $('#new-category-name-dialog').focus();
}

async function saveNewCategory(event) {
  event.preventDefault();
  const name = $('#new-category-name-dialog').value.trim();
  const kind = $('#new-category-kind-dialog').value;
  if (!name) return;

  try {
    const category = await api('/api/categories', jsonPost({ name, kind }));

    if (newCategoryContext?.mode === 'drawer' && newCategoryContext.txId) {
      await api(`/api/transactions/${newCategoryContext.txId}`, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ category: category.name }),
      });
    }

    $('#new-category-dialog').close();
    await afterCategoryCreate(category.name);
    toast(`Kategooria „${category.name}” loodud`, 'ok');
  } catch (error) {
    toast(error.message, 'bad');
  }
}

async function afterCategoryCreate(preselect) {
  state.categories = await api('/api/categories');
  await loadBudgets();
  await loadRules();
  await loadMonths();
  if (state.month) await refreshDetail();
  if ($('#drawer').open) await reloadDrawer();
  if ($('#settings').open) renderSettings();

  if ($('#manual-dialog').open) {
    fillManualCategories();
    if (preselect) $('#manual-category').value = preselect;
  }
}

/* --- seaded ------------------------------------------------------------- */

function openSettings() {
  renderSettings();
  $('#settings').showModal();
}

function renderSettings() {
  renderBudgetForm();
  renderCategoryForm();

  $('#household-size').value = state.settings.household_size || 3;
  $('#ward-profile').innerHTML =
    '<option value="">— pole valitud —</option>' +
    state.profiles
      .map((profile) => `<option value="${esc(profile.slug)}">${esc(profile.name)}</option>`)
      .join('');
  $('#ward-profile').value = state.settings.ward_profile || '';
  $('#period-start').value = state.settings.period_start || '';
  $('#period-hint').textContent = state.settings.period_start
    ? `kuni ${periodEnd(state.settings.period_start)}`
    : '';
  $('#family-names').value = (state.settings.family_names || []).join(', ');
  $('#housing-value').value = state.settings.housing_value ?? 0;
  $('#meals-value').value = state.settings.meals_value ?? 0;
  $('#laundry-value').value = state.settings.laundry_value ?? 0;
  $('#vehicle-value').value = state.settings.vehicle_value ?? 0;
  $('#court-note').value = state.settings.court_note || '';
  renderShareForm();

  $('#profile-list').innerHTML = state.profiles
    .map(
      (profile) => `
      <li>
        <span class="${profile.slug === state.profile ? 'is-active' : ''}">${esc(profile.name)}${
          profile.slug === state.profile ? ' · aktiivne' : ''
        }</span>
        <button class="mini-btn" type="button" data-delete-profile="${esc(profile.slug)}"
          ${state.profiles.length === 1 ? 'disabled' : ''}>Kustuta</button>
      </li>`
    )
    .join('');

  $('#rule-list').innerHTML = state.rules
    .map(
      (rule) => `
      <li>
        <span>${esc(rule.pattern)} <span class="meta">→ ${esc(rule.category)}</span></span>
        <button class="mini-btn" type="button" data-delete-rule="${rule.id}">Kustuta</button>
      </li>`
    )
    .join('');

  $('#rules-empty').hidden = state.rules.length > 0;
}

function renderBudgetForm() {
  const values = new Map(state.budgets.map((item) => [item.category, item.amount]));
  const expenses = state.categories.filter((category) => category.kind === 'expense');

  $('#budget-form').innerHTML = expenses
    .map((category) => {
      const value = (values.get(category.name) || '').replace('.', ',');
      return `
        <label class="budget-field">
          <span>${esc(category.name)}</span>
          <input type="text" inputmode="decimal" autocomplete="off"
                 data-budget="${esc(category.name)}" value="${esc(value)}" placeholder="—">
        </label>`;
    })
    .join('');
}

function renderCategoryForm() {
  const groups = [
    ['expense', 'Kulud'],
    ['income', 'Tulud'],
    ['transfer', 'Ülekanded'],
    ['savings', 'Säästmine'],
  ];

  $('#category-form').innerHTML = groups
    .map(([kind, label]) => {
      const items = state.categories.filter((category) => category.kind === kind);
      if (!items.length) return '';
      return (
        `<p class="category-group">${label}</p>` +
        items
          .map(
            (category) => `
          <label class="category-field">
            <span class="sr-only">Kategooria nimi</span>
            <input type="text" maxlength="80"
                   data-category-rename="${esc(category.name)}" value="${esc(category.name)}">
          </label>`
          )
          .join('')
      );
    })
    .join('');

  const options = state.categories
    .map((category) => `<option value="${esc(category.name)}">${esc(category.name)}</option>`)
    .join('');

  $('#merge-source').innerHTML = options;
  $('#merge-target').innerHTML = options;
}

function renderShareForm() {
  const expenses = state.categories.filter((category) => category.kind === 'expense');
  const option = (value, label, selected) =>
    `<option value="${value}" ${selected === value ? 'selected' : ''}>${label}</option>`;

  $('#share-form').innerHTML = expenses
    .map(
      (category) => `
      <label class="share-field">
        <span>${esc(category.name)}</span>
        <select data-share-category="${esc(category.name)}">
          ${option('shared', 'Ühine', category.share_mode)}
          ${option('direct', 'Otsene', category.share_mode)}
          ${option('excluded', 'Välja', category.share_mode)}
        </select>
      </label>`
    )
    .join('');
}

async function reloadAfterCategoryEdit() {
  if ($('#drawer').open) $('#drawer').close();
  state.categories = await api('/api/categories');
  await loadBudgets();
  await loadRules();
  await loadMonths();
  if (state.month) await refreshDetail();
  if ($('#settings').open) renderSettings();
}

async function addCategory(event) {
  event.preventDefault();
  const name = $('#new-category-name').value.trim();
  const kind = $('#new-category-kind').value;
  if (!name) return;

  try {
    await api('/api/categories', jsonPost({ name, kind }));
    $('#new-category-name').value = '';
    await reloadAfterCategoryEdit();
    toast(`Kategooria „${name}” loodud`, 'ok');
  } catch (error) {
    toast(error.message, 'bad');
  }
}

async function addProfile(event) {
  event.preventDefault();
  const name = $('#profile-name').value.trim();
  if (!name) return;

  try {
    const profile = await api('/api/profiles', jsonPost({ name }));
    $('#profile-name').value = '';
    state.profiles = await api('/api/profiles');
    await switchProfile(profile.slug);
    $('#settings').close();
    toast(`Profiil „${profile.name}” loodud`, 'ok');
  } catch (error) {
    toast(error.message, 'bad');
  }
}

async function deleteProfile(slug) {
  const profile = state.profiles.find((item) => item.slug === slug);
  if (!profile) return;
  if (!window.confirm(`Kustutada profiil „${profile.name}” ja kõik selle andmed?`)) return;

  try {
    await api(`/api/profiles/${encodeURIComponent(slug)}`, { method: 'DELETE' });
    state.profiles = await api('/api/profiles');
    if (state.profile === slug) {
      await switchProfile(state.profiles[0].slug);
    } else {
      renderProfileSelect();
    }
    renderSettings();
    toast('Profiil kustutatud', 'ok');
  } catch (error) {
    toast(error.message, 'bad');
  }
}

async function deleteRule(ruleId) {
  try {
    await api(`/api/rules/${ruleId}`, { method: 'DELETE' });
    await loadRules();
    renderSettings();
    toast('Reegel kustutatud', 'ok');
  } catch (error) {
    toast(error.message, 'bad');
  }
}

/* --- import ------------------------------------------------------------- */

async function importFile(file) {
  if (!file) return;
  if (!/\.csv$/i.test(file.name)) {
    toast('Palun vali CSV-fail.', 'bad');
    return;
  }

  const body = new FormData();
  body.append('file', file);

  try {
    const result = await api('/api/import', { method: 'POST', body });
    await loadMonths();

    const target = result.month || state.month;
    if (target) await selectMonth(target);

    const sameMonth =
      result.period_start &&
      result.period_end &&
      result.period_start.slice(0, 7) === result.period_end.slice(0, 7);
    const prefix = sameMonth
      ? `${result.month_label || ''} · `
      : result.period_start
        ? `${formatPeriod(result.period_start, result.period_end)} · `
        : '';

    const bank = result.bank ? ` · ${result.bank}` : '';
    const review = result.unreviewed
      ? ` · ${result.unreviewed} vajab kategooriat`
      : '';
    if (result.already_imported) {
      toast(`${prefix}${result.message}${bank}${review}`, 'ok');
    } else if (result.check_count === 0) {
      toast(`${prefix}${result.message}${bank}${review} · saldokontroll puudub`, 'ok');
    } else if (result.reconciled) {
      toast(`${prefix}${result.message}${bank}${review} · kontrollitud`, 'ok');
    } else {
      toast(`${prefix}${result.message}${bank}${review} · kontroll ei klapi, vaata saldot`, 'bad');
    }
  } catch (error) {
    toast(error.message, 'bad');
  }
}

/* --- teated ja olekud --------------------------------------------------- */

let toastTimer;

function hideToast() {
  $('#toast').hidden = true;
}

function toast(message, kind = 'ok', options = {}) {
  const { actionLabel = null, onAction = null, duration = 7000 } = options;
  const element = $('#toast');

  element.innerHTML = `<span>${esc(message)}</span>`;

  if (actionLabel) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'toast-action';
    button.textContent = actionLabel;
    button.addEventListener('click', () => {
      hideToast();
      onAction?.();
    });
    element.appendChild(button);
  }

  element.className = kind === 'bad' ? 'toast toast--bad' : 'toast';

  /* Modaalne dialoog on top-layer'is ja katab lehe — teade peab selle sees
     olema, muidu ei jõua klõps kohale ega ole teade nähtav. */
  const host = [...document.querySelectorAll('dialog[open]')].pop() || document.body;
  if (element.parentElement !== host) host.appendChild(element);

  element.hidden = false;

  clearTimeout(toastTimer);
  toastTimer = setTimeout(hideToast, duration);
}

function showEmpty() {
  state.detail = null;
  $('#sheet').hidden = true;
  $('#empty').hidden = false;
  $('#month-select').innerHTML = '<option>—</option>';
}

/* --- eestkoste ---------------------------------------------------------- */

function printedDate() {
  const now = new Date();
  return `${String(now.getDate()).padStart(2, '0')}.${String(
    now.getMonth() + 1
  ).padStart(2, '0')}.${now.getFullYear()}`;
}

async function openGuardianDialog() {
  state.guardianTab = 'month';
  state.guardianPeriod = null;

  try {
    state.guardianMonth = await api(`/api/guardianship/month?month=${state.month}`);
  } catch (error) {
    toast(error.message, 'bad');
    return;
  }

  renderGuardianMonth(state.guardianMonth);
  setGuardianTab('month');
  $('#guardian-dialog').showModal();
}

function setGuardianTab(tab) {
  state.guardianTab = tab;
  $$('[data-guardian-tab]').forEach((button) =>
    button.classList.toggle('is-active', button.dataset.guardianTab === tab)
  );
  $('#guardian-month').hidden = tab !== 'month';
  $('#guardian-year').hidden = tab !== 'year';
}

function renderGuardianMonth(data) {
  const rows = [
    `<div class="guardian-row"><span>Ühised kulud (${data.shared_count} tehingut)</span><b>${fmt(
      data.shared_total
    )}</b></div>`,
    `<div class="guardian-row"><span>÷ ${data.household_size} liiget</span><b>${fmt(
      data.ward_share
    )}</b></div>`,
    `<div class="guardian-row"><span>Otsesed kulud (${data.direct_count})</span><b>${fmt(
      data.direct_total
    )}</b></div>`,
    `<div class="guardian-row guardian-row--total"><span>Eestkostetava osa kokku</span><b>${fmt(
      data.ward_total
    )}</b></div>`,
  ];

  if (num(data.direct_ward)) {
    rows.push(
      `<div class="guardian-row guardian-row--sub"><span>sh tema kontolt juba tasutud</span><b>${fmt(
        data.direct_ward
      )}</b></div>`
    );
  }

  rows.push(
    `<div class="guardian-row guardian-row--due"><span>Ülekandega tasuda</span><b>${fmt(
      data.transfer_total
    )}</b></div>`
  );

  if (num(data.excluded_total)) {
    rows.push(
      `<div class="guardian-row"><span>Välja jäetud (ei lähe aruandesse)</span><b>${fmt(
        num(data.excluded_total)
      )}</b></div>`
    );
  }

  if (data.family && num(data.family.total)) {
    rows.push(
      `<div class="guardian-row guardian-row--family"><span>Pere panus (hinnanguline, ei küsita)</span><b>${fmt(
        data.family.total
      )}</b></div>`
    );
    rows.push(
      `<p class="guardian-hint">eluase ${fmt(data.family.housing)} · söögivalmistamine ${fmt(
        data.family.meals
      )} · pesu ${fmt(data.family.laundry)} · sõiduk ${fmt(data.family.vehicle)}</p>`
    );
  }

  if (num(data.paid_total)) {
    rows.push(
      `<div class="guardian-row"><span>Tasutud (katab seda kuud)</span><b>${fmt(
        data.paid_total
      )}</b></div>`
    );
    if (num(data.ward_total)) {
      rows.push(
        `<div class="guardian-row"><span>Vahe (tasutud − ülekandega tasuda)</span><b>${signedMoney(
          num(data.difference),
          true
        )}</b></div>`
      );
    }
  }

  const hints = (data.made_payments || [])
    .filter((item) => item.covers !== data.month)
    .map(
      (item) =>
        `Selle kuu ülekanne ${fmt(item.amount)} (${shortDate(
          item.date
        )}) katab ${monthLabel(item.covers)}.`
    );

  $('#guardian-month-summary').innerHTML =
    rows.join('') +
    (hints.length ? `<p class="guardian-hint">${hints.join(' ')}</p>` : '');
}

async function loadGuardianPeriod() {
  state.guardianPeriod = await api('/api/guardianship/period');
  renderGuardianPeriod(state.guardianPeriod);
}

function renderGuardianPeriod(data) {
  const ward = data.ward?.name;
  const note = ward
    ? ''
    : '<div class="guardian-row"><span>Eestkostetav on valimata — sissetulekud jäävad tühjaks</span><b>—</b></div>';

  $('#guardian-period').textContent = `Periood ${formatPeriod(
    data.period_start,
    data.period_end
  )}`;

  $('#guardian-year-summary').innerHTML =
    note +
    `
    <div class="guardian-row"><span>Sissetulekud (${esc(ward || 'eestkostetav')})</span><b>${fmt(
      data.income_total
    )}</b></div>
    <div class="guardian-row"><span>Kulud kokku (${data.months_count} kuud)</span><b>${fmt(
      data.expense_total
    )}</b></div>
    <div class="guardian-row guardian-row--total"><span>Keskmine kulu kuus</span><b>${fmt(
      data.expense_average
    )}</b></div>` +
    (num(data.direct_ward_total)
      ? `<div class="guardian-row guardian-row--sub"><span>sh tema kontolt juba tasutud</span><b>${fmt(
          data.direct_ward_total
        )}</b></div>`
      : '') +
    `<div class="guardian-row guardian-row--due"><span>Ülekandega tasuda</span><b>${fmt(
      data.transfer_total
    )}</b></div>` +
    (data.family && num(data.family.total)
      ? `<div class="guardian-row guardian-row--family"><span>Pere panus aruandeperioodil (hinnanguline)</span><b>${fmt(
          data.family.total
        )}</b></div>`
      : '') +
    (num(data.paid_total)
      ? `
    <div class="guardian-row"><span>Tasutud ülekanded</span><b>${fmt(
      data.paid_total
    )}</b></div>
    <div class="guardian-row"><span>Vahe (tasutud − ülekandega tasuda)</span><b>${signedMoney(
      num(data.difference),
      true
    )}</b></div>`
      : '');
}

async function createGuardianReport(event) {
  event.preventDefault();

  try {
    if (state.guardianTab === 'month') {
      if (!state.guardianMonth) return;
      $('#report-paper').innerHTML = guardianMonthReport(state.guardianMonth);
    } else {
      if (!state.guardianPeriod) await loadGuardianPeriod();
      $('#report-paper').innerHTML = guardianPeriodReport(state.guardianPeriod);
    }

    $('#guardian-dialog').close();
    $('#report-view').hidden = false;
    document.body.classList.add('report-open');
    $('#report-view').scrollTop = 0;
  } catch (error) {
    toast(error.message, 'bad');
  }
}

function guardianPlan(data) {
  const size = data.household_size || 1;
  const lines = (data.categories || [])
    .map((item) => ({
      name: item.name,
      amount:
        Math.round(
          (num(item.shared) / size + num(item.direct_others)) * 100
        ) / 100,
    }))
    .filter((item) => item.amount > 0.004)
    .sort((a, b) => b.amount - a.amount);

  const total = num(data.transfer_total ?? data.ward_total);
  const sum = lines.reduce((acc, item) => acc + item.amount, 0);
  const diff = Math.round((total - sum) * 100) / 100;
  if (lines.length && Math.abs(diff) >= 0.005) {
    lines[0].amount = Math.round((lines[0].amount + diff) * 100) / 100;
  }
  return { lines, total };
}

function guardianMonthReport(data) {
  const plan = guardianPlan(data);
  const rows = data.categories
    .filter((item) => num(item.shared) || num(item.direct) || num(item.excluded))
    .map(
      (item) => `
      <tr>
        <td>${esc(item.name)}</td>
        <td class="num">${num(item.shared) ? fmt(item.shared) : '—'}</td>
        <td class="num">${num(item.direct) ? fmt(item.direct) : '—'}</td>
        <td class="num">${num(item.excluded) ? fmt(item.excluded) : '—'}</td>
      </tr>`
    )
    .join('');

  return `
    <header class="report-head">
      <p class="report-brand">Kuluraamat · eestkoste</p>
      <h1>Eestkoste aruanne</h1>
      <p class="report-meta">${esc(data.label)} · leibkonnas ${data.household_size} liiget</p>
      <p class="report-meta">Prinditud ${printedDate()}</p>
    </header>

    <section class="report-summary">
      <h2>Arvutus</h2>
      <table class="report-table">
        <tbody>
          <tr><td>Ühised kulud (${data.shared_count} tehingut)</td><td class="num">${fmt(
            data.shared_total
          )}</td></tr>
          <tr><td>Ühe liikme osa (÷ ${data.household_size})</td><td class="num">${fmt(
            data.ward_share
          )}</td></tr>
          <tr><td>Otsesed kulud (${data.direct_count})</td><td class="num">${fmt(
            data.direct_total
          )}</td></tr>
          <tr><td><b>Eestkostetava osa kokku</b></td><td class="num"><b>${fmt(
            data.ward_total
          )}</b></td></tr>
          ${
            num(data.direct_ward)
              ? `<tr><td>sh tema kontolt juba tasutud</td><td class="num">${fmt(
                  data.direct_ward
                )}</td></tr>`
              : ''
          }
          <tr><td><b>Ülekandega tasuda</b></td><td class="num"><b>${fmt(
            data.transfer_total
          )}</b></td></tr>
          <tr><td>Välja jäetud (ei lähe aruandesse)</td><td class="num">${fmt(
            data.excluded_total
          )}</td></tr>
          ${
            num(data.paid_total)
              ? `<tr><td>Tasutud (katab seda kuud)</td><td class="num">${fmt(
                  data.paid_total
                )}</td></tr>
                 ${
                   num(data.ward_total)
                     ? `<tr><td><b>Vahe (tasutud − ülekandega tasuda)</b></td><td class="num"><b>${signedMoney(
                         num(data.difference),
                         true
                       )}</b></td></tr>`
                     : ''
                 }`
              : ''
          }
        </tbody>
      </table>
    </section>

    ${
      data.family && num(data.family.total)
        ? `<section class="report-section">
      <h2>Pere panus (hinnanguline, ei küsita)<span>${fmt(
        data.family.total
      )}</span></h2>
      <table class="report-table">
        <tbody>
          <tr><td>Eestkostetava oma tulu</td><td class="num">${fmt(
            data.income_total
          )}</td></tr>
          <tr><td>Arvestatud kulud</td><td class="num">${fmt(data.ward_total)}</td></tr>
          <tr><td>Vahe (tulu − kulu)</td><td class="num">${signedMoney(
            num(data.income_total) - num(data.ward_total),
            true
          )}</td></tr>
          <tr><td>Eluase (üüri ekvivalent, ilma kommunaalideta)</td><td class="num">${fmt(
            data.family.housing
          )}</td></tr>
          <tr><td>Söögivalmistamine (töö; toiduained on juba kuludes)</td><td class="num">${fmt(
            data.family.meals
          )}</td></tr>
          <tr><td>Pesu ja koristus</td><td class="num">${fmt(
            data.family.laundry
          )}</td></tr>
          <tr><td>Sõiduk (kulum, kindlustus, juhtimine; kütus on juba kuludes)</td><td class="num">${fmt(
            data.family.vehicle
          )}</td></tr>
          <tr><td><b>Pere panus kokku</b></td><td class="num"><b>${fmt(
            data.family.total
          )}</b></td></tr>
        </tbody>
      </table>
      <p class="report-desc">Hinnangulised väärtused, mida pere pakub tasuta ega küsi eestkostetavalt. Toiduained, elekter ja kütus on juba eestkostetava kuludes.</p>
    </section>`
        : ''
    }

    <section class="report-section">
      <h2>Kulud kategooriate kaupa</h2>
      <table class="report-table">
        <thead>
          <tr><th>Kategooria</th><th class="num">Ühine</th><th class="num">Otsene</th><th class="num">Välja</th></tr>
        </thead>
        <tbody>${rows}</tbody>
        <tfoot>
          <tr><td>Kokku</td><td class="num">${fmt(data.shared_total)}</td><td class="num">${fmt(
            data.direct_total
          )}</td><td class="num">${fmt(data.excluded_total)}</td></tr>
        </tfoot>
      </table>
    </section>

    <section class="report-section">
      <h2>Ülekandeplaan<span>${fmt(plan.total)}</span></h2>
      <table class="report-table">
        <thead>
          <tr><th>Kategooria</th><th>Selgitus</th><th class="num">Summa</th></tr>
        </thead>
        <tbody>
          ${plan.lines
            .map(
              (item) => `
            <tr>
              <td>${esc(item.name)}</td>
              <td class="report-desc">Eestkoste osa ${esc(
                monthLabel(data.month)
              )} · ${esc(item.name)}</td>
              <td class="num">${fmt(item.amount)}</td>
            </tr>`
            )
            .join('')}
        </tbody>
        <tfoot>
          <tr><td colspan="2">Kokku</td><td class="num">${fmt(plan.total)}</td></tr>
        </tfoot>
      </table>
      <p class="report-desc">Selgitused on mõeldud pangaülekande selgituse väljale.</p>
    </section>

    ${
      data.payments.length
        ? `<section class="report-section">
      <h2>Tasutud ülekanded (katavad seda kuud)<span>${fmt(
        data.paid_total
      )}</span></h2>
      <table class="report-table">
        <thead>
          <tr><th>Makse kuupäev</th><th>Katab</th><th>Saaja</th><th>Selgitus</th><th class="num">Summa</th></tr>
        </thead>
        <tbody>
          ${data.payments
            .map(
              (item) => `
            <tr>
              <td>${shortDate(item.date)}</td>
              <td>${esc(monthLabel(item.covers))}</td>
              <td>${esc(item.counterparty)}</td>
              <td class="report-desc">${esc(item.description)}</td>
              <td class="num">${fmt(item.amount)}</td>
            </tr>`
            )
            .join('')}
        </tbody>
        <tfoot>
          <tr><td colspan="4">Kokku</td><td class="num">${fmt(data.paid_total)}</td></tr>
        </tfoot>
      </table>
    </section>`
        : ''
    }

    ${
      data.court_note
        ? `<section class="report-section">
      <h2>Märkus kohtule</h2>
      <p class="report-note">${esc(data.court_note).replace(/\n/g, '<br>')}</p>
    </section>`
        : ''
    }

    <footer class="report-foot">Kuluraamat · ${esc(
      data.label
    )} · ühine ÷ ${data.household_size}, otsene 100%, välja 0%${
      data.family && num(data.family.total)
        ? ` · pere panus (hinnanguline) ${fmt(data.family.total)} €/kuu`
        : ''
    }</footer>`;
}

function guardianPeriodReport(data) {
  const ward = data.ward?.name || 'eestkostetav';
  const monthsCount = data.months_count || 1;
  const shareTotal = data.months.reduce((sum, item) => sum + num(item.ward_share), 0);

  const incomeRows = data.income.length
    ? data.income
        .map(
          (item) =>
            `<tr><td>${esc(item.name)}</td><td class="num">${item.count}</td><td class="num">${fmt(
              item.total
            )}</td></tr>`
        )
        .join('')
    : '<tr><td colspan="3" class="report-desc">Sissetulekuid ei ole märgitud.</td></tr>';

  const monthRows = data.months
    .map(
      (item) => `
      <tr>
        <td>${esc(item.label)}</td>
        <td class="num">${fmt(item.shared_total)}</td>
        <td class="num">${fmt(item.ward_share)}</td>
        <td class="num">${fmt(item.direct)}</td>
        <td class="num">${fmt(item.ward_total)}</td>
        <td class="num">${fmt(item.transfer)}</td>
      </tr>`
    )
    .join('');

  return `
    <header class="report-head">
      <p class="report-brand">Kuluraamat · eestkoste</p>
      <h1>Eestkoste aruanne</h1>
      <p class="report-meta">Periood ${formatPeriod(data.period_start, data.period_end)}</p>
      <p class="report-meta">Eestkostetav: ${esc(ward)} · leibkonnas ${data.household_size} liiget</p>
      <p class="report-meta">Prinditud ${printedDate()}</p>
    </header>

    <section class="report-section">
      <h2>Sissetulekud<span>${fmt(data.income_total)}</span></h2>
      <table class="report-table">
        <thead><tr><th>Sissetulek</th><th class="num">Tehinguid</th><th class="num">Summa</th></tr></thead>
        <tbody>${incomeRows}</tbody>
        <tfoot><tr><td>Kokku</td><td class="num"></td><td class="num">${fmt(
          data.income_total
        )}</td></tr></tfoot>
      </table>
    </section>

    <section class="report-section">
      <h2>Kulud kuude kaupa<span>keskmine ${fmt(data.expense_average)}</span></h2>
      <table class="report-table">
        <thead>
          <tr><th>Kuu</th><th class="num">Ühised</th><th class="num">Osa (÷${
            data.household_size
          })</th><th class="num">Otsesed</th><th class="num">Kokku</th><th class="num">Ülekandega</th></tr>
        </thead>
        <tbody>${monthRows}</tbody>
        <tfoot>
          <tr><td>Kokku</td><td class="num">${fmt(data.shared_total)}</td><td class="num">${fmt(
            shareTotal
          )}</td><td class="num">${fmt(data.direct_total)}</td><td class="num">${fmt(
            data.expense_total
          )}</td><td class="num">${fmt(data.transfer_total)}</td></tr>
        </tfoot>
      </table>
    </section>

    ${
      data.family && num(data.family.total)
        ? `<section class="report-section">
      <h2>Pere panus aruandeperioodil<span>${fmt(
        data.family.total
      )}</span></h2>
      <table class="report-table">
        <tbody>
          <tr><td>Eluase (${monthsCount} kuud)</td><td class="num">${fmt(
            num(data.family.housing) * monthsCount
          )}</td></tr>
          <tr><td>Söögivalmistamine (${monthsCount} kuud)</td><td class="num">${fmt(
            num(data.family.meals) * monthsCount
          )}</td></tr>
          <tr><td>Pesu ja koristus (${monthsCount} kuud)</td><td class="num">${fmt(
            num(data.family.laundry) * monthsCount
          )}</td></tr>
          <tr><td>Sõiduk (${monthsCount} kuud)</td><td class="num">${fmt(
            num(data.family.vehicle) * monthsCount
          )}</td></tr>
          <tr><td>Mitterahaline kokku</td><td class="num">${fmt(
            data.family.in_kind_total
          )}</td></tr>
          <tr><td>Rahaline osa (kulu üle tulu)</td><td class="num">${fmt(
            data.family.cash_gap
          )}</td></tr>
          <tr><td><b>Pere panus kokku</b></td><td class="num"><b>${fmt(
            data.family.total
          )}</b></td></tr>
        </tbody>
      </table>
      <p class="report-desc">Hinnangulised väärtused, mida pere pakub tasuta ega küsi eestkostetavalt. Toiduained, elekter ja kütus on juba eestkostetava kuludes.</p>
    </section>`
        : ''
    }

    ${
      data.transfers.length
        ? `<section class="report-section">
      <h2>Tasutud ülekanded<span>${fmt(data.paid_total)}</span></h2>
      <table class="report-table">
        <thead>
          <tr><th>Makse kuupäev</th><th>Katab</th><th>Saaja</th><th>Selgitus</th><th class="num">Summa</th></tr>
        </thead>
        <tbody>
          ${data.transfers
            .map(
              (item) => `
            <tr>
              <td>${shortDate(item.date)}</td>
              <td>${esc(monthLabel(item.covers || item.month))}</td>
              <td>${esc(item.counterparty)}</td>
              <td class="report-desc">${esc(item.description)}</td>
              <td class="num">${fmt(item.amount)}</td>
            </tr>`
            )
            .join('')}
        </tbody>
        <tfoot>
          <tr><td colspan="4">Kokku</td><td class="num">${fmt(data.paid_total)}</td></tr>
        </tfoot>
      </table>
    </section>`
        : ''
    }

    ${
      data.court_note
        ? `<section class="report-section">
      <h2>Märkus kohtule</h2>
      <p class="report-note">${esc(data.court_note).replace(/\n/g, '<br>')}</p>
    </section>`
        : ''
    }

    <footer class="report-foot">
      Keskmine on arvutatud ${data.months_count} kuu põhjal.${
        num(data.paid_total)
          ? ` Ülekandega tasuda ${fmt(data.transfer_total)}, tasutud ${fmt(
              data.paid_total
            )}, vahe ${signedMoney(num(data.difference), true)}.`
          : ''
      }
    </footer>`;
}

/* --- aruanne ------------------------------------------------------------ */

const REPORT_GROUPS = [
  { kind: 'expense', summaryKey: 'expense', label: 'Kulud' },
  { kind: 'income', summaryKey: 'income', label: 'Tulud' },
  { kind: 'transfer', summaryKey: 'transfers', label: 'Ülekanded' },
  { kind: 'savings', summaryKey: 'savings', label: 'Säästmine' },
];

function reportValue(line, kind) {
  if (kind === 'expense') return num(line.debit) - num(line.credit);
  return num(line.credit) - num(line.debit);
}

function signedMoney(value, signed) {
  return (signed ? (value < 0 ? '−' : '+') : '') + fmt(value);
}

function openReportDialog() {
  $('#report-picks').innerHTML = REPORT_GROUPS.map((group) => {
    const lines = state.detail.summary[group.summaryKey] || [];
    if (!lines.length) return '';
    const signed = group.kind === 'transfer' || group.kind === 'savings';
    return (
      `<p class="category-group">${group.label}</p>` +
      lines
        .map(
          (line) => `
        <label class="report-pick">
          <input type="checkbox" value="${esc(line.name)}">
          <span>${esc(line.name)}</span>
          <span class="report-pick-sum">${signedMoney(reportValue(line, group.kind), signed)}</span>
        </label>`
        )
        .join('')
    );
  }).join('');

  updateReportButton();
  $('#report-dialog').showModal();
}

function updateReportButton() {
  const count = document.querySelectorAll('#report-picks input:checked').length;
  const button = $('#report-create');
  button.disabled = count === 0;
  button.textContent = count ? `Loo aruanne (${count})` : 'Loo aruanne';
}

async function createReport(event) {
  event.preventDefault();
  const selected = [...document.querySelectorAll('#report-picks input:checked')].map(
    (input) => input.value
  );
  if (!selected.length) return;

  try {
    const rows = await api(`/api/transactions?month=${state.month}`);
    const chosen = rows.filter((tx) => tx.category && selected.includes(tx.category));

    $('#report-paper').innerHTML = reportHtml(selected, chosen);
    $('#report-dialog').close();
    $('#report-view').hidden = false;
    document.body.classList.add('report-open');
    $('#report-view').scrollTop = 0;
  } catch (error) {
    toast(error.message, 'bad');
  }
}

function reportHtml(selected, rows) {
  const profile =
    state.profiles.find((item) => item.slug === state.profile)?.name || '';
  const now = new Date();
  const printed = `${String(now.getDate()).padStart(2, '0')}.${String(
    now.getMonth() + 1
  ).padStart(2, '0')}.${now.getFullYear()}`;

  const groups = REPORT_GROUPS.map((group) => {
    const lines = (state.detail.summary[group.summaryKey] || [])
      .filter((line) => selected.includes(line.name))
      .map((line) => ({ ...line, value: reportValue(line, group.kind) }));
    return {
      ...group,
      signed: group.kind === 'transfer' || group.kind === 'savings',
      lines,
      total: lines.reduce((sum, line) => sum + line.value, 0),
      count: lines.reduce((sum, line) => sum + line.count, 0),
    };
  }).filter((group) => group.lines.length);

  const summaryRows = groups
    .flatMap((group) =>
      group.lines.map(
        (line) => `
        <tr>
          <td>${esc(line.name)}</td>
          <td class="num">${line.count}</td>
          <td class="num">${signedMoney(line.value, group.signed)}</td>
        </tr>`
      )
    )
    .join('');

  const subtotalRows = groups
    .map(
      (group) => `
      <tr>
        <td>${group.label} kokku</td>
        <td class="num">${group.count}</td>
        <td class="num">${signedMoney(group.total, group.signed)}</td>
      </tr>`
    )
    .join('');

  const sections = groups
    .flatMap((group) =>
      group.lines.map((line) => {
        const transactions = rows
          .filter((tx) => tx.category === line.name)
          .sort((a, b) => a.date.localeCompare(b.date));

        const body = transactions
          .map(
            (tx) => `
          <tr>
            <td class="num">${shortDate(tx.date)}</td>
            <td>${esc(tx.counterparty) || '—'}</td>
            <td class="report-desc">${esc(tx.description)}</td>
            <td class="num">${reportRowAmount(tx, group.kind)}</td>
          </tr>`
          )
          .join('');

        return `
        <section class="report-section">
          <h2>${esc(line.name)}<span>${signedMoney(line.value, group.signed)} · ${plural(
            line.count,
            'tehing',
            'tehingut'
          )}</span></h2>
          <table class="report-table">
            <thead>
              <tr><th class="num">Kuupäev</th><th>Saaja</th><th>Selgitus</th><th class="num">Summa</th></tr>
            </thead>
            <tbody>${
              body ||
              '<tr><td colspan="4" class="report-desc">Sellel kuul tehinguid ei ole.</td></tr>'
            }</tbody>
          </table>
        </section>`;
      })
    )
    .join('');

  return `
    <header class="report-head">
      <p class="report-brand">Kuluraamat</p>
      <h1>Väljavõte</h1>
      <p class="report-meta">${esc(state.detail.label)}${
        profile ? ' · ' + esc(profile) : ''
      }</p>
      <p class="report-meta">Prinditud ${printed}</p>
    </header>

    <section class="report-summary">
      <h2>Kokkuvõte</h2>
      <table class="report-table">
        <thead><tr><th>Kategooria</th><th class="num">Tehinguid</th><th class="num">Summa</th></tr></thead>
        <tbody>${summaryRows}</tbody>
        <tfoot>${subtotalRows}</tfoot>
      </table>
    </section>

    ${sections}

    <footer class="report-foot">Kuluraamat · ${esc(
      state.detail.label
    )} · ${selected.length} kategooriat</footer>`;
}

function reportRowAmount(tx, kind) {
  if (kind === 'expense') {
    return tx.direction === 'D' ? fmt(tx.amount) : '−' + fmt(tx.amount);
  }
  if (kind === 'income') {
    return tx.direction === 'K' ? fmt(tx.amount) : '−' + fmt(tx.amount);
  }
  return (tx.direction === 'K' ? '+' : '−') + fmt(tx.amount);
}

function closeReport() {
  $('#report-view').hidden = true;
  document.body.classList.remove('report-open');
}

function standaloneReportHtml() {
  const css = Array.from(document.styleSheets)
    .map((sheet) => {
      try {
        return Array.from(sheet.cssRules)
          .map((rule) => rule.cssText)
          .join('\n');
      } catch (error) {
        return '';
      }
    })
    .filter(Boolean)
    .join('\n');

  return `<!doctype html>
<html lang="et">
<head>
<meta charset="utf-8">
<title>Kuluraamat — aruanne</title>
<style>${css}</style>
</head>
<body class="report-open">
<section id="report-view" class="report-view">
<article class="report-paper">${$('#report-paper').innerHTML}</article>
</section>
</body>
</html>`;
}

/* --- teema -------------------------------------------------------------- */

const THEME_KEY = 'kuluraamat:teema';

function setTheme(theme) {
  document.documentElement.dataset.theme = theme;
  try {
    localStorage.setItem(THEME_KEY, theme);
  } catch (error) {
    /* privaatrežiimis võib localStorage keelduda */
  }
  $('#theme-btn').setAttribute(
    'aria-label',
    theme === 'dark' ? 'Lülita hele teema' : 'Lülita tume teema'
  );
}

/* --- sündmused ---------------------------------------------------------- */

function bindEvents() {
  $('#profile-select').addEventListener('change', async (event) => {
    const value = event.target.value;
    if (value === '__new') {
      event.target.value = state.profile;
      openSettings();
      $('#profile-name').focus();
      return;
    }
    try {
      await switchProfile(value);
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $('#month-select').addEventListener('change', async (event) => {
    const month = event.target.value;
    if (!month) return;
    try {
      await selectMonth(month);
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  const fileInput = $('#file-input');
  $$('[data-import], #import-btn').forEach((button) => {
    button.addEventListener('click', () => fileInput.click());
  });

  $$('[data-open-settings]').forEach((button) => {
    button.addEventListener('click', openSettings);
  });

  fileInput.addEventListener('change', () => {
    const file = fileInput.files?.[0];
    fileInput.value = '';
    importFile(file);
  });

  $('.spread').addEventListener('click', (event) => {
    const row = event.target.closest('.row[data-category]');
    if (!row) return;
    if (row.dataset.category === 'Kategoriseerimata') {
      openDrawer({ review: true });
    } else {
      openDrawer({ category: row.dataset.category });
    }
  });

  $('#movement-grid').addEventListener('click', (event) => {
    const row = event.target.closest('.movement[data-category]');
    if (row) openDrawer({ category: row.dataset.category });
  });

  $('#all-tx').addEventListener('click', () => openDrawer());
  $('#review-btn').addEventListener('click', () => openDrawer({ review: true }));

  $$('[data-close-drawer]').forEach((button) =>
    button.addEventListener('click', () => $('#drawer').close())
  );
  $$('[data-close-rule]').forEach((button) =>
    button.addEventListener('click', () => $('#rule-dialog').close())
  );
  $$('[data-close-settings]').forEach((button) =>
    button.addEventListener('click', () => $('#settings').close())
  );

  let searchTimer;
  $('#drawer-search').addEventListener('input', (event) => {
    state.drawer.q = event.target.value;
    clearTimeout(searchTimer);
    searchTimer = setTimeout(renderDrawerRows, 120);
  });

  $('#drawer-review').addEventListener('change', (event) => {
    state.drawer.reviewOnly = event.target.checked;
    renderDrawerRows();
  });

  $('#drawer-share').addEventListener('change', (event) => {
    state.drawer.share = event.target.value;
    renderDrawerRows();
  });

  $('#drawer-list').addEventListener('change', (event) => {
    if (event.target.matches('input[data-attach-tx]')) {
      uploadAttachment(event.target);
      return;
    }

    if (!event.target.matches('.cat-select')) return;

    if (event.target.value === '__new') {
      const id = Number(event.target.dataset.id);
      const tx = state.drawer.rows.find((item) => item.id === id);
      event.target.value = tx?.category || '';
      openNewCategoryDialog({ mode: 'drawer', txId: id, direction: tx?.direction });
      return;
    }

    onCategoryChange(event.target);
  });

  $('#drawer-list').addEventListener('click', (event) => {
    const fileRemove = event.target.closest('[data-delete-attachment]');
    if (fileRemove) {
      deleteAttachment(Number(fileRemove.dataset.deleteAttachment));
      return;
    }

    const share = event.target.closest('[data-share-id]');
    if (share) {
      cycleShare(share);
      return;
    }

    const remove = event.target.closest('[data-delete-tx]');
    if (remove) {
      deleteManualTransaction(Number(remove.dataset.deleteTx));
      return;
    }

    const main = event.target.closest('.drow-main');
    if (!main) return;
    const detail = main.parentElement.querySelector('.drow-detail');
    detail.hidden = !detail.hidden;
    main.setAttribute('aria-expanded', String(!detail.hidden));
  });

  $('#rule-form').addEventListener('submit', saveRule);
  $('#profile-form').addEventListener('submit', addProfile);

  $('#add-manual').addEventListener('click', openManualDialog);
  $('#manual-direction').addEventListener('change', fillManualCategories);
  $('#manual-form').addEventListener('submit', saveManual);
  $$('[data-close-manual]').forEach((button) =>
    button.addEventListener('click', () => $('#manual-dialog').close())
  );

  $('#manual-category').addEventListener('change', (event) => {
    if (event.target.value !== '__new') return;
    event.target.selectedIndex = 0;
    openNewCategoryDialog({
      mode: 'manual',
      direction: $('#manual-direction').value,
    });
  });

  $('#new-category-form').addEventListener('submit', saveNewCategory);
  $$('[data-close-new-category]').forEach((button) =>
    button.addEventListener('click', () => $('#new-category-dialog').close())
  );
  $('#new-category-settings').addEventListener('click', () => {
    $('#new-category-dialog').close();
    if ($('#drawer').open) $('#drawer').close();
    if ($('#manual-dialog').open) $('#manual-dialog').close();
    openSettings();
  });

  $('#budgets-open').addEventListener('click', openSettings);

  $('#budget-form').addEventListener('change', async (event) => {
    const input = event.target.closest('input[data-budget]');
    if (!input) return;
    try {
      await api(`/api/budgets/${encodeURIComponent(input.dataset.budget)}`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ amount: input.value }),
      });
      await loadBudgets();
      await refreshDetail();
      toast('Eelarve salvestatud', 'ok', { duration: 2500 });
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $('#category-form').addEventListener('change', async (event) => {
    const input = event.target.closest('input[data-category-rename]');
    if (!input) return;

    const old = input.dataset.categoryRename;
    const name = input.value.trim();
    if (!name || name === old) {
      input.value = old;
      return;
    }

    try {
      await api(`/api/categories/${encodeURIComponent(old)}`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name }),
      });
      await reloadAfterCategoryEdit();
      toast(`Ümber nimetatud: „${old}” → „${name}”`, 'ok');
    } catch (error) {
      input.value = old;
      toast(error.message, 'bad');
    }
  });

  $('#category-create-form').addEventListener('submit', addCategory);

  $('#merge-btn').addEventListener('click', async () => {
    const source = $('#merge-source').value;
    const target = $('#merge-target').value;

    if (!source || !target || source === target) {
      toast('Vali kaks eri kategooriat', 'bad');
      return;
    }
    if (
      !window.confirm(
        `Liita „${source}” kategooriaga „${target}”? Kõik tehingud, eelarve ja reeglid liiguvad üle.`
      )
    ) {
      return;
    }

    try {
      const result = await api(
        `/api/categories/${encodeURIComponent(source)}/merge`,
        {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ target }),
        }
      );
      await reloadAfterCategoryEdit();
      toast(
        `Liidetud: ${plural(result.moved, 'tehing', 'tehingut')} „${target}” alla`,
        'ok'
      );
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $('#settings').addEventListener('click', (event) => {
    const profileButton = event.target.closest('[data-delete-profile]');
    if (profileButton) {
      deleteProfile(profileButton.dataset.deleteProfile);
      return;
    }
    const ruleButton = event.target.closest('[data-delete-rule]');
    if (ruleButton) deleteRule(Number(ruleButton.dataset.deleteRule));
  });

  $('#settings-btn').addEventListener('click', openSettings);

  $('#info-btn').addEventListener('click', () => {
    const dialog = $('#info-dialog');
    if (!dialog.open) dialog.showModal();
  });
  $$('[data-close-info]').forEach((button) =>
    button.addEventListener('click', () => $('#info-dialog').close())
  );
  $$('.info-toc a').forEach((link) => {
    link.addEventListener('click', (event) => {
      event.preventDefault();
      const target = $(link.getAttribute('href'));
      target?.scrollIntoView({ behavior: 'smooth', block: 'start' });
    });
  });

  $('#guardian-btn').addEventListener('click', openGuardianDialog);
  $('#guardian-form').addEventListener('submit', createGuardianReport);
  $$('[data-close-guardian]').forEach((button) =>
    button.addEventListener('click', () => $('#guardian-dialog').close())
  );
  $$('[data-guardian-tab]').forEach((button) =>
    button.addEventListener('click', () => {
      setGuardianTab(button.dataset.guardianTab);
      if (button.dataset.guardianTab === 'year' && !state.guardianPeriod) {
        loadGuardianPeriod().catch((error) => toast(error.message, 'bad'));
      }
    })
  );
  $('#guardian-mark').addEventListener('click', () => {
    $('#guardian-dialog').close();
    openDrawer();
  });
  $('#guardian-copy').addEventListener('click', async () => {
    if (!state.guardianMonth) return;
    const value = fmt(state.guardianMonth.ward_total).replace(/\u00a0/g, ' ');
    try {
      await navigator.clipboard.writeText(value);
      toast(`Kopeeritud: ${value} €`, 'ok', { duration: 2500 });
    } catch (error) {
      toast('Kopeerimine ei õnnestunud', 'bad');
    }
  });

  $('#share-form').addEventListener('change', async (event) => {
    const select = event.target.closest('select[data-share-category]');
    if (!select) return;
    const name = select.dataset.shareCategory;
    try {
      await api(`/api/categories/${encodeURIComponent(name)}/share`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ mode: select.value }),
      });
      const category = state.categories.find((item) => item.name === name);
      if (category) category.share_mode = select.value;
      toast(`„${name}” jagamine muudetud`, 'ok', { duration: 2500 });
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $('#household-size').addEventListener('change', async (event) => {
    try {
      state.settings = await api('/api/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ household_size: Number(event.target.value) }),
      });
      toast('Leibkonna suurus salvestatud', 'ok', { duration: 2500 });
    } catch (error) {
      event.target.value = state.settings.household_size;
      toast(error.message, 'bad');
    }
  });

  $('#ward-profile').addEventListener('change', async (event) => {
    try {
      state.settings = await api('/api/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ward_profile: event.target.value || null }),
      });
      toast('Eestkostetav salvestatud', 'ok', { duration: 2500 });
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $('#period-start').addEventListener('change', async (event) => {
    try {
      state.settings = await api('/api/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ period_start: event.target.value }),
      });
      $('#period-hint').textContent = `kuni ${periodEnd(
        state.settings.period_start
      )}`;
      toast('Periood salvestatud', 'ok', { duration: 2500 });
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $('#family-names').addEventListener('change', async (event) => {
    const names = event.target.value
      .split(',')
      .map((name) => name.trim())
      .filter(Boolean);
    try {
      state.settings = await api('/api/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ family_names: names }),
      });
      $('#family-names').value = (state.settings.family_names || []).join(', ');
      toast('Pereliikmete nimed salvestatud', 'ok', { duration: 2500 });
      renderSetupHint();
      if (state.month) await refreshDetail();
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  [
    ['#housing-value', 'housing_value'],
    ['#meals-value', 'meals_value'],
    ['#laundry-value', 'laundry_value'],
    ['#vehicle-value', 'vehicle_value'],
  ].forEach(([selector, key]) => {
    $(selector).addEventListener('change', async (event) => {
      try {
        state.settings = await api('/api/settings', {
          method: 'PUT',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ [key]: Number(event.target.value) || 0 }),
        });
        toast('Pere panus salvestatud', 'ok', { duration: 2500 });
      } catch (error) {
        toast(error.message, 'bad');
      }
    });
  });

  $('#court-note').addEventListener('change', async (event) => {
    try {
      state.settings = await api('/api/settings', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ court_note: event.target.value }),
      });
      toast('Märkus salvestatud', 'ok', { duration: 2500 });
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $('#report-btn').addEventListener('click', openReportDialog);
  $('#report-form').addEventListener('submit', createReport);
  $$('[data-close-report]').forEach((button) =>
    button.addEventListener('click', () => $('#report-dialog').close())
  );
  $('#report-picks').addEventListener('change', updateReportButton);
  $('#report-all').addEventListener('click', () => {
    $$('#report-picks input').forEach((input) => {
      input.checked = true;
    });
    updateReportButton();
  });
  $('#report-none').addEventListener('click', () => {
    $$('#report-picks input').forEach((input) => {
      input.checked = false;
    });
    updateReportButton();
  });
  $('#report-print').addEventListener('click', () => window.print());
  const tauriInvoke = window.__TAURI__?.core?.invoke;
  if (typeof tauriInvoke === 'function') {
    const browserButton = $('#report-browser');
    browserButton.hidden = false;
    browserButton.addEventListener('click', async () => {
      try {
        await tauriInvoke('open_print', { html: standaloneReportHtml() });
        toast('Aruanne avati brauseris', 'ok', { duration: 2500 });
      } catch (error) {
        toast(error.message || String(error), 'bad');
      }
    });
  }
  $('#report-close').addEventListener('click', closeReport);

  $('#theme-btn').addEventListener('click', () => {
    setTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark');
  });

  $('#trend-chart').addEventListener('click', async (event) => {
    const button = event.target.closest('.trend[data-month]');
    if (!button) return;
    try {
      await selectMonth(button.dataset.month);
    } catch (error) {
      toast(error.message, 'bad');
    }
  });

  $$('dialog').forEach((dialog) =>
    dialog.addEventListener('close', () => {
      const element = $('#toast');
      if (element.parentElement !== document.body) document.body.appendChild(element);
    })
  );

  let dragDepth = 0;
  const drop = $('#drop');

  document.addEventListener('dragenter', (event) => {
    event.preventDefault();
    dragDepth += 1;
    drop.hidden = false;
  });

  document.addEventListener('dragover', (event) => event.preventDefault());

  document.addEventListener('dragleave', () => {
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) drop.hidden = true;
  });

  document.addEventListener('drop', (event) => {
    event.preventDefault();
    dragDepth = 0;
    drop.hidden = true;
    const file = event.dataTransfer?.files?.[0];
    if (file) importFile(file);
  });
}

setTheme(document.documentElement.dataset.theme || 'dark');
bindEvents();
boot().catch((error) => toast(error.message, 'bad'));
