'use strict';
const $ = (s) => document.querySelector(s),
  dialog = $('dialog'),
  detail = $('#detail'),
  rows = $('#rows'),
  actions = $('#actions'),
  search = $('#search'),
  filtersEl = $('#filters'),
  resultCountEl = $('#resultCount'),
  subtitleEl = $('#subtitle');
let token = '',
  page = 'Servers',
  space = '',
  epoch = 0,
  timer,
  snapshot = '',
  activeFilter = '',
  filterPredicate = null;

function el(tag, text, cls) {
  const e = document.createElement(tag);
  if (text != null) e.textContent = text;
  if (cls) e.className = cls;
  return e;
}

const SVG_NS = 'http://www.w3.org/2000/svg';
function svgIcon(paths, size = 20) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('viewBox', `0 0 ${size} ${size}`);
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.75');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  for (const d of paths) {
    const p = document.createElementNS(SVG_NS, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

const NAV_ICONS = {
  Servers: ['M3 5.5h14v4H3z', 'M3 11.5h14v4H3z', 'M6 7.5h.01', 'M6 13.5h.01'],
  Stats: ['M4 15V9', 'M9.5 15V5', 'M15 15v-3', 'M3 17h14'],
  Catalog: ['M4 4h5v5H4z', 'M11 4h5v5h-5z', 'M4 11h5v5H4z', 'M11 11h5v5h-5z'],
  Library: ['M4 4.5h3v11H4z', 'M8.5 4.5h3v11h-3z', 'M13 5l3 10.5'],
  'Built-ins': ['M10 3l6 3.5v7L10 17l-6-3.5v-7z', 'M10 10v7', 'M4 6.5l6 3.5 6-3.5'],
  Clients: ['M7 9a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z', 'M3 16c0-2.2 1.8-3.5 4-3.5s4 1.3 4 3.5', 'M13.5 9.5a2 2 0 1 0 0-4', 'M14 12.5c1.7.3 3 1.4 3 3.5'],
  'Client access': ['M7 11a3 3 0 1 1 2.8-4H17v2.5h-2v2h-2.5v-2H9.8A3 3 0 0 1 7 11z'],
  Members: ['M7 9a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5z', 'M3 16c0-2.2 1.8-3.5 4-3.5s4 1.3 4 3.5', 'M13.5 9.5a2 2 0 1 0 0-4', 'M14 12.5c1.7.3 3 1.4 3 3.5'],
  Credentials: ['M7 11a3 3 0 1 1 2.8-4H17v2.5h-2v2h-2.5v-2H9.8A3 3 0 0 1 7 11z'],
  Approvals: ['M10 3l6 2.5v4.5c0 3.7-2.6 6-6 7-3.4-1-6-3.3-6-7V5.5z', 'M7.5 10l1.8 1.8L13 8'],
  Portals: ['M10 4a6 6 0 1 0 0 12 6 6 0 0 0 0-12z', 'M10 7a3 3 0 1 0 0 6 3 3 0 0 0 0-6z'],
  Spaces: ['M3 6.5L10 3l7 3.5-7 3.5z', 'M3 10.5l7 3.5 7-3.5', 'M3 14.5l7 3.5 7-3.5'],
  'Feature sets': ['M4 6h12', 'M4 10h8', 'M4 14h10', 'M14 10l1.5 1.5L18 9'],
  Workspaces: ['M3 6.5A1.5 1.5 0 0 1 4.5 5H8l1.5 2H15.5A1.5 1.5 0 0 1 17 8.5v6a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 3 14.5z'],
  Logs: ['M4 5h12', 'M4 9h12', 'M4 13h8', 'M4 16h6'],
  Configuration: ['M10 6.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7z', 'M10 3v1.5M10 15.5V17M3 10h1.5M15.5 10H17M5 5l1.1 1.1M13.9 13.9L15 15M15 5l-1.1 1.1M6.1 13.9L5 15'],
  Diagnostics: ['M3 10.5h3.5l2-4.5 3 8 2-3.5H17'],
};

function initTheme() {
  const btn = $('#theme');
  if (!btn) return;
  const sun = () => svgIcon(['M10 6.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7z', 'M10 2.5v2M10 15.5v2M2.5 10h2M15.5 10h2M4.7 4.7l1.4 1.4M13.9 13.9l1.4 1.4M15.3 4.7l-1.4 1.4M6.1 13.9l-1.4 1.4']);
  const moon = () => svgIcon(['M15.5 11.8A6 6 0 0 1 8.2 4.5a6 6 0 1 0 7.3 7.3z']);
  const systemDark = () => Boolean(window.matchMedia?.('(prefers-color-scheme: dark)').matches);
  const current = () => {
    const explicit = document.documentElement.dataset.theme;
    return explicit || (systemDark() ? 'dark' : 'light');
  };
  const renderIcon = () => {
    const dark = current() === 'dark';
    btn.replaceChildren(dark ? sun() : moon());
    btn.title = dark ? 'Switch to light theme' : 'Switch to dark theme';
  };
  try {
    const saved = localStorage.getItem('beacongw-theme');
    if (saved === 'dark' || saved === 'light') document.documentElement.dataset.theme = saved;
  } catch {}
  renderIcon();
  btn.onclick = () => {
    const next = current() === 'dark' ? 'light' : 'dark';
    document.documentElement.dataset.theme = next;
    try {
      localStorage.setItem('beacongw-theme', next);
    } catch {}
    renderIcon();
  };
}
initTheme();

function report(err) {
  const isErr = err instanceof Error;
  const text = err?.message || String(err);
  const n = dialog.open ? $('#dialogError') : $('#notice');
  if (!n) return;
  n.textContent = text;
  if (n.id === 'notice') {
    n.classList.toggle('notice-error', isErr);
    n.hidden = false;
    clearTimeout(timer);
    timer = setTimeout(() => (n.hidden = true), isErr ? 7000 : 4500);
  } else {
    n.classList.toggle('danger', isErr);
    n.hidden = false;
  }
}

function button(title, action, cls) {
  const b = el('button', title, cls);
  b.type = 'button';
  b.onclick = async () => {
    b.disabled = true;
    try {
      await action();
    } catch (e) {
      report(e);
    } finally {
      b.disabled = false;
    }
  };
  return b;
}

function setSubtitle(text = '') {
  if (subtitleEl) subtitleEl.textContent = text;
}

function setNavBadge(title, count, kind = '') {
  for (const b of document.querySelectorAll('nav button')) {
    if (b.textContent !== title) continue;
    if (count > 0) {
      b.dataset.badge = String(count);
      if (kind) b.dataset.badgeKind = kind;
      else delete b.dataset.badgeKind;
    } else {
      delete b.dataset.badge;
      delete b.dataset.badgeKind;
    }
  }
}

function setFilters(items = [], predicate = null) {
  activeFilter = page === 'Servers' && items.length ? libraryView().status : '';
  filterPredicate = predicate;
  if (!filtersEl) return;
  filtersEl.replaceChildren();
  for (const item of items) {
    const [label, value] = Array.isArray(item) ? item : [item, item];
    const chip = el('button', label, 'chip' + (value === activeFilter ? ' active' : ''));
    chip.type = 'button';
    chip.onclick = () => {
      activeFilter = value;
      if (page === 'Servers') libraryView().status = value;
      for (const c of filtersEl.children) c.classList.toggle('active', c === chip);
      filter();
    };
    filtersEl.append(chip);
  }
}

function sectionHeader(title, count) {
  const bar = el('div', null, 'section-bar');
  bar.append(el('span', title));
  if (count != null) bar.append(el('span', String(count)));
  return bar;
}

function emptyState(message) {
  const wrap = el('div', null, 'empty');
  wrap.append(
    svgIcon(['M4 6h12v9a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1z', 'M4 6l2-3h8l2 3', 'M8 10h4']),
    el('span', message)
  );
  return wrap;
}

function codeBlock(label, text) {
  const wrap = el('div', null, 'code-block');
  const bar = el('div', null, 'code-bar');
  bar.append(
    el('span', label),
    button('Copy', async () => {
      await navigator.clipboard.writeText(text);
      if (dialog.open && $('#dialogError')) {
        $('#dialogError').classList.remove('danger');
        $('#dialogError').textContent = 'Copied';
      } else {
        report('Copied');
      }
    })
  );
  wrap.append(bar, el('pre', text));
  return wrap;
}

function logout() {
  token = '';
  epoch++;
  dialog.close();
  rows.replaceChildren();
  actions.replaceChildren();
  stats({});
  setFilters();
  setSubtitle();
  if (resultCountEl) resultCountEl.textContent = '';
  for (const b of document.querySelectorAll('nav button')) {
    delete b.dataset.badge;
    delete b.dataset.badgeKind;
  }
  detail.replaceChildren();
  $('#version').textContent = '';
  $('#notice').hidden = true;
  $('#shell').hidden = true;
  $('#login').hidden = false;
  $('#token').value = '';
  $('#token').focus();
}

function modal(title, ...items) {
  $('dialog h2').textContent = title;
  detail.replaceChildren(...items);
  const e = el('p', '', 'danger');
  e.id = 'dialogError';
  e.role = 'alert';
  detail.append(e);
  if (!dialog.open) dialog.showModal();
}
dialog.onclose = () => detail.replaceChildren();
$('#close').onclick = () => dialog.close();

function view(title, data) {
  const text = typeof data === 'string' ? data : JSON.stringify(data, null, 2);
  const lines = text.split('\n').length;
  const label = typeof data === 'string' ? lines + ' lines' : 'JSON · ' + lines + ' lines';
  modal(title, codeBlock(label, text));
}

function add(...items) {
  actions.append(...items);
}

function row(name, desc, buttons = [], status = '', container = rows) {
  const e = el('div', null, 'row'),
    label = el('div'),
    tools = el('div', null, 'tools');
  label.append(el('strong', name), el('small', desc));
  tools.append(...buttons);
  e.append(label);
  if (status) {
    e.dataset.status = status;
    e.append(el('span', status.replaceAll('_', ' '), 'badge ' + status));
  }
  e.append(tools);
  container.append(e);
  return e;
}

function filter() {
  const q = search.value.trim().toLowerCase();
  let total = 0,
    shown = 0;
  let currentSection = null,
    sectionVisible = 0;
  for (const r of rows.children) {
    if (r.classList.contains('empty') || r.classList.contains('filter-empty')) continue;
    if (r.classList.contains('section-bar')) {
      if (currentSection) currentSection.hidden = sectionVisible === 0;
      currentSection = r;
      sectionVisible = 0;
      continue;
    }
    total++;
    const matchesText = r.server
      ? matchesServer(r.server, q, libraryView())
      : !q || r.textContent.toLowerCase().includes(q);
    const matchesChip =
      !activeFilter ||
      (filterPredicate ? filterPredicate(r, activeFilter) : r.dataset.status === activeFilter);
    r.hidden = !(matchesText && matchesChip);
    if (!r.hidden) {
      shown++;
      sectionVisible++;
    }
  }
  if (currentSection) currentSection.hidden = sectionVisible === 0;
  rows.querySelector('.filter-empty')?.remove();
  if (total > 0 && shown === 0) {
    const empty = emptyState('No matching entries.');
    empty.classList.add('filter-empty');
    rows.append(empty);
  }
  if (resultCountEl) {
    resultCountEl.textContent =
      total === 0
        ? ''
        : q || activeFilter || shown !== total
          ? shown + ' of ' + total
          : total + (total === 1 ? ' item' : ' items');
  }
}
search.oninput = filter;

function stats(obj) {
  if (!Object.keys(obj).length) $('.scope-note')?.remove();
  const block = $('#metrics');
  block.replaceChildren();
  for (const [k, v] of Object.entries(obj)) {
    const d = el('div', k, 'stat');
    d.append(el('b', v));
    block.append(d);
  }
}

async function openPage(title) {
  page = title;
  $('#title').textContent = title;
  setSubtitle();
  setFilters();
  search.value = '';
  search.placeholder = 'Search ' + title.toLowerCase();
  for (const b of document.querySelectorAll('nav button'))
    b.classList.toggle('active', b.textContent === title);
  rows.replaceChildren();
  actions.replaceChildren();
  stats({});
  if (resultCountEl) resultCountEl.textContent = '';
  snapshot = '';
  await refresh();
}

function navigation(groups) {
  for (const [label, names] of Object.entries(groups)) {
    $('nav').append(
      el('small', label),
      ...names.map((n) => {
        const b = button(n, () => openPage(n));
        if (NAV_ICONS[n]) b.prepend(svgIcon(NAV_ICONS[n]));
        return b;
      })
    );
  }
}

function activityChart(calls, days, now) {
  const count = days === 1 ? 24 : days;
  const step = (days * 86400000) / count;
  const start = now - days * 86400000;
  const buckets = Array.from({ length: count }, () => []);
  for (const call of calls) {
    const idx = Math.max(0, Math.min(count - 1, Math.floor((call.at - start) / step)));
    buckets[idx].push(call);
  }
  const chart = el('section', null, 'trend');
  const bars = el('div', null, 'bars');
  const peak = Math.max(...buckets.map((b) => b.length), 1);
  const date = (t) =>
    new Date(t).toLocaleString(undefined, {
      month: 'short',
      day: 'numeric',
      hour: 'numeric',
      minute: '2-digit',
    });
  const defaultHint = 'Hover or focus a bar to inspect · Click to view events';
  const readout = el('div', defaultHint, 'chart-readout');

  for (const [i, bucket] of buckets.entries()) {
    const failed = bucket.filter((e) => e.outcome !== 'ok').length;
    const ok = bucket.length - failed;
    const windowLabel = date(start + i * step);
    const label =
      windowLabel +
      ' · ' +
      bucket.length +
      (bucket.length === 1 ? ' call' : ' calls') +
      (failed ? ' (' + ok + ' ok, ' + failed + ' failed)' : '');
    const column = button('', () => historyView(bucket));
    column.title = label;
    column.setAttribute('aria-label', label);
    column.onmouseenter = column.onfocus = () => {
      readout.textContent = label;
    };
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('viewBox', '0 0 100 100');
    svg.setAttribute('preserveAspectRatio', 'none');
    for (const [n, color] of [
      [bucket.length, 'var(--bar-ok)'],
      [failed, 'var(--bar-err)'],
    ]) {
      if (!n) continue;
      const h = Math.max(3, (100 * n) / peak);
      const rect = document.createElementNS(SVG_NS, 'rect');
      rect.setAttribute('width', '100');
      rect.setAttribute('height', String(h));
      rect.setAttribute('y', String(100 - h));
      rect.setAttribute('rx', '6');
      rect.setAttribute('fill', color);
      svg.append(rect);
    }
    column.append(svg);
    bars.append(column);
  }
  bars.onmouseleave = () => {
    readout.textContent = defaultHint;
  };

  const axis = el('div', null, 'heading');
  axis.append(el('small', date(start)), el('small', 'Now'));

  const legend = el('div', null, 'legend');
  const okKey = el('span');
  okKey.append(el('span', null, 'dot ok'), 'Succeeded');
  const errKey = el('span');
  errKey.append(el('span', null, 'dot err'), 'Failed / denied');
  legend.append(okKey, errKey);

  const meta = el('div', null, 'trend-meta');
  meta.append(el('small', 'Peak ' + peak), legend);

  const title = el('div', null, 'heading');
  title.append(el('strong', days === 1 ? 'Hourly activity' : 'Daily activity'), meta);
  chart.append(title, readout, bars, axis);
  return chart;
}

function usage(events, codeUsage = {}) {
  actions.replaceChildren();
  setFilters();
  setSubtitle('Tool call volume, success rate and gateway activity history.');
  const range = el('select');
  range.setAttribute('aria-label', 'Reporting period');
  for (const [label, value] of [
    ['Last 24 hours', 1],
    ['Last 7 days', 7],
    ['Last 30 days', 30],
  ])
    range.add(new Option(label, value));
  const group = el('select');
  group.setAttribute('aria-label', 'Group calls by');
  for (const [label, value] of [
    ['By server', 'server'],
    ['By identity', 'actor'],
    ['By credential', 'credential'],
  ])
    group.add(new Option(label, value));
  add(range, group);
  $('.scope-note')?.remove();
  const note = el(
    'p',
    'Gateway-wide · Latest 5,000 events · Activity includes all reporting periods.',
    'scope-note'
  );
  $('#metrics').before(note);
  function draw() {
    const now = Date.now();
    const calls = events.filter(
      (e) => e.action === 'Tool call' && e.at >= now - Number(range.value) * 86400000
    );
    const failed = calls.filter((c) => c.outcome !== 'ok').length;
    const rate = calls.length ? Math.round(((calls.length - failed) / calls.length) * 100) + '%' : '—';
    stats({
      'Tool calls': calls.length,
      'Active identities': new Set(calls.map((c) => c.actor)).size,
      'Failed or denied': failed,
      'Success rate': rate,
    });
    rows.replaceChildren();
    if (calls.length) $('#metrics').append(activityChart(calls, Number(range.value), now));
    const estimate = (bytes) => Math.round(bytes / 4).toLocaleString();
    if (codeUsage.lists || codeUsage.workflows) {
      row(
        'Code Mode since restart · estimated tokens',
        `${codeUsage.lists} tool lists · ${estimate(codeUsage.full_bytes)} direct versus ${estimate(codeUsage.sent_bytes)} sent. ` +
          `Discovery ${estimate(codeUsage.discovery_bytes)} · JavaScript ${estimate(codeUsage.code_bytes)} · ` +
          `intermediate results ${estimate(codeUsage.intermediate_bytes)} · returned ${estimate(codeUsage.output_bytes)}. ` +
          'Four JSON bytes per token. Excludes client caching and model billing.',
        [],
        `${estimate(codeUsage.full_bytes - codeUsage.sent_bytes)} fewer definition tokens`
      );
    }
    const groups = Map.groupBy(calls, (c) => c[group.value]);
    for (const [label, list] of [...groups].sort((a, b) => b[1].length - a[1].length)) {
      const bar = el('progress');
      bar.max = calls.length;
      bar.value = list.length;
      bar.setAttribute('aria-label', label + ' share of calls');
      const pct = Math.round((list.length / calls.length) * 100);
      const errors = list.filter((c) => c.outcome !== 'ok').length;
      const related = new Set(list.map((c) => (group.value === 'server' ? c.actor : c.server)));
      const relText =
        [...related].slice(0, 4).join(', ') +
        (related.size > 4 ? ' and ' + (related.size - 4) + ' more' : '');
      const desc = [
        pct + '% of calls',
        errors ? errors + ' failed' : '100% ok',
        relText,
      ]
        .filter(Boolean)
        .join(' · ');
      row(
        label,
        desc,
        [bar, button('Details', () => historyView(list))],
        list.length + (list.length === 1 ? ' call' : ' calls')
      );
    }
    if (!calls.length) rows.append(emptyState('No tool calls recorded in this period.'));
    filter();
  }
  range.onchange = group.onchange = draw;
  draw();
  add(button('Activity', () => historyView(events)));
}

function historyView(events) {
  const slice = events.slice(0, 100);
  const query = el('input');
  query.type = 'search';
  query.placeholder = 'Filter events…';
  query.setAttribute('aria-label', 'Filter events');
  const outcome = el('select');
  outcome.setAttribute('aria-label', 'Filter by outcome');
  for (const [label, value] of [
    ['All outcomes', ''],
    ['OK only', 'ok'],
    ['Failed or denied', 'err'],
  ])
    outcome.add(new Option(label, value));
  const controls = el('div', null, 'inline-filter');
  controls.append(query, outcome);

  const summary = el('p', 'Showing ' + slice.length + ' most recent events.');
  const list = el('div', null, 'modal-list');

  function renderList() {
    list.replaceChildren();
    const q = query.value.trim().toLowerCase();
    const mode = outcome.value;
    let count = 0;
    for (const e of slice) {
      if (mode === 'ok' && e.outcome !== 'ok') continue;
      if (mode === 'err' && e.outcome === 'ok') continue;
      const heading = e.actor + ' · ' + e.action;
      const meta = [new Date(e.at).toLocaleString(), e.credential, e.server]
        .filter(Boolean)
        .join(' · ');
      if (q && !(heading + ' ' + meta + ' ' + e.outcome).toLowerCase().includes(q)) continue;
      row(heading, meta, [], e.outcome, list);
      count++;
    }
    if (!count) list.append(emptyState('No matching events.'));
    summary.textContent =
      count === slice.length
        ? 'Showing ' + slice.length + ' most recent events.'
        : 'Showing ' + count + ' of ' + slice.length + ' recent events.';
  }

  query.oninput = outcome.onchange = renderList;
  renderList();
  modal('Recent activity', summary, controls, list);
}

function serverPicker(servers, selected = []) {
  const set = el('fieldset');
  set.append(el('legend', 'Allowed servers'));
  const grid = el('div', null, 'picker-grid');
  const boxes = [];
  for (const id of servers) {
    const choice = el('label');
    const box = el('input');
    Object.assign(box, {
      type: 'checkbox',
      name: 'server',
      value: id,
      checked: selected.includes(id),
    });
    boxes.push(box);
    choice.append(box, id);
    grid.append(choice);
  }
  if (servers.length > 1) {
    const bar = el('div', null, 'picker-bar');
    const count = el('small', '');
    const updateCount = () => {
      const n = boxes.filter((b) => b.checked).length;
      count.textContent = n + ' of ' + boxes.length + ' selected';
    };
    for (const b of boxes) b.onchange = updateCount;
    updateCount();
    const btns = el('div', null, 'tools');
    btns.append(
      button('Select all', () => {
        for (const b of boxes) b.checked = true;
        updateCount();
      }),
      button('Clear', () => {
        for (const b of boxes) b.checked = false;
        updateCount();
      })
    );
    bar.append(count, btns);
    set.append(bar);
  }
  set.append(grid);
  return set;
}

if ($('#health')) {
  $('#health').onclick = async () => {
    const text = $('#health').textContent.trim();
    if (!text || text === 'Connecting') return;
    try {
      await navigator.clipboard.writeText(text);
      report('Gateway URL copied');
    } catch {}
  };
}

document.addEventListener('keydown', (e) => {
  if (!token || dialog.open || e.metaKey || e.ctrlKey || e.altKey) return;
  const tag = document.activeElement?.tagName;
  const typing = ['INPUT', 'TEXTAREA', 'SELECT'].includes(tag);
  if (e.key === '/' && !typing && !search.hidden) {
    e.preventDefault();
    search.focus();
  } else if (e.key === 'r' && !typing) {
    e.preventDefault();
    $('#refresh')?.click();
  } else if (e.key === 'Escape' && document.activeElement === search && search.value) {
    search.value = '';
    filter();
  }
});
