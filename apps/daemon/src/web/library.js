// Keep filters local to the selected space. Sorting never changes route policy.
const libraryViews = new Map();
function libraryView() {
  if (!libraryViews.has(space))
    libraryViews.set(space, {
      tags: new Set(),
      sort: 'group',
      transport: '',
      source: '',
      untagged: false,
      status: '',
    });
  return libraryViews.get(space);
}
const compareNames = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' }).compare;
const sortModes = [
  ['group', 'Group accounts'],
  ['asc', 'Name A–Z'],
  ['desc', 'Name Z–A'],
  ['new', 'Newest installed'],
  ['old', 'Oldest installed'],
  ['updated', 'Recently updated'],
  ['tag', 'Tag A–Z'],
  ['status', 'Status'],
  ['transport', 'Transport'],
  ['source', 'Install source'],
  ['tools', 'Most tools'],
  ['last', 'Last used'],
  ['calls', 'Most calls'],
  ['failures', 'Most failures'],
  ['latency', 'Slowest average'],
  ['bytes', 'Largest responses'],
  ['expiry', 'OAuth expiry'],
];
function compareServers(mode, parent) {
  const numeric = (s) => {
    const a = s.activity;
    switch (mode) {
      case 'new':
        return -Date.parse(s.created);
      case 'old':
        return Date.parse(s.created);
      case 'updated':
        return -Date.parse(s.updated);
      case 'tools':
        return -s.tools.length;
      case 'last':
        return -(a?.last_used || 0);
      case 'calls':
        return -(a?.calls || 0);
      case 'failures':
        return -(a?.failures || 0);
      case 'latency':
        return a ? -a.total_ms / a.calls : Infinity;
      case 'bytes':
        return a ? -a.response_bytes / a.calls : Infinity;
      case 'expiry':
        return s.expires ? Date.parse(s.expires) : Infinity;
    }
  };
  const key = (s) => {
    switch (mode) {
      case 'group':
        return parent(s.server_id);
      case 'tag':
        return s.tags.join(',') || '\uffff';
      case 'status':
        return serverStatus(s);
      case 'transport':
        return s.transport;
      case 'source':
        return s.source;
      default:
        return s.name;
    }
  };
  return (a, b) =>
    (numeric(a) === undefined
      ? compareNames(key(a), key(b)) * (mode === 'desc' ? -1 : 1)
      : numeric(a) - numeric(b)) ||
    (mode === 'group' && a.server_id.length - b.server_id.length) ||
    compareNames(a.name, b.name) ||
    compareNames(a.server_id, b.server_id);
}
function serverStatus(s) {
  return !s.enabled ? 'disabled' : s.deferred ? 'on demand' : s.status;
}
function matchesServer(s, query, v) {
  if (
    (v.untagged && s.tags.length) ||
    (v.transport && v.transport !== s.transport) ||
    (v.source && v.source !== s.source) ||
    [...v.tags].some((t) => !s.tags.includes(t))
  )
    return false;
  const fields = {
    tag: s.tags,
    tool: s.tools,
    id: [s.server_id],
    name: [s.name],
    source: [s.source],
    transport: [s.transport],
    status: [serverStatus(s)],
    alias: s.aliases,
    category: s.categories,
  };
  const words = query.match(/(?:[^\s"]+|"[^"]*")+/g) || [];
  return words.every((word) => {
    const term = word.replaceAll('"', '');
    const [field, ...rest] = term.split(':');
    const scoped = rest.length && Object.hasOwn(fields, field);
    const needle = scoped ? rest.join(':') : term;
    return (scoped ? fields[field] : [s.searchText]).some((x) => x.toLowerCase().includes(needle));
  });
}
function serverControls(data, ordered, parent) {
  const v = libraryView(),
    wrap = el('div', null, 'library-controls');
  const allTags = [...new Set(data.flatMap((s) => s.tags))].sort(compareNames);
  function reorder() {
    ordered.sort(compareServers(v.sort, parent));
    for (const s of ordered) {
      s.row.classList.toggle('account', v.sort === 'group' && parent(s.server_id) !== s.server_id);
      rows.append(s.row);
    }
    filter();
  }
  function select(label, options, value, change) {
    const input = el('select');
    input.setAttribute('aria-label', label);
    for (const [id, name] of options) input.append(new Option(name, id, false, id === value));
    input.onchange = () => change(input.value);
    wrap.append(input);
    return input;
  }
  select('Sort servers', sortModes, v.sort, (value) => {
    v.sort = value;
    reorder();
  });
  for (const [field, title] of [
    ['transport', 'transports'],
    ['source', 'sources'],
  ]) {
    const items = [...new Set(data.map((s) => s[field]))].sort(compareNames);
    select(
      'Filter ' + field,
      [['', 'All ' + title], ...items.map((k) => [k, k.replaceAll('_', ' ')])],
      v[field],
      (value) => {
        v[field] = value;
        filter();
      }
    );
  }
  const chips = el('div', null, 'library-tags');
  function update() {
    chips.replaceChildren();
    for (const tag of v.untagged ? ['Untagged'] : v.tags) {
      chips.append(
        button(
          tag + ' ×',
          () => {
            v.untagged = false;
            v.tags.delete(tag);
            update();
          },
          'chip active'
        )
      );
    }
    filter();
  }
  const toggle = (tag) => {
    v.untagged = false;
    if (v.tags.has(tag)) v.tags.delete(tag);
    else v.tags.add(tag);
    update();
  };
  const picker = select(
    'Filter by tag',
    [['', 'Filter by tag'], ['-1', 'Untagged'], ...allTags.map((t, i) => [String(i), t])],
    '',
    (value) => {
      picker.value = '';
      if (value === '-1') {
        v.tags.clear();
        v.untagged = true;
        update();
      } else if (value) toggle(allTags[Number(value)]);
    }
  );
  wrap.append(
    button('Reset', () => {
      libraryViews.delete(space);
      search.value = '';
      snapshot = '';
      return refresh();
    }),
    chips
  );
  search.placeholder = 'Search names, aliases, tags or tools';
  search.title = 'Combine terms, e.g. tag:books tool:search or name:"open library"';
  wrap.append(
    button('Auto-tag servers', async () => {
      const { changed } = await api('manage.auto-tags', { space_id: space });
      await refresh();
      report('Added suggested tags to ' + changed + ' servers. Existing tags kept.');
    })
  );
  add(wrap);
  for (const s of ordered) {
    const label = s.row.firstElementChild;
    const a = s.activity;
    const date = (x) => new Date(x).toLocaleDateString();
    const details = [
      s.transport.toUpperCase(),
      s.source.replaceAll('_', ' '),
      s.tools.length + (s.tools.length === 1 ? ' tool' : ' tools'),
      'Installed ' + date(s.created),
      'Updated ' + date(s.updated),
    ];
    if (s.expires) details.push('OAuth expires ' + date(s.expires));
    label.append(el('small', details.join(' · '), 'muted'));
    if (a)
      label.append(
        el(
          'small',
          [
            a.calls + ' calls',
            a.failures + ' failed',
            Math.round(a.total_ms / a.calls) + ' ms avg',
            Math.round(a.response_bytes / a.calls) + ' B avg',
            'Last used ' + new Date(a.last_used * 1000).toLocaleString(),
          ].join(' · '),
          'muted'
        )
      );
    const box = el('div', null, 'library-tags');
    for (const tag of s.tags) box.append(button(tag, () => toggle(tag), 'chip'));
    box.append(
      button(
        s.tags.length ? 'Edit tags' : '+ Tags',
        () => {
          const input = el('input');
          input.value = s.tags.join(', ');
          input.placeholder = 'books, research, personal';
          input.setAttribute('aria-label', 'Tags');
          const suggestions = el('div', null, 'library-tags');
          for (const tag of allTags)
            suggestions.append(
              button(
                tag,
                () => {
                  const values = new Set(
                    input.value
                      .split(',')
                      .map((t) => t.trim().toLowerCase())
                      .filter(Boolean)
                  );
                  if (values.has(tag)) values.delete(tag);
                  else values.add(tag);
                  input.value = [...values].join(', ');
                },
                'chip'
              )
            );
          const target = { space_id: space, id: s.id };
          modal(
            'Tags · ' + s.name,
            el('p', 'Separate tags with commas. Clear the field to remove all tags.'),
            input,
            suggestions,
            button(
              'Save tags',
              () =>
                run('manage.tags', {
                  ...target,
                  tags: input.value
                    .split(',')
                    .map((t) => t.trim())
                    .filter(Boolean),
                }),
              'primary'
            )
          );
          input.focus();
        },
        'chip'
      )
    );
    label.append(box);
    s.row.server = s;
  }
  update();
}
