'use strict';
const needsAttention = (s) =>
  s.enabled && (s.missing_inputs?.length || s.expiring || s.recovery || s.status === 'auth_required' || s.status === 'error');
let lastAttention = new Set();
let currentPolicy = {};
const groups = {
  Gateway: ['Marketplace', 'Servers', 'Peers', 'Stats', 'Catalog', 'Library', 'Built-ins'],
  Access: ['Clients', 'Credentials', 'Approvals'],
  Routing: ['Portals', 'Spaces', 'Feature sets', 'Workspaces'],
  System: ['Logs', 'Configuration', 'Diagnostics'],
};

const subtitles = {
  Marketplace: 'One-click official MCP connectors, multi-account setup, and per-account permissions.',
  Servers: 'Manage installed MCP servers, accounts, OAuth connections and endpoints.',
  Peers: 'Multi-node peer-to-peer mesh, pairing, encrypted secret sync, and server placement.',
  Catalog: 'Browse and install servers from the registry catalog.',
  Library: 'Custom local server definitions saved to your daemon.',
  'Built-ins': 'Toggle built-in gateway servers and individual tools.',
  Clients: 'Manage connected MCP clients, API keys, portal bindings and access limits.',
  Credentials: 'Reusable OAuth and secret credential profiles linked to servers.',
  Approvals: 'Review pending client authorizations, tool calls and remembered grants.',
  Portals: 'Scoped MCP endpoints exposing curated tool subsets to bound clients.',
  Spaces: 'Isolated server environments and default routing space.',
  'Feature sets': 'Group tools and rules into reusable access sets.',
  Workspaces: 'Bind local project folders to spaces and feature sets.',
  Logs: 'Inspect per-server runtime logs and configure log retention.',
  Configuration: 'Gateway port, bulk import/export and active access policy.',
  Diagnostics: 'Daemon health checks, connectivity and configuration status.',
};

async function api(method, params = {}) {
  const r = await fetch('/api/' + method, {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      ...(token === 'cloudflare' ? {} : { Authorization: 'Bearer ' + token }),
    },
    body: JSON.stringify(params),
    redirect: 'error',
  });
  if (r.status === 401) {
    logout();
    $('#error').textContent = 'Your session ended. Sign in again.';
    throw Error($('#error').textContent);
  }
  const body = await r.json().catch(() => null);
  if (!r.ok) throw Error(body?.error || 'Request failed (' + r.status + ')');
  return body;
}

function form(title, fields, submit, initial = {}, hint = '') {
  const f = el('form'),
    inputs = [];
  if (hint) f.append(el('p', hint));
  for (const [key, label, kind = 'text', optional = false] of fields) {
    const l = el('label', label);
    let node;
    if (Array.isArray(kind)) {
      node = el('select');
      for (const option of kind)
        node.add(new Option(...(Array.isArray(option) ? option : [option, option])));
    } else {
      node = el(kind === 'json' ? 'textarea' : 'input');
      node.spellcheck = false;
      node.placeholder =
        key === 'args' ? '["--stdio"]' : kind === 'json' ? '{"KEY": "value"}' : '';
      if (kind !== 'json')
        node.type =
          kind === 'number' || kind === 'password' || kind === 'checkbox' ? kind : 'text';
      if (kind === 'json') {
        node.oninput = () => {
          const v = node.value.trim();
          if (!v) return node.classList.remove('invalid');
          try {
            JSON.parse(v);
            node.classList.remove('invalid');
          } catch {
            node.classList.add('invalid');
          }
        };
      }
    }
    if (key in initial) {
      if (kind === 'checkbox') node.checked = Boolean(initial[key]);
      else node.value = kind === 'json' ? JSON.stringify(initial[key], null, 2) : initial[key];
    }
    node.name = key;
    node.required = kind === 'checkbox' ? false : !optional;
    node.autocomplete = 'off';
    l.append(node);
    f.append(l);
    inputs.push([key, node, kind]);
  }
  const save = el('button', 'Continue', 'primary');
  f.append(save);
  f.onsubmit = async (ev) => {
    ev.preventDefault();
    save.disabled = true;
    try {
      const data = {};
      for (const [key, node, kind] of inputs) {
        if (node.disabled) continue;
        if (kind === 'checkbox') {
          data[key] = node.checked;
          continue;
        }
        const v = node.value.trim();
        if (!v) continue;
        data[key] =
          kind === 'json' ? JSON.parse(v) : kind === 'number' ? Number(v) : v;
      }
      await submit(data);
    } catch (e) {
      report(e);
    } finally {
      save.disabled = false;
    }
  };
  modal(title, f);
  return f;
}

async function run(method, p = {}, show = false) {
  const result = await api(method, p);
  if (show || result?.api_key)
    view(
      result?.api_key ? 'Save this key now' : 'Result',
      result?.api_key || result.content || result
    );
  else {
    dialog.close();
    report('Saved');
  }
  await refresh();
}

function edit(label, method, fields, params = {}, initial = {}, hint = '', cls = '') {
  return button(
    label,
    () => form(label, fields, (d) => run(method, { ...params, ...d }), initial, hint),
    cls
  );
}

function remove(label, method, p = {}, text = 'Remove this item?') {
  return button(
    label,
    () => {
      if (confirm(label + '? ' + text + ' This takes effect immediately.'))
        return run(method, p);
    },
    'danger'
  );
}

const nameField = ['name', 'Name'],
  serverField = ['server_id', 'Server ID'],
  json = (k, l, optional = true) => [k, l + ' (JSON)', 'json', optional];

function parseCallback(raw, authorization) {
  const expected = authorization.searchParams.get('redirect_uri'),
    state = authorization.searchParams.get('state');
  let url;
  try {
    url = new URL(raw.trim());
  } catch {
    throw Error('Paste the full redirect URL from the browser address bar.');
  }
  const query = url.searchParams;
  if (expected) {
    const target = new URL(expected);
    if (url.origin !== target.origin || url.pathname !== target.pathname)
      throw Error('Paste the full redirect URL ending in ' + target.pathname + '.');
  }
  if (state && query.get('state') !== state)
    throw Error('This link does not match the current sign-in. Use the redirect from the tab you just opened.');
  if (query.has('error'))
    throw Error('Access was declined. Start sign-in again.');
  if (query.getAll('code').length > 1)
    throw Error('This link has more than one authorization code.');
  if (!query.get('code')?.trim())
    throw Error('This link is missing the authorization code.');
  return { state, code: query.get('code'), iss: query.get('iss') };
}

async function signInServer(p) {
  const { authorization_url, space_id, server_id } = await api('servers.authenticate', p);
  const target = { space_id, server_id },
    url = new URL(authorization_url);
  if (
    url.protocol !== 'https:' &&
    !(
      url.protocol === 'http:' &&
      ['localhost', '127.0.0.1'].includes(url.hostname)
    )
  )
    throw Error('Insecure sign-in URL');
  const link = el('a', 'Continue to ' + url.host);
  link.href = url.href;
  link.target = '_blank';
  link.rel = 'noopener noreferrer';
  const status = el('p', 'Waiting for sign-in in the browser window...');
  status.role = 'status';
  const manual = el('details'),
    label = el('label', 'Full redirect URL'),
    input = el('input');
  input.type = 'url';
  input.spellcheck = false;
  input.placeholder = 'Paste the full redirect URL';
  label.append(input);
  const submit = button(
    'Complete sign-in',
    async () => {
      const callback = parseCallback(input.value, url);
      await api('servers.callback', { ...target, callback });
      if (!active()) return;
      input.value = '';
      manual.hidden = true;
      $('#dialogError').textContent = '';
      status.textContent = 'Callback accepted. Checking the connection...';
      check();
    },
    'primary'
  );
  manual.append(
    el('summary', 'Paste a callback URL instead'),
    el(
      'p',
      'If the redirect cannot reach Beacon Gateway, copy the entire URL from the browser address bar after approving access.'
    ),
    label,
    submit
  );
  const retry = button(
    'Start again',
    () => signInServer(target),
    'primary'
  );
  retry.hidden = true;
  modal('Sign in to ' + server_id, link, status, manual, retry);
  let next,
    checking = false,
    stopped = false;
  const active = () => !stopped && dialog.open && detail.contains(status);
  function stop() {
    stopped = true;
    clearTimeout(next);
    channel?.close();
    window.removeEventListener('focus', check);
    dialog.removeEventListener('close', stop);
  }
  function failed(message) {
    stop();
    status.textContent = message;
    link.hidden = manual.hidden = true;
    retry.hidden = false;
    $('#dialogError').textContent = '';
  }
  const deadline = Date.now() + 300000;
  async function check() {
    if (!active()) return stop();
    if (checking) return;
    clearTimeout(next);
    checking = true;
    try {
      const result = await api('servers.auth-status', target);
      if (!active()) return stop();
      if (result.status === 'connected') {
        stop();
        dialog.close();
        report(server_id + ' connected');
        refresh().catch(report);
        return;
      }
      if (['error', 'disconnected', 'auth_required'].includes(result.status))
        return failed('Sign-in did not finish. Check the server or start again.');
      status.textContent = 'Connecting to the server...';
    } catch {
      if (!active()) return stop();
      status.textContent = 'The console is unavailable. Retrying...';
    } finally {
      checking = false;
      if (Date.now() >= deadline)
        return failed('Sign-in timed out. Start again to get a new link.');
      if (active()) next = setTimeout(check, 2000);
    }
  }
  dialog.addEventListener('close', stop);
  window.addEventListener('focus', check);
  const channel =
    'BroadcastChannel' in window ? new BroadcastChannel('beacongw-oauth') : null;
  if (channel) channel.onmessage = check;
  check();
}

// Custom servers, catalog installs and extra accounts share one editor. The
// account template supplies field names only. Saved secrets stay on the daemon.
async function serverSetup(sp, definition, additional = false) {
  const target = { ...sp, server_id: definition?.id };
  const template = additional ? await api('manage.account-template', target) : null;
  const transport = template ? (template.stdio ? 'stdio' : 'http') : definition?.transport;
  const fields = [
    serverField,
    ['account_name', 'Account name', 'text', !additional],
    [
      'transport',
      'Connection',
      [
        ['URL (HTTP)', 'http'],
        ['Command (stdio)', 'stdio'],
      ],
    ],
  ];
  if (template?.registration)
    fields.push([
      'registration',
      'Google OAuth application',
      [
        ['Same app, separate Google login', 'shared'],
        ['Different OAuth application', 'new'],
      ],
    ]);
  if (!definition || template?.needs_url) fields.push(['url', 'HTTP URL']);
  if (!definition) fields.push(['command', 'Stdio command']);
  fields.push([
    'start',
    'After saving',
    [
      ['Connect now', 'connect'],
      ['Keep disabled', 'disabled'],
    ],
  ]);

  const f = form(
    additional ? 'Add account' : definition ? 'Install server' : 'Add server',
    fields,
    async ({ server_id, account_name, url, command, registration, start }) => {
      const stdio = controls.transport.value === 'stdio';
      const args = stdio && argumentsList ? argumentsList.read() : undefined;
      if (template?.needs_args && !args.length)
        throw Error('Add the command arguments for this account.');
      const credentials = stdio ? environment : headers;
      const values = credentials ? credentials.read() : undefined;
      let saved;
      if (template) {
        saved = await api('manage.account', {
          ...target,
          name: account_name,
          url,
          args,
          values,
          reuse_registration: registration !== 'new',
        });
      } else if (definition) {
        saved = await api('servers.add', { ...target, account_name, inputs: inputs.read() });
      } else {
        saved = await api('servers.create', {
          ...sp,
          server_id,
          account_name,
          enable: false,
          inputs: inputs.read(),
          ...(stdio ? { command, args, env: values } : { url, headers: values }),
        });
      }
      if (!dialog.open || !detail.contains(f)) return refresh();
      await finishSetup(saved, start);
    },
    definition ? { server_id: definition.id, transport } : {},
    template
      ? 'Use a new name and sign in separately. Existing access tokens are never copied.' +
          (template.stdio ? ' Local commands get a private home directory.' : '')
      : definition
        ? 'Review this definition and publisher before enabling it.'
        : ''
  );
  const controls = f.elements;
  controls.server_id.readOnly = !!definition;
  controls.transport.disabled = !!definition;
  controls.account_name.placeholder = additional ? 'Personal or Work' : 'Default (optional)';
  if (additional) {
    const preview = el('small');
    controls.account_name.after(preview);
    controls.account_name.oninput = () => {
      const suffix = controls.account_name.value
        .toLowerCase()
        .match(/[a-z0-9]+/g)
        ?.join('-');
      preview.textContent = suffix ? definition.id + '--' + suffix : '';
    };
  }

  const before = controls.start.parentElement;
  const warning = el('small', "Only run trusted commands. They use the daemon's permissions.");
  before.before(warning);
  const argumentsList = (!definition || template?.needs_args) && setupRows(before, 'argument');
  const environment =
    (!definition || template?.stdio) && setupRows(before, 'environment variable', template);
  const headers =
    (!definition || (template && !template.stdio)) && setupRows(before, 'header', template);
  const inputs = !template && setupRows(before, 'input');
  if (template?.needs_args) argumentsList.add();
  function update() {
    const stdio = controls.transport.value === 'stdio';
    warning.hidden = !stdio;
    for (const [node, hidden] of [
      [controls.command, !stdio],
      [controls.url, stdio],
    ]) {
      if (node) node.parentElement.hidden = node.disabled = hidden;
    }
    if (argumentsList) argumentsList.box.hidden = !stdio;
    if (environment) environment.box.hidden = !stdio;
    if (headers) headers.box.hidden = stdio;
    if (controls.registration) {
      for (const key of ['GOOGLE_MCP_CLIENT_ID', 'GOOGLE_MCP_CLIENT_SECRET']) {
        const field = controls.namedItem('v_' + key);
        if (!field) continue;
        field.parentElement.hidden = field.disabled = controls.registration.value === 'shared';
        field.required = !field.disabled;
      }
    }
  }
  controls.transport.onchange = update;
  if (controls.registration) controls.registration.onchange = update;
  update();
  (definition ? controls.account_name : controls.server_id).focus();
}

function setupRows(before, kind, template) {
  const box = el('div');
  before.before(box);
  const args = kind === 'argument';
  function append(key) {
    const row = el('div', null, 'setup-row');
    const value = el('input');
    value.autocomplete = 'off';
    value.spellcheck = false;
    if (!args) value.type = 'password';
    if (key !== undefined) {
      const label = el('label', key);
      value.name = 'v_' + key;
      label.append(value);
      box.append(label);
      return;
    }
    if (!args) {
      const name = el('input');
      name.placeholder = 'Name';
      name.setAttribute('aria-label', kind + ' name');
      row.append(name);
    }
    value.placeholder = args ? 'One argument' : 'Value';
    value.setAttribute('aria-label', kind + ' value');
    row.append(
      value,
      button('Remove', () => row.remove())
    );
    box.insertBefore(row, add);
    row.firstChild.focus();
  }
  const add = button('Add ' + kind, () => append());
  if (template && !args) {
    for (const key of template.fields) append(key);
  } else box.append(add);
  return {
    box,
    add: () => append(),
    read() {
      if (template && !args)
        return Object.fromEntries(
          [...box.querySelectorAll('input:enabled')]
            .filter((node) => node.value)
            .map((node) => [node.name.slice(2), node.value])
        );
      const rows = [...box.querySelectorAll('.setup-row')];
      if (args) return rows.map((row) => row.firstChild.value);
      const entries = new Map();
      for (const row of rows) {
        const [name, value] = row.querySelectorAll('input');
        const key = name.value.trim();
        if (!key || entries.has(key)) throw Error('Enter a unique ' + kind + ' name.');
        entries.set(key, value.value);
      }
      return Object.fromEntries(entries);
    },
  };
}

async function finishSetup({ space_id, server_id, enabled }, start) {
  const target = { space_id, server_id };
  if (start === 'disabled') {
    if (enabled) await api('servers.disable', target);
    dialog.close();
    report('Saved ' + server_id);
    return refresh();
  }
  const progress = el('progress');
  modal(
    'Connecting ' + server_id,
    el('p', 'Approve access if a browser window opens.'),
    progress
  );
  try {
    const result = await api('servers.enable', target).catch(async (error) => {
      // Enabling sets the flag before connecting. Leave failed setups disabled.
      await api('servers.disable', target);
      throw error;
    });
    if (!dialog.open || !detail.contains(progress)) return;
    if (result.audible_login) audibleLogin(target);
    else if (result.status === 'auth_required') await signInServer(target);
    else {
      dialog.close();
      report(server_id + ' connected');
    }
  } catch (e) {
    if (dialog.open && detail.contains(progress))
      modal(
        'Account saved',
        el('p', 'Check the configuration for ' + server_id + ' and retry from Servers.'),
        el('p', e.message, 'danger')
      );
  } finally {
    await refresh();
  }
}

const endpoint = (id) => '/servers/' + id + '/mcp';
const accountTitle = (s, paths) => {
  const label =
    paths?.label ?? (s.server_id.includes('--') ? s.server_id.split('--')[1] : null) ?? 'Default';
  const base = s.server_id.includes('--') ? s.server_id.split('--')[0] : s.name;
  return { title: base + ' · ' + label, label };
};

function accountPaths(s, p, paths, scoped) {
  const { title, label } = accountTitle(s, paths),
    preferred = paths?.preferred || s.server_id;
  const list = el('div', null, 'modal-list'),
    controls = el('div', null, 'dialog-actions');
  controls.append(
    edit(
      'Rename account',
      'manage.rename-account',
      [['name', 'Account name', 'text', true]],
      p,
      { name: label },
      scoped
        ? 'Previous URLs keep working. Update clients to the new URL before removing an old alias, or those connections will stop working. Leave blank for Default.'
        : 'This space uses the shared gateway URL. Renaming changes the display name only.'
    )
  );
  if (scoped) {
    row('Preferred', endpoint(preferred), [], 'active', list);
    if (preferred !== s.server_id)
      row('Server ID', endpoint(s.server_id), [], '', list);
    for (const alias of paths?.aliases || [])
      row(
        'Alias',
        endpoint(alias),
        [
          button(
            'Remove',
            async () => {
              if (
                confirm(
                  'Remove alias ' +
                    endpoint(alias) +
                    '? Clients using this path will stop working. Switch them to ' +
                    endpoint(preferred) +
                    ' first.'
                )
              )
                await run('manage.remove-alias', { ...p, alias });
            },
            'danger'
          ),
        ],
        '',
        list
      );
    controls.append(
      edit(
        'Add alias',
        'manage.add-alias',
        [['alias', 'Alias (e.g. mail)']],
        p,
        {},
        'For example, mail adds /servers/mail/mcp with the same credentials and permissions.'
      )
    );
  }
  modal(
    title,
    el(
      'p',
      scoped
        ? 'MCP clients can connect through any URL listed here.'
        : 'Only the default space uses per-server URLs.'
    ),
    controls,
    list
  );
}

function logsView(title, data) {
  if (!Array.isArray(data) || !data.length || typeof data[0] !== 'object')
    return view(title, data);
  const query = el('input');
  query.type = 'search';
  query.placeholder = 'Filter logs…';
  query.setAttribute('aria-label', 'Filter logs');
  const level = el('select');
  level.setAttribute('aria-label', 'Filter log level');
  for (const [label, value] of [
    ['All levels', ''],
    ['Error', 'error'],
    ['Warn', 'warn'],
    ['Info', 'info'],
    ['Debug', 'debug'],
  ])
    level.add(new Option(label, value));
  let rawMode = false;
  const rawBtn = button('Raw JSON', () => {
    rawMode = !rawMode;
    rawBtn.textContent = rawMode ? 'Formatted' : 'Raw JSON';
    render();
  });
  const copyBtn = button('Copy', async () => {
    await navigator.clipboard.writeText(JSON.stringify(data, null, 2));
    $('#dialogError').classList.remove('danger');
    $('#dialogError').textContent = 'Copied';
  });
  const controls = el('div', null, 'inline-filter');
  controls.append(query, level, rawBtn, copyBtn);
  const body = el('div');

  function render() {
    body.replaceChildren();
    if (rawMode) {
      body.append(el('pre', JSON.stringify(data, null, 2)));
      return;
    }
    const q = query.value.trim().toLowerCase();
    const lvl = level.value;
    const list = el('div', null, 'modal-list');
    let count = 0;
    for (const entry of data) {
      const rawLevel = String(entry.level || entry.severity || 'info').toLowerCase();
      if (lvl && !rawLevel.includes(lvl)) continue;
      const msg =
        entry.message || entry.msg || entry.text || JSON.stringify(entry);
      const ts = entry.timestamp || entry.time || entry.at || '';
      const timeStr = ts
        ? new Date(ts).toLocaleTimeString(undefined, { hour12: false })
        : '';
      if (q && !(rawLevel + ' ' + msg + ' ' + timeStr).toLowerCase().includes(q))
        continue;
      const item = el('div', null, 'log-entry');
      const badgeKind = rawLevel.includes('err')
        ? 'error'
        : rawLevel.includes('warn')
          ? 'warn'
          : rawLevel.includes('info')
            ? 'ok'
            : '';
      item.append(
        el('span', timeStr || '—', 'log-time'),
        el('span', rawLevel, 'badge ' + badgeKind),
        el('span', msg)
      );
      list.append(item);
      count++;
    }
    if (!count) list.append(emptyState('No matching log entries.'));
    body.append(list);
  }
  query.oninput = level.onchange = render;
  render();
  modal(title, controls, body);
}

function featuresView(title, data) {
  if (!data || typeof data !== 'object' || Array.isArray(data))
    return view(title, data);
  const sections = [
    ['Tools', Array.isArray(data.tools) ? data.tools : []],
    ['Resources', Array.isArray(data.resources) ? data.resources : []],
    ['Prompts', Array.isArray(data.prompts) ? data.prompts : []],
  ].filter(([, list]) => list.length > 0);
  if (!sections.length) return view(title, data);

  const query = el('input');
  query.type = 'search';
  query.placeholder = 'Filter tools, resources, prompts…';
  query.setAttribute('aria-label', 'Filter features');
  let rawMode = false;
  const rawBtn = button('Raw JSON', () => {
    rawMode = !rawMode;
    rawBtn.textContent = rawMode ? 'Structured' : 'Raw JSON';
    render();
  });
  const copyBtn = button('Copy', async () => {
    await navigator.clipboard.writeText(JSON.stringify(data, null, 2));
    $('#dialogError').classList.remove('danger');
    $('#dialogError').textContent = 'Copied';
  });
  const controls = el('div', null, 'inline-filter');
  controls.append(query, rawBtn, copyBtn);
  const body = el('div');

  function render() {
    body.replaceChildren();
    if (rawMode) {
      body.append(el('pre', JSON.stringify(data, null, 2)));
      return;
    }
    const q = query.value.trim().toLowerCase();
    const list = el('div', null, 'modal-list');
    let count = 0;
    for (const [heading, items] of sections) {
      const matched = items.filter((item) => {
        const name = item.name || item.uri || '';
        const desc = item.description || '';
        return !q || (name + ' ' + desc).toLowerCase().includes(q);
      });
      if (!matched.length) continue;
      list.append(sectionHeader(heading, matched.length));
      for (const item of matched) {
        const name = item.name || item.uri || 'Unnamed';
        const desc = item.description || item.mimeType || '';
        row(
          name,
          desc,
          [button('Schema', () => view(name, item))],
          item.enabled === false ? 'disabled' : '',
          list
        );
        count++;
      }
    }
    if (!count) list.append(emptyState('No matching features.'));
    body.append(list);
  }
  query.oninput = render;
  render();
  modal(title, controls, body);
}

const needsLogin = (s) => s.enabled && (
  s.status === 'auth_required' || ['AUTH_REQUIRED', 'AUTH_EXPIRED'].includes(s.recovery?.code)
);

function audibleLogin(p) {
  const market = el('select');
  for (const locale of ['us', 'uk', 'de', 'fr', 'ca', 'it', 'au', 'in', 'jp', 'es', 'br'])
    market.add(new Option(locale.toUpperCase(), locale));
  const label = el('label', 'Audible marketplace');
  label.append(market);
  modal('Sign in to Audible', label,
    el('p', p.server_id !== 'audible' ? 'Sign in for ' + p.server_id + '. This account has its own Audible profile.' : 'This updates the default Audible profile on the gateway host. Other spaces using that profile will share this login.'),
    button('Start sign-in', async () => {
      const { id, url } = await api('manage.audible-start', { ...p, locale: market.value });
      const target = { ...p, id };
      const cancel = () => api('manage.audible-cancel', target).catch(() => {});
      if (!dialog.open || !detail.contains(market)) return cancel();
      const link = el('a', 'Continue to ' + new URL(url).host);
      link.href = url;
      link.target = '_blank';
      link.rel = 'noopener noreferrer';
      const input = el('input');
      input.type = 'password';
      input.autocomplete = 'off';
      input.spellcheck = false;
      const field = el('label', 'Full Amazon redirect URL');
      field.append(input);
      dialog.addEventListener('close', cancel, { once: true });
      modal('Sign in to Audible', link,
        el('p', 'Sign in on Amazon. The final page may say “Page not found”. Copy its full address and paste it here within 10 minutes. Keep this link private.'),
        field, button('Complete sign-in', async () => {
          const redirect = input.value.trim();
          input.value = '';
          await api('manage.audible-finish', { ...target, redirect });
          dialog.removeEventListener('close', cancel);
          if (!detail.contains(input)) return;
          dialog.close();
          await refresh();
          report('Audible signed in. You can retry your request.');
        }, 'primary'));
    }, 'primary'));
}

function loginAction(s, p, managing = false) {
  if (!s.enabled) return null;
  const style = needsLogin(s) ? 'primary' : '';
  if (s.audible_login)
    return button('Sign in to Audible', () => audibleLogin(p), style);
  if (s.status === 'auth_required' || (s.http && s.oauth_connected && (managing || needsLogin(s))))
    return button('Sign in', () => signInServer(p), style);
  const carousell = s.server_id.split('--')[0] === 'carousell';
  if (needsLogin(s) || ['CONFIG_REQUIRED', 'ACCOUNT_REQUIRED'].includes(s.recovery?.code) ||
      (managing && carousell)) {
    const title = needsLogin(s) ? 'Sign-in help' : 'Setup help';
    return button(title, () => {
      const items = s.recovery ? [el('p', s.recovery.action)] : [];
      if (carousell) {
        items.push(
          el('p', 'For listing searches without an endpoint file, use search_app_listings. The search_items tool requires an endpoint manifest.'),
          el('p', 'Hong Kong and Singapore use separate sessions. Check login_status for the selected region. Signing in on the website alone does not connect the local server.')
        );
      }
      items.push(button('Restart server', () => run('manage.restart', p)));
      modal(title + ' · ' + s.server_id, ...items);
    });
  }
  return null;
}

function serverDialog(s, p, path, managed, paths) {
  const inspectTools = el('div', null, 'tools'),
    configTools = el('div', null, 'tools'),
    lifeTools = el('div', null, 'tools');
  inspectTools.append(
    button('Features', async () =>
      featuresView('Features · ' + s.name, await api('servers.features', p))
    ),
    button('Details', async () =>
      view('Details · ' + s.name, await api('servers.inspect', p))
    ),
    button('Logs', async () =>
      logsView('Server logs · ' + s.name, await api('logs.list', p))
    )
  );
  configTools.append(
    edit(
      'Configure',
      'servers.configure',
      [
        json('inputs', 'Inputs'),
        json('env', 'Environment'),
        json('args', 'Arguments'),
        json('headers', 'Headers'),
      ],
      p,
      {},
      'Enter changed keys only. Use null to remove a key. Restart to apply changes.'
    ),
    button('Proxy', () =>
      form(
        'Outbound proxy · ' + s.name,
        [
          [
            'proxy',
            'Proxy URL (http://, https://, socks5h://, direct to bypass, blank to clear)',
            'text',
            true,
          ],
          [
            'no_proxy',
            'No-proxy bypass list (comma-separated hosts/CIDRs, blank to clear)',
            'text',
            true,
          ],
        ],
        (d) => {
          const proxyVal = String(d.proxy || '').trim();
          const noProxyVal = String(d.no_proxy || '').trim();
          return run('servers.configure', {
            ...p,
            env: {
              MCP_PROXY: proxyVal || null,
              NO_PROXY: noProxyVal || null,
            },
          });
        },
        {},
        'Overrides global proxy for this server/account. Use "direct" to bypass global proxy. Restart server to apply.'
      )
    ),
    button('Account name and aliases', () =>
      accountPaths(s, p, paths, path !== '/mcp')
    ),
    button('Link profile', async () => {
      const profiles = await api('manage.profiles');
      form(
        'Credential profile',
        [
          [
            'profile_id',
            'Profile',
            [
              ['None (server-owned credentials)', 'none'],
              ...profiles.map((x) => [x.name, x.id]),
            ],
          ],
        ],
        (d) =>
          run('manage.link', {
            ...p,
            profile_id: d.profile_id === 'none' ? null : d.profile_id,
          }),
        { profile_id: 'none' }
      );
    }),
    edit(
      'Export',
      'config.export',
      [['format', 'Format', ['cursor', 'claude', 'vscode']]],
      { space_id: space, server_id: s.server_id },
      {},
      'Secrets are omitted.'
    )
  );
  const login = loginAction(s, p, true);
  if (login) lifeTools.append(login);
  if (s.http && !s.oauth_connected && s.status !== 'auth_required')
    lifeTools.append(button('Authenticate', () => signInServer(p)));
  lifeTools.append(
    button('Restart', () => run('manage.restart', p)),
    managed
      ? el('small', 'Remove this server in gateway.toml.')
      : remove('Remove server', 'servers.remove', p)
  );

  const items = [];
  if (s.message) items.push(el('p', s.message, s.status === 'error' ? 'danger' : ''));
  const fullUrl =
    path === '/mcp' ? $('#health').textContent : new URL(path, location.origin).href;
  items.push(codeBlock('MCP endpoint', fullUrl));

  const s1 = el('div', null, 'modal-section');
  s1.append(el('h3', 'Inspect & debug'), inspectTools);
  const s2 = el('div', null, 'modal-section');
  s2.append(el('h3', 'Configuration'), configTools);
  const s3 = el('div', null, 'modal-section');
  s3.append(el('h3', 'Lifecycle'), lifeTools);
  items.push(s1, s2, s3);

  modal(accountTitle(s, paths).title, ...items);
}

const queries = {
  Marketplace: 'manage.connectors-catalog',
  Servers: 'servers.list',
  Peers: 'manage.peers',
  Catalog: 'registry.list',
  Library: 'library.list',
  'Built-ins': 'manage.builtins',
  Clients: 'clients.list',
  Credentials: 'manage.profiles',
  Approvals: 'manage.approvals',
  Portals: 'policy',
  Spaces: 'spaces.list',
  'Feature sets': 'feature-sets.list',
  Workspaces: 'workspaces.list',
  Logs: 'servers.list',
  Configuration: 'port.get',
  Diagnostics: 'doctor',
};

async function render(ticket) {
  const current = page,
    sp = { space_id: space },
    method = queries[current];
  const data = await api(
    method,
    ['Marketplace', 'Servers', 'Logs', 'Feature sets', 'Workspaces', 'Built-ins'].includes(current)
      ? sp
      : {}
  );
  if (current === 'Catalog') {
    const installed = new Set((await api('servers.list', sp)).map((s) => s.server_id));
    for (const d of data) d.installed = installed.has(d.id);
  }
  const policy = await api('policy');
  if (ticket !== epoch) return;
  currentPolicy = policy || {};

  if (current === 'Servers') {
    const index = await api('manage.server-index', sp);
    if (ticket !== epoch) return;
    for (const s of data) {
      const info = index[s.id] || {};
      Object.assign(s, info);
      s.capabilities ||= [];
      s.tags ||= [];
      s.tools ||= [];
      s.categories ||= [];
      s.source ||= 'unknown';
      s.transport ||= 'unknown';
      s.aliases = policy.accounts?.[s.server_id]?.aliases || [];
      s.expiring = Boolean(s.expires && Date.parse(s.expires) < Date.now() + 86400000);
      s.searchText = [s.name,s.server_id,...s.capabilities,...s.aliases,...s.tags,...s.categories,...s.tools,
        s.source,s.transport,serverStatus(s),s.recovery?.code].join(' ').toLowerCase();
    }
  }

  if (current === 'Servers') {
    const providers = new Map();
    for (const s of data) {
      for (const label of s.capabilities) {
        if (!providers.has(label)) providers.set(label, []);
        providers.get(label).push(s.server_id);
      }
    }
    for (const s of data) {
      s.overlap = s.capabilities.filter(label => providers.get(label).length > 1);
      s.alternatives = s.overlap.map(label => label + ' · ' + providers.get(label).join(', '));
    }
  }

  // Update sidebar attention badges in background
  if (current === 'Servers' && Array.isArray(data)) {
    const issues = data.filter(needsAttention);
    setNavBadge('Servers', issues.length, 'warn');
    const key = (s) => JSON.stringify([space, s.server_id, s.status, s.recovery?.code]);
    const added = issues.filter((s) => !lastAttention.has(key(s)));
    if (added.length && !dialog.open) {
      const first = added[0];
      report(added.length > 1
        ? added.length + ' servers need attention. Use the Needs attention filter.'
        : first.server_id + ' · ' + (first.status === 'auth_required'
          ? 'Sign in required' : first.recovery?.action || (first.expiring ? 'Check OAuth expiry' : 'Check the connection')));
    }
    lastAttention = new Set(issues.map(key));
  } else if (current === 'Approvals' && data) {
    const pendingTotal =
      (data.consents?.length || 0) + (data.requests?.length || 0);
    showPending(pendingTotal);
  }

  const state = JSON.stringify([current, space, data, policy]);
  if (state === snapshot) return;
  snapshot = state;
  rows.replaceChildren();
  actions.replaceChildren();
  stats({});
  setFilters();
  setSubtitle(subtitles[current] || '');
  search.hidden = !Array.isArray(data);

  if (page === 'Servers') {
    const needsAuth = data.filter(needsLogin).length;
    const connected = data.filter((x) => x.status === 'connected').length;
    stats({
      Installed: data.length,
      Connected: connected,
      'Needs sign-in': needsAuth,
      Disabled: data.filter((x) => !x.enabled).length,
    });
    setFilters(
      [
        ['All', ''],
        ['Enabled', 'enabled'],
        ['Connected', 'connected'],
        ['Disconnected', 'disconnected'],
        ['Connecting', 'connecting'],
        ['Authenticating', 'authenticating'],
        ['Refreshing', 'refreshing'],
        ['Overlapping providers', 'overlap'],
        ['OAuth expiring', 'expiring'],
        ['Needs sign-in', 'auth_required'],
        ['Needs attention', 'attention'],
        ['On demand', 'on_demand'],
        ['Disabled', 'disabled'],
        ['Error', 'error'],
      ],
      (r, f) => {
        if (f === 'enabled') return r.server.enabled;
        if (f === 'overlap') return r.server.overlap.length > 0;
        if (f === 'expiring') return r.server.expiring;
        if (f === 'auth_required') return needsLogin(r.server);
        if (f === 'attention') return r.dataset.attention === 'true';
        if (f === 'on_demand') return r.server.deferred;
        return r.dataset.status === f;
      }
    );
    add(button('Add server', () => serverSetup(sp), 'primary'));
    const ids = new Set(data.map((s) => s.server_id)),
      parent = (id) => (id.split('--')[0] !== id && ids.has(id.split('--')[0]) ? id.split('--')[0] : id);
    const ordered = [...data].sort(compareServers(libraryView().sort, parent));
    for (const s of ordered) {
      const p = { ...sp, server_id: s.server_id },
        paths = policy.accounts?.[s.server_id],
        path =
          policy.endpoints?.[s.server_id] ||
          (policy.servers[s.server_id]
            ? endpoint(paths?.preferred || s.server_id)
            : '/mcp');
      const tools = [
        button(
          s.enabled ? 'Disable' : 'Enable',
          () => run(s.enabled ? 'servers.disable' : 'servers.enable', p)
        ),
        button('Manage', () =>
          serverDialog(s, p, path, policy.managed.includes(s.server_id), paths)
        ),
      ];
      if (s.overlap.length) tools.push(button('Compare providers', () => {
        const choices = s.alternatives.map(text => el('p', text));
        for (const [id, portal] of Object.entries(policy.portals)) {
          if (portal.space_id !== space || portal.mode === 'standard') continue;
          const eligible = data.filter(item => item.enabled &&
            (portal.servers.includes('*') || portal.servers.includes(item.server_id)) &&
            !portal.blocked_servers?.includes(item.server_id));
          for (const label of s.overlap) {
            const ids = eligible.filter(item => item.capabilities.includes(label)).map(item => item.server_id);
            if (!ids.length) continue;
            const selected = portal.preferred_providers?.[label];
            choices.push(button(id + ' · ' + label + ' · ' + (selected || 'Automatic'), () =>
              form('Preferred provider · ' + id, [['provider', label,
                [['Automatic', ''], ...ids.map(name => [name, name])], true]], async ({provider}) => {
                const latest = (await api('policy')).portals[id];
                if (!latest || latest.space_id !== space) throw Error('Reload the portal');
                const preferred = {...latest.preferred_providers};
                if (provider) preferred[label] = provider;
                else delete preferred[label];
                await run('manage.portal', {id, portal: {...latest, preferred_providers: preferred}});
              }, {provider: selected || ''}, 'Changes search ranking only. Client permissions and approvals still apply.')));
          }
        }
        modal('Overlapping capabilities', ...choices);
      }));
      const isAccount = parent(s.server_id) !== s.server_id;
      if (!isAccount)
        tools.splice(
          1,
          0,
          button('Add account', () => serverSetup(sp, { id: s.server_id }, true))
        );
      if (s.missing_inputs?.length) {
        tools.unshift(button('Supply credentials', () => form('Required inputs · ' + s.name,
          s.missing_inputs.map((label,i) => ['field' + i, label, 'password']),
          async values => {
            const inputs = Object.fromEntries(s.missing_inputs.map((label,i) => [label, values['field' + i]]));
            await api('servers.configure', {...p, inputs});
            if (s.enabled) await run('manage.restart', p);
            else { dialog.close(); await refresh(); }
          }, {}, 'Save encrypted inputs for this installation. Enabled servers will restart.')));
      }
      const login = loginAction(s, p);
      if (login) tools.unshift(login);
      const statusLabel = !s.enabled
        ? 'disabled'
        : s.deferred
          ? 'on demand'
          : s.status;
      const r = row(
        accountTitle(s, paths).title,
        [path, ...(paths?.aliases || []).map(endpoint)].join(' · '),
        tools,
        statusLabel
      );
      r.dataset.attention = String(Boolean(needsAttention(s)));
      if (s.enabled && s.recovery && s.status !== 'auth_required') {
        const { tool, code, action } = s.recovery;
        const hint = s.audible_login && needsLogin(s) ? 'Use Sign in to Audible to connect your account.' : action;
        r.firstElementChild.append(el('small', tool + ' · ' + code.replaceAll('_', ' ') + ' · ' + hint, 'danger'));
      }
      if (s.missing_inputs?.length)
        r.firstElementChild.append(el('small', 'Required inputs · ' + s.missing_inputs.join(', '), 'danger'));
      if (s.enabled && s.expires && !s.expiring)
        r.firstElementChild.append(el('small', 'OAuth expires ' + new Date(s.expires).toLocaleString()));
      if (s.expiring && s.enabled) r.firstElementChild.append(el('small',
        Date.parse(s.expires) <= Date.now() ? 'OAuth credential expired' : 'OAuth credential expires within 24 hours','danger'));
      s.row = r;
      if (isAccount && libraryView().sort === 'group') r.classList.add('account');
    }
    serverControls(data, ordered, parent);
  } else if (page === 'Portals') {
    const portalEntries = Object.entries(policy.portals);
    const usage = policy.code_usage || {};
    const boundClients = Object.keys(policy.bindings).length;
    stats({
      Portals: portalEntries.length,
      'Bound clients': boundClients,
      'Available servers': Object.keys(policy.servers).length,
      'Code workflows': usage.workflows || 0,
    });
    const configure = (id, portal) =>
      edit(
        id ? 'Edit' : 'Create portal',
        'manage.portal',
        [
          ['id', 'Portal ID (lowercase letters, digits and hyphens)'],
          json('portal', 'Portal configuration', false),
        ],
        {},
        {
          id: id || '',
          portal: portal || {
            space_id: space,
            servers: ['*'],
            mode: 'compact',
            eager_tools: [],
            tools: null,
            automatic: [],
            max_result_bytes: 32768,
            web_search: false,
          },
        },
        'Choose server IDs (or ["*"] for all servers in space) and standard, minimal or compact mode. eager_tools pins high-frequency tools directly in compact mode. Set code_only, unified and discover_all to true in compact mode for automatic discovery on /mcp. Bind a client under Clients to restrict its other routes.',
        id ? '' : 'primary'
      );
    add(configure());
    for (const [id, portal] of portalEntries)
      row(
        id,
        (portal.unified ? '/mcp for bound clients · ' : '') +
          '/portals/' +
          id +
          '/mcp · ' +
          (portal.servers.join(', ') || 'no servers'),
        [
          button('Connect', () => connectWizard({ endpoint: 'portal', portalId: id })),
          configure(id, portal),
          remove('Remove', 'manage.portal', { id, portal: null }),
        ],
        portal.mode
      );
  } else if (page === 'Peers') {
    const id = data.identity || {};
    const peers = data.peers || [];
    const placement = data.placement || {};
    const localServers = data.local_servers || [];
    const gs = data.gateway_settings || {};
    const wasmBlobs = data.wasm_blobs || [];
    const hooks = data.hooks || [];
    const localHash = data.local_state_hash || '';
    const onlineCount = peers.filter((p) => p.last_status === 'online').length;
    const inSyncCount = peers.filter((p) => p.in_sync).length;
    const syncedTools = peers.reduce((sum, p) => sum + (p.remote_tool_count || 0), 0);
    stats({
      Node: id.node_name || 'local',
      Peers: peers.length,
      'In sync': inSyncCount + '/' + onlineCount,
      'WASM blobs': wasmBlobs.length,
      'WASM hooks': hooks.length,
      'Synced tools': syncedTools,
      'Unified /mcp': gs.unified_mode || 'standard',
    });
    add(
      button(
        'Generate invite',
        async () => {
          const inv = await api('manage.peer-invite', {});
          modal(
            'Peer pairing invite',
            el(
              'p',
              'Paste this invite code into another Beacon Gateway node (Peers → Join peer). Expires in 15 minutes and is single-use.'
            ),
            codeBlock('Invite code', inv.invite_code),
            codeBlock(
              'Details',
              JSON.stringify(
                {
                  node: inv.node_name,
                  url: inv.url,
                  token: inv.token,
                  expires_at: new Date(inv.expires_at * 1000).toISOString(),
                },
                null,
                2
              )
            )
          );
        },
        'primary'
      ),
      button('Join peer', () =>
        form(
          'Pair with a remote Beacon Gateway',
          [
            ['invite_code', 'Invite code (beacon-pair://...)'],
            ['sync_secrets', 'Sync encrypted API keys & secrets', 'checkbox'],
          ],
          (d) =>
            run('manage.peer-pair', {
              invite_code: d.invite_code,
              sync_secrets: !!d.sync_secrets,
            }),
          { sync_secrets: false },
          'Paste the beacon-pair:// code generated on the remote node.'
        )
      ),
      button('Sync all', () => run('manage.peer-sync', {})),
      edit(
        'Node identity',
        'manage.peer-identity',
        [
          ['node_name', 'Node display name'],
          ['advertise_url', 'Reachable URL (Tailscale / LAN / HTTPS)'],
        ],
        {},
        {
          node_name: id.node_name || '',
          advertise_url: id.advertise_url || '',
        },
        'Other peers connect to this URL when pairing and syncing.'
      ),
      button('Lazy & Unified', () =>
        form(
          'Unified /mcp & Lazy Scale-to-Zero',
          [
            [
              'unified_mode',
              'Unified /mcp mode',
              [
                ['Compact (lazy query_tools + call_tool)', 'compact'],
                ['Minimal (lazy query_tools + call_tool)', 'minimal'],
                ['Standard (all tools eager)', 'standard'],
              ],
            ],
            [
              'unified_eager_tools',
              'Pinned eager tools (comma-separated, optional)',
              'text',
              true,
            ],
            [
              'idle_timeout_secs',
              'Idle scale-to-zero timeout in seconds (blank = never)',
              'number',
              true,
            ],
          ],
          (d) => {
            const eager = String(d.unified_eager_tools || '')
              .split(',')
              .map((s) => s.trim())
              .filter(Boolean);
            const idle =
              d.idle_timeout_secs === '' || d.idle_timeout_secs == null
                ? null
                : Number(d.idle_timeout_secs);
            return run('manage.gateway-settings', {
              unified_mode: d.unified_mode,
              unified_eager_tools: eager,
              idle_timeout_secs: Number.isFinite(idle) && idle > 0 ? idle : null,
            });
          },
          {
            unified_mode: gs.unified_mode || 'standard',
            unified_eager_tools: (gs.unified_eager_tools || []).join(', '),
            idle_timeout_secs: gs.idle_timeout_secs ?? '',
          },
          'Compact mode cuts unified /mcp prompt overhead to ~2 meta-tools while keeping cached tool schemas searchable. Idle timeout disconnects inactive stdio/HTTP upstreams automatically.'
        )
      ),
      button('Add WASM Hook', () =>
        form(
          'Register synced WASM Gateway Hook',
          [
            ['name', 'Hook name (e.g. pii-redactor)'],
            ['wasm_path', 'Path to .wasm Component file on this node (ingested & synced via SHA-256)'],
            ['allowed_hosts', 'Allowed outbound hosts (comma-separated, blank = none)', false, true],
            ['max_memory_mb', 'Max memory MiB (default 64)', false, true],
            ['timeout_ms', 'Timeout ms (default 10000)', false, true],
          ],
          (d) => {
            const allowed = String(d.allowed_hosts || '')
              .split(',')
              .map((s) => s.trim())
              .filter(Boolean);
            const caps = { allowed_hosts: allowed };
            if (Number(d.max_memory_mb) > 0) caps.max_memory_mb = Number(d.max_memory_mb);
            if (Number(d.timeout_ms) > 0) caps.timeout_ms = Number(d.timeout_ms);
            return run('manage.peer-hook-upsert', {
              name: String(d.name || '').trim(),
              wasm_path: String(d.wasm_path || '').trim(),
              enabled: true,
              capabilities: caps,
            });
          },
          { max_memory_mb: '64', timeout_ms: '10000' },
          'Ingests the local .wasm hook into the content-addressed blob store and syncs both the binary and hook config to all peers.'
        )
      ),
      button('Outbound Proxy', () =>
        form(
          'Global Outbound Proxy',
          [
            [
              'proxy',
              'Proxy URL (http://, https://, socks5h://, direct, or blank)',
              'text',
              true,
            ],
            [
              'no_proxy',
              'No-proxy bypass list (comma-separated hosts/CIDRs, optional)',
              'text',
              true,
            ],
          ],
          (d) =>
            run('manage.gateway-settings', {
              proxy: String(d.proxy || '').trim() || null,
              no_proxy: String(d.no_proxy || '').trim() || null,
            }),
          {
            proxy: gs.proxy || '',
            no_proxy: gs.no_proxy || '',
          },
          'Applies to gateway HTTP upstreams, peer sync, and stdio MCP servers unless overridden per-server or via CLI --proxy.'
        )
      )
    );
    for (const p of peers) {
      const meta = [
        p.url,
        p.last_latency_ms != null ? p.last_latency_ms + 'ms' : null,
        p.in_sync
          ? 'converged (' + (localHash ? localHash.slice(0, 8) : 'ok') + ')'
          : p.remote_state_hash
            ? 'digest ' + p.remote_state_hash.slice(0, 8)
            : null,
        p.clock_skew_ms != null && Math.abs(p.clock_skew_ms) > 1000
          ? 'skew ' + (p.clock_skew_ms > 0 ? '+' : '') + p.clock_skew_ms + 'ms'
          : null,
        (p.remote_tool_count || 0) + ' cached tools',
        p.synced_blob_count ? p.synced_blob_count + ' wasm blobs' : null,
        p.sync_secrets ? 'secrets: on' : 'secrets: off',
        p.last_sync_at
          ? 'synced ' + new Date(p.last_sync_at * 1000).toLocaleTimeString()
          : 'never synced',
        p.consecutive_failures > 0 ? 'failures: ' + p.consecutive_failures : null,
        p.last_error ? 'err: ' + p.last_error : null,
      ]
        .filter(Boolean)
        .join(' · ');
      row(
        p.name + (p.enabled ? '' : ' (paused)'),
        meta,
        [
          button('Sync now', () => run('manage.peer-sync', { node_id: p.node_id })),
          button(p.sync_secrets ? 'Disable secrets' : 'Enable secrets', () =>
            run('manage.peer-toggle', {
              node_id: p.node_id,
              sync_secrets: !p.sync_secrets,
            })
          ),
          button(p.enabled ? 'Pause' : 'Resume', () =>
            run('manage.peer-toggle', {
              node_id: p.node_id,
              enabled: !p.enabled,
            })
          ),
          remove('Remove', 'manage.peer-remove', { node_id: p.node_id }),
        ],
        p.in_sync ? 'in sync' : p.last_status || 'paired'
      );
    }
    for (const h of hooks) {
      const hMeta = [
        'sha256: ' + (h.wasm_sha256 || '').slice(0, 12),
        h.blob_present ? 'blob cached' : 'blob missing',
        h.env_keys && h.env_keys.length ? 'env: ' + h.env_keys.join(', ') : null,
      ]
        .filter(Boolean)
        .join(' · ');
      row(
        'WASM Hook · ' + h.name,
        hMeta,
        [
          button(h.enabled ? 'Disable' : 'Enable', () =>
            run('manage.peer-hook-upsert', {
              name: h.name,
              sha256: h.wasm_sha256,
              enabled: !h.enabled,
              capabilities: h.capabilities,
            })
          ),
          remove('Remove', 'manage.peer-hook-remove', { name: h.name }),
        ],
        h.enabled ? 'active' : 'disabled'
      );
    }
    for (const s of localServers) {
      const pl = placement[s.server_id] || { mode: 'everywhere', owner_node_id: null };
      row(
        'Server placement · ' + s.name + (s.is_wasm ? ' [WASM]' : ''),
        s.server_id +
          ' · mode: ' +
          pl.mode +
          (pl.owner_node_id ? ' · owner: ' + pl.owner_node_id : ''),
        [
          button('Placement', () =>
            form(
              'Placement · ' + s.server_id,
              [
                [
                  'mode',
                  'Placement mode',
                  [
                    ['Everywhere (sync & run on all peers)', 'everywhere'],
                    ['Pinned (run on owner node, proxy from peers)', 'pinned'],
                    ['Local only (never sync to peers)', 'local_only'],
                  ],
                ],
                [
                  'owner_node_id',
                  'Owner node ID (for Pinned mode)',
                  [
                    ['This node (' + (id.node_name || 'local') + ')', id.node_id || ''],
                    ...peers.map((p) => [p.name, p.node_id]),
                  ],
                ],
              ],
              (d) =>
                run('manage.peer-placement', {
                  server_id: s.server_id,
                  mode: d.mode,
                  owner_node_id: d.mode === 'pinned' ? d.owner_node_id || id.node_id : null,
                }),
              {
                mode: pl.mode || 'everywhere',
                owner_node_id: pl.owner_node_id || id.node_id || '',
              }
            )
          ),
        ],
        pl.mode
      );
    }
  } else if (page === 'Clients') {
    const bound = data.filter((c) => policy.bindings[c.id]).length;
    const customLimits = data.filter((c) => policy.clients?.[c.id]).length;
    stats({
      Clients: data.length,
      'Bound to portal': bound,
      'Custom access': customLimits,
    });
    add(
      edit(
        'Create client',
        'clients.create',
        [
          nameField,
          ['client_type', 'Type', ['custom', 'cursor', 'claude', 'vscode']],
        ],
        {},
        {},
        'Save the API key shown next. Review the client\'s grants before sharing it.',
        'primary'
      ),
      button('Connect wizard', () => connectWizard({}))
    );
    for (const c of data) {
      const id = c.id,
        limit = policy.limits[id],
        configured = policy.clients?.[id];
      const desc = [
        id,
        policy.bindings[id] ? 'portal: ' + policy.bindings[id] : null,
        limit
          ? 'limit: ' + limit.join(', ')
          : configured
            ? 'configured: ' + (configured.join(', ') || 'none')
            : 'inherited access',
      ]
        .filter(Boolean)
        .join(' · ');
      row(
        c.name,
        desc,
        [
          button('Connect', () =>
            connectWizard({
              clientName: c.name,
              endpoint: policy.bindings[id] ? 'portal' : 'unified',
              portalId: policy.bindings[id] || '',
            })
          ),
          button('Portal', () =>
            form(
              'Bind client to a portal',
              [
                [
                  'portal',
                  'Portal',
                  [['Unbound', ''], ...Object.keys(policy.portals)],
                ],
              ],
              (d) => run('manage.bind_portal', { id, portal: d.portal || null }),
              { portal: policy.bindings[id] || '' },
              'A bound client can only use the selected portal. Unbinding restores ordinary routes.'
            )
          ),
          button('Keys', async () => {
            const list = el('div', null, 'modal-list');
            const keys = await api('manage.keys', { id });
            for (const k of keys)
              row(
                k.label || k.key_prefix,
                k.key_prefix,
                [
                  remove('Revoke', 'manage.revoke', { id: k.key_id }),
                ],
                k.revoked ? 'revoked' : 'active',
                list
              );
            if (!keys.length) list.append(emptyState('No API keys issued yet.'));
            modal(
              c.name + ' keys',
              el('div', null, 'dialog-actions').appendChild(
                edit('Issue key', 'manage.issue', [['label', 'Label']], { id }, {}, '', 'primary')
              ).parentElement,
              list
            );
          }),
          button('Access', () => {
            const servers = [
              ...new Set([
                ...Object.keys(policy.servers),
                ...(limit || []),
              ]),
            ].sort();
            const picker = serverPicker(servers, limit || []),
              extra = el('input');
            extra.placeholder = 'Other server IDs, comma separated';
            extra.setAttribute('aria-label', 'Other server IDs');
            const bar = el('div', null, 'dialog-actions');
            bar.append(
              button(
                'Save limits',
                () => {
                  const selected = [
                    ...picker.querySelectorAll('input:checked'),
                  ].map((input) => input.value);
                  const others = extra.value
                    .split(',')
                    .map((id) => id.trim())
                    .filter(Boolean);
                  return run('manage.limits', {
                    id,
                    servers: [...new Set([...selected, ...others])],
                  });
                },
                'primary'
              ),
              button('Inherit permissions', () =>
                run('manage.limits', { id, servers: null })
              )
            );
            modal(
              'Server access · ' + c.name,
              el(
                'p',
                'Limits apply to every key for this client. Choose no servers to deny access, or inherit configured permissions.'
              ),
              picker,
              extra,
              bar
            );
          }),
          edit(
            'Pin space',
            'manage.lock',
            [['space_id', 'Space ID', 'text', true]],
            { id },
            { space_id: c.locked_space_id || '' },
            'Leave blank to release the pin.'
          ),
          remove('Delete', 'clients.delete', { id }),
        ],
        policy.bindings[id] ? 'portal' : ''
      );
    }
  } else if (page === 'Credentials') {
    const linkedCount = data.reduce((sum, p) => sum + (p.server_count || 0), 0);
    stats({
      Profiles: data.length,
      'Linked servers': linkedCount,
    });
    add(
      edit(
        'New profile',
        'manage.profile-create',
        [
          nameField,
          serverField,
          ['slug', 'Slug', 'text', true],
          json('values', 'Secrets', false),
        ],
        {},
        {},
        '',
        'primary'
      )
    );
    for (const c of data)
      row(
        c.name,
        [c.server_id, c.server_count + ' servers'].join(' · '),
        [
          edit('Rename', 'manage.profile-rename', [nameField], { id: c.id }, c),
          edit(
            'Rotate',
            'manage.profile-update',
            [json('values', 'Replacement secrets', false)],
            { id: c.id },
            {},
            'Replaces the profile and reconnects linked servers.'
          ),
          remove('Delete', 'manage.profile-delete', { id: c.id }),
        ]
      );
  } else if (page === 'Approvals') {
    const formatArgValue = (v) => {
      if (v === null || v === undefined) return '—';
      if (typeof v === 'string') return v;
      if (typeof v === 'number' || typeof v === 'boolean') return String(v);
      if (Array.isArray(v) && v.every((x) => x === null || typeof x !== 'object'))
        return v.join(', ');
      return JSON.stringify(v);
    };
    const approvalDetails = (pairs) => {
      const dl = el('dl', null, 'approval-kv');
      for (const [label, value] of pairs) {
        if (value === null || value === undefined || value === '') continue;
        dl.append(el('dt', label), el('dd', String(value)));
      }
      return dl;
    };
    const consents = data.consents || [],
      requests = data.requests || [],
      missed = data.missed || [],
      grants = data.grants || [];
    stats({
      'Pending sign-ins': consents.length,
      'Tool requests': requests.length,
      'Session grants': grants.length,
      'Missed requests': missed.length,
    });
    if (!consents.length && !requests.length)
      rows.append(
        emptyState(
          'Nothing waiting for approval. Keep this page open while your client sends a request. It refreshes every 5 seconds.'
        )
      );
    if (consents.length) {
      rows.append(sectionHeader('Pending client sign-ins', consents.length));
      for (const c of consents) {
        const respond = async (approve) => {
          const answer = await api('manage.consent', { id: c.id, approve });
          const link = el('a', 'Return to client');
          link.href = answer.redirect;
          link.target = '_blank';
          link.rel = 'noreferrer';
          modal('Complete client sign-in', link);
          await refresh();
        };
        row(
          c.name || c.client,
          c.redirect,
          [
            button('Review', () => {
              const bar = el('div', null, 'dialog-actions');
              bar.append(
                button('Approve', () => respond(true), 'primary'),
                button('Deny', () => respond(false), 'danger')
              );
              const raw = el('details', null, 'approval-raw');
              raw.append(
                el('summary', 'Raw JSON'),
                codeBlock('Request details', JSON.stringify(c, null, 2))
              );
              modal(
                'Client sign-in',
                el(
                  'p',
                  'Approve only a request you started. Match the client ID and callback address.'
                ),
                approvalDetails([
                  ['Client', c.name || c.client],
                  ['Client ID', c.client],
                  ['Redirect URI', c.redirect],
                  ['Scope', c.scope],
                ]),
                raw,
                bar
              );
            }),
          ],
          'pending'
        );
      }
    }
    if (requests.length) {
      rows.append(sectionHeader('Pending tool requests', requests.length));
      for (const r of requests)
        row(
          r.payload.summary,
          r.client_id + ' · Expires at ' + new Date(r.expires_at_unix_secs * 1000).toLocaleTimeString(),
          [
            button('Review', () => {
              const decide = (decision) =>
                run('manage.respond', { id: r.request_id, decision });
              const bar = el('div', null, 'dialog-actions');
              bar.append(
                button('Allow once', () => decide('allow_once'), 'primary'),
                ...(r.payload.allow_always ? [
                  button('Allow session', () => decide('always_for_this_session_and_client')),
                ] : []),
                button('Deny', () => decide('deny'), 'danger')
              );
              const secsLeft = Math.max(
                0,
                Math.round(r.expires_at_unix_secs - Date.now() / 1000)
              );
              const expiresText =
                new Date(r.expires_at_unix_secs * 1000).toLocaleTimeString() +
                (secsLeft > 0 ? ' (in ' + secsLeft + 's)' : ' (expired)');
              const items = [
                el('p', r.payload.summary, 'approval-summary'),
              ];
              if (r.payload.affects_other_clients) {
                items.push(
                  el(
                    'p',
                    'This change also affects other connected clients.',
                    'approval-warn'
                  )
                );
              }
              items.push(
                approvalDetails([
                  ['Tool', r.payload.tool_name],
                  ['Client', r.client_id],
                  ['Action', r.payload.action],
                  ['Space', r.payload.space_name || r.payload.space_id],
                  [
                    'Scope',
                    r.payload.allow_always
                      ? 'Can allow once or remember for this session'
                      : 'Allow once only',
                  ],
                  ['Expires', expiresText],
                ])
              );
              const args = r.payload.raw_args;
              if (args && typeof args === 'object' && !Array.isArray(args)) {
                const entries = Object.entries(args);
                if (entries.length) {
                  items.push(el('h3', 'Arguments', 'approval-heading'));
                  items.push(
                    approvalDetails(
                      entries.map(([k, v]) => [k, formatArgValue(v)])
                    )
                  );
                }
              } else if (args != null) {
                items.push(el('h3', 'Arguments', 'approval-heading'));
                items.push(el('p', formatArgValue(args)));
              }
              if (r.payload.diff != null) {
                items.push(el('h3', 'Changes', 'approval-heading'));
                items.push(
                  codeBlock('Diff', JSON.stringify(r.payload.diff, null, 2))
                );
              }
              const raw = el('details', null, 'approval-raw');
              raw.append(
                el('summary', 'Raw JSON'),
                codeBlock('Payload', JSON.stringify(r, null, 2))
              );
              items.push(raw, bar);
              modal('Review tool request', ...items);
            }),
          ],
          r.payload.allow_always ? 'session' : 'once'
        );
    }
    if (missed.length) {
      const missedHeader = sectionHeader('Missed requests · Last 50 since startup', missed.length);
      missedHeader.append(
        button('Clear all', () => run('manage.dismiss-missed', {}))
      );
      rows.append(missedHeader);
      for (const r of missed) {
        const ended = new Date(r.ended_at * 1000).toLocaleString();
        const shortReason = r.expired ? 'Expired' : 'Client disconnected';
        const prompt =
          'Please check whether ' + r.tool_name +
          ' already completed. If it is still needed, retry only that operation and wait for my approval.';
        row(
          r.tool_name,
          r.client_id + ' · ' + ended + ' · ' + shortReason,
          [
            button('Copy retry prompt', async () => {
              try {
                await navigator.clipboard.writeText(prompt);
                report('Copied retry prompt — paste into your client to re-send');
              } catch {
                modal(
                  'Retry ' + r.tool_name,
                  el('p', 'Paste this message into your client to re-send the request:'),
                  codeBlock('Retry prompt', prompt)
                );
              }
            }),
            button('Dismiss', () =>
              run('manage.dismiss-missed', {
                client_id: r.client_id,
                tool_name: r.tool_name,
                ended_at: r.ended_at,
              })
            ),
          ],
          r.expired ? 'expired' : 'cancelled'
        );
      }
    }
    if (grants.length) {
      rows.append(sectionHeader('Remembered session grants', grants.length));
      for (const grant of grants)
        row(grant.join(' · '), 'Saved session grant', [
          remove('Revoke', 'manage.forget', { grant }),
        ]);
    }
  } else if (page === 'Built-ins') {
    const enabledServers = data.filter((b) => b.enabled).length;
    const totalTools = data.reduce((sum, b) => sum + (b.tools?.length || 0), 0);
    stats({
      'Built-in servers': data.length,
      Enabled: enabledServers,
      Tools: totalTools,
    });
    for (const b of data) {
      const toggle = (v, tool) =>
        button(v ? 'Disable' : 'Enable', () =>
          run('manage.toggle', {
            ...sp,
            server_id: b.id,
            enabled: !v,
            tool,
          })
        );
      row(b.name, b.description, [toggle(b.enabled)], b.enabled ? 'enabled' : 'disabled');
      for (const t of b.tools) {
        const r = row(
          t.name,
          t.description,
          [toggle(t.enabled, t.name)],
          t.enabled ? 'enabled' : 'disabled'
        );
        r.classList.add('child-row');
      }
    }
  } else if (page === 'Spaces') {
    const def = data.find((s) => s.is_default);
    stats({
      Spaces: data.length,
      'Default space': def ? def.name : '—',
    });
    add(edit('New space', 'spaces.create', [nameField], {}, {}, '', 'primary'));
    for (const s of data) {
      const p = { space_id: s.id };
      row(
        s.name,
        s.id,
        [
          button('Directories', async () => {
            const list = el('div', null, 'modal-list');
            const dirs = await api('base-dirs.list', p);
            for (const d of dirs)
              row(
                d.path,
                '',
                [remove('Remove', 'base-dirs.remove', { id: d.id })],
                '',
                list
              );
            if (!dirs.length) list.append(emptyState('No base directories configured.'));
            const bar = el('div', null, 'dialog-actions');
            bar.append(
              edit(
                'Add directory',
                'base-dirs.add',
                [['path', 'Absolute path']],
                p,
                {},
                '',
                'primary'
              )
            );
            modal('Base directories · ' + s.name, bar, list);
          }),
          edit('Rename', 'manage.rename', [nameField], { id: s.id }, s),
          ...(s.is_default
            ? []
            : [
                button('Make default', () => run('spaces.set-default', p)),
                remove('Delete', 'spaces.delete', p),
              ]),
        ],
        s.is_default ? 'default' : ''
      );
    }
  } else if (page === 'Feature sets') {
    stats({
      'Feature sets': data.length,
    });
    add(edit('New feature set', 'feature-sets.create', [nameField], sp, {}, '', 'primary'));
    add(button('New automatic feature set', () => form('Include all current and future features',
      [nameField], d => run('feature-sets.create', {...sp, ...d, auto_include: true}), {},
      'Only assign this set to clients that should see every available feature in this space. Manual changes freeze membership.')));
    for (const f of data) {
      const p = { ...sp, feature_set_id: f.id };
      row(f.name, (f.auto_include ? "Automatic · " : "") + f.id, [
        button('Members', async () =>
          view('Members · ' + f.name, await api('feature-sets.get', { id: f.id }))
        ),
        edit('Add rule', 'feature-sets.add-member', [
          serverField,
          ['mode', 'Mode', ['include', 'exclude']],
          ['name', 'Name contains', 'text', true],
        ], p),
        edit('Remove member', 'feature-sets.remove-member', [['feature_id', 'Feature ID']], p),
        edit('Rename', 'feature-sets.update', [nameField], { id: f.id }, f),
        remove('Delete', 'feature-sets.delete', { id: f.id }),
      ]);
    }
  } else if (page === 'Workspaces') {
    stats({
      Bindings: data.length,
    });
    add(
      edit(
        'Bind workspace',
        'workspaces.bind',
        [
          ['path', 'Root or identifier'],
          ['binding_type', 'Type', ['path', 'id']],
          json('feature_set_ids', 'Feature set IDs', false),
        ],
        sp,
        { feature_set_ids: [] },
        '',
        'primary'
      ),
      edit('Client snippet', 'workspace.config', [
        ['path', 'Workspace path'],
        ['client', 'Client', ['cursor', 'claude-code', 'vscode', 'opencode']],
      ])
    );
    for (const w of data)
      row(w.workspace_root, w.feature_set_ids.join(', ') || 'Default feature sets', [
        remove('Unbind', 'workspaces.unbind', { id: w.id }),
      ]);
  } else if (page === 'Logs') {
    add(
      edit(
        'Retention',
        'manage.retention',
        [['days', 'Days to keep (0 keeps all)', 'number']],
        {},
        {},
        'Saving immediately deletes logs older than this limit.'
      )
    );
    for (const s of data)
      row(s.name, s.server_id, [
        button('View logs', async () =>
          logsView('Logs · ' + s.name, await api('logs.list', { ...sp, server_id: s.server_id, limit: 200 }))
        ),
        remove('Clear logs', 'manage.clear', { ...sp, server_id: s.server_id }),
      ]);
  } else if (page === 'Marketplace') {
    const items = data.connectors || [];
    const families = data.families || [];
    const connectedCount = items.reduce((n, c) => n + (c.installed_count || 0), 0);
    const officialCount = items.filter((c) => c.support_tier === 'official_mcp').length;
    stats({
      Connectors: items.length,
      'Official MCPs': officialCount,
      'Connected accounts': connectedCount,
    });
    setFilters(
      [['All', ''], ['Connected', '__connected__'], ...families.map((f) => [f.name, f.id])],
      (r, f) =>
        f === '__connected__'
          ? Number(r.dataset.connected || 0) > 0
          : r.dataset.family === f
    );
    const permOptions = [
      ['allowed', 'Allowed'],
      ['approval', 'Ask approval'],
      ['disabled', 'Disabled'],
    ];
    const scopeOptions = [
      ['personal', 'Personal'],
      ['work', 'Work'],
    ];
    const connectConnector = (c) => {
      const authType = c.auth?.type || 'none';
      const needsKey = ['api_key', 'optional_api_key', 'bearer', 'basic'].includes(authType);
      const optionalKey = authType === 'optional_api_key';
      const fields = [
        ['account_label', 'Account label (optional, e.g. Personal or Work)', 'text', true],
        ...(needsKey
          ? [
              [
                'credential',
                (c.auth?.header_name || c.auth?.env_var || 'API Key / Token') +
                  (optionalKey ? ' (optional)' : ''),
                'password',
                optionalKey,
              ],
            ]
          : []),
        ['account_scope', 'Account scope', scopeOptions],
        ['read', 'Read operations', permOptions],
        ['write', 'Write operations', permOptions],
        ['delete', 'Delete operations', permOptions],
      ];
      const hintParts = [];
      if (c.auth?.instructions) hintParts.push(c.auth.instructions);
      if (c.auth?.obtain_url) hintParts.push('Get credentials: ' + c.auth.obtain_url);
      form(
        (c.installed_count ? 'Add account · ' : 'Connect · ') + c.name,
        fields,
        async (d) => {
          await run('manage.connectors-install', {
            ...sp,
            connector_id: c.id,
            account_label: d.account_label || undefined,
            credential: d.credential || undefined,
            account_scope: d.account_scope || 'personal',
            permissions: {
              read: d.read || c.default_permissions?.read || 'allowed',
              write: d.write || c.default_permissions?.write || 'approval',
              delete: d.delete || c.default_permissions?.delete || 'disabled',
            },
          });
        },
        {
          account_scope: 'personal',
          read: c.default_permissions?.read || 'allowed',
          write: c.default_permissions?.write || 'approval',
          delete: c.default_permissions?.delete || 'disabled',
        },
        hintParts.join(' · ')
      );
    };
    const editPermissions = (c, acc) => {
      const p = acc.permissions || c.default_permissions || {};
      form(
        'Permissions · ' + acc.name,
        [
          ['account_label', 'Account label', 'text', true],
          ['account_scope', 'Account scope', scopeOptions],
          ['read', 'Read operations', permOptions],
          ['write', 'Write operations', permOptions],
          ['delete', 'Delete operations', permOptions],
        ],
        async (d) => {
          await run('manage.connectors-permissions-set', {
            server_id: acc.server_id,
            connector_id: c.id,
            account_label: d.account_label || undefined,
            account_scope: d.account_scope || 'personal',
            permissions: {
              read: d.read || 'allowed',
              write: d.write || 'approval',
              delete: d.delete || 'disabled',
            },
          });
        },
        {
          account_label: acc.account_label || '',
          account_scope: acc.account_scope || 'personal',
          read: p.read || 'allowed',
          write: p.write || 'approval',
          delete: p.delete || 'disabled',
        },
        'BeaconGW enforces these read/write/delete permissions on top of upstream OAuth scopes.'
      );
    };
    add(
      button('Import OpenAPI', () => {
        form(
          'Import OpenAPI 3.x Spec',
          [
            ['spec_url', 'OpenAPI JSON/YAML URL (or leave empty and paste spec below)', 'text', true],
            ['spec', 'OpenAPI 3.x JSON or YAML spec (optional if URL set)', 'textarea', true],
            ['base_url', 'Base URL override (optional)', 'text', true],
            ['server_id', 'Server ID (optional)', 'text', true],
            ['credential', 'Bearer token / API key (optional)', 'password', true],
            ['header_name', 'Auth header name (default: Authorization)', 'text', true],
            ['header_prefix', 'Auth header prefix (default: Bearer )', 'text', true],
          ],
          async (d) => {
            await run('manage.connectors-import-openapi', {
              ...sp,
              spec_url: d.spec_url || undefined,
              spec: d.spec || undefined,
              base_url: d.base_url || undefined,
              server_id: d.server_id || undefined,
              credential: d.credential || undefined,
              header_name: d.header_name || undefined,
              header_prefix: d.header_prefix || undefined,
            });
          },
          { header_name: 'Authorization', header_prefix: 'Bearer ' },
          'Turns any OpenAPI 3.x REST API into a first-class MCP server with zero external processes.'
        );
      })
    );
    for (const c of items) {
      const tierLabel =
        c.support_tier === 'official_mcp'
          ? 'Official MCP'
          : c.support_tier === 'api_connector'
            ? 'API Connector'
            : c.support_tier === 'local_helper'
              ? 'Local Helper'
              : 'Community';
      const accNames = (c.installed_accounts || []).map((a) => a.account_label || a.server_id);
      const subtitle =
        [
          tierLabel,
          c.provider,
          c.description,
          accNames.length ? 'Connected: ' + accNames.join(', ') : null,
        ]
          .filter(Boolean)
          .join(' · ');
      const actions = [
        button('Details', () => view(c.name, c)),
        ...(c.installed_accounts || []).map((acc) =>
          button(
            'Permissions' + (acc.account_label ? ' (' + acc.account_label + ')' : ''),
            () => editPermissions(c, acc)
          )
        ),
        button(
          c.installed_count ? 'Add account' : 'Connect',
          () => connectConnector(c),
          'primary'
        ),
      ];
      const r = row(
        c.name,
        subtitle,
        actions,
        c.installed_count ? 'installed' : ''
      );
      r.dataset.family = c.family;
      r.dataset.connected = String(c.installed_count || 0);
    }
  } else if (page === 'Catalog') {
    const installedCount = data.filter((d) => d.installed).length;
    stats({
      'Catalog entries': data.length,
      Installed: installedCount,
      Available: data.length - installedCount,
    });
    setFilters(
      [
        ['All', ''],
        ['Installed', 'installed'],
        ['Available', 'available'],
      ],
      (r, f) =>
        f === 'available' ? !r.dataset.status : r.dataset.status === f
    );
    add(
      button('Refresh catalog', async () => {
        await api('registry.list', { refresh: true });
        await refresh();
      })
    );
    for (const d of data)
      row(
        d.name,
        d.id + ' · ' + d.transport,
        [
          button('Details', () => view(d.name, d)),
          button(
            d.installed ? 'Add account' : 'Install',
            () => serverSetup(sp, d, d.installed),
            'primary'
          ),
        ],
        d.installed ? 'installed' : ''
      );
  } else if (page === 'Library') {
    stats({
      'Saved definitions': data.length,
    });
    const save = (d) =>
      edit(
        d ? 'Edit' : 'Save definition',
        'library.save',
        [json('definition', 'Server definition', false)],
        {},
        d ? { definition: d } : {},
        '',
        d ? '' : 'primary'
      );
    add(save());
    for (const d of data)
      row(d.name, d.id, [
        save(d),
        remove('Delete', 'library.delete', { server_id: d.id }),
      ]);
  } else if (page === 'Configuration') {
    row(
      'Gateway port',
      'Active port ' + data.active_port + ' · Changes apply after restart',
      [
        edit('Change port', 'port.set', [['port', 'Port', 'number']]),
        button('Reset', () => run('port.clear')),
      ],
      String(data.active_port)
    );
    row(
      'Server configuration',
      'Import an mcpServers JSON file from the daemon host or paste JSON directly',
      [
        edit('Validate file', 'config.validate', [['file', 'Absolute path']]),
        button('Paste JSON', () =>
          form(
            'Preview configuration',
            [json('document', 'Configuration with mcpServers', false)],
            async (d) => {
              const preview = await api('manage.import', { ...sp, ...d, dry_run: true });
              const bar = el('div', null, 'dialog-actions');
              bar.append(
                button(
                  'Apply import',
                  () => run('manage.import', { ...sp, ...d, dry_run: false }),
                  'primary'
                )
              );
              modal(
                'Confirm replacement',
                el(
                  'p',
                  'Review commands, environment names and removals. Only apply a configuration you trust.'
                ),
                codeBlock('Preview diff', JSON.stringify(preview, null, 2)),
                bar
              );
            }
          )
        ),
        button('Import', () =>
          form('Preview import', [['file', 'Absolute path']], async (d) => {
            const preview = await api('config.import', { ...sp, ...d, dry_run: true });
            const bar = el('div', null, 'dialog-actions');
            bar.append(
              button(
                'Apply import',
                () => run('config.import', { ...sp, ...d, dry_run: false }),
                'primary'
              )
            );
            modal(
              'Confirm changes',
              codeBlock('Preview diff', JSON.stringify(preview, null, 2)),
              bar
            );
          })
        ),
        button('Export', () => run('config.export-space', sp, true)),
      ]
    );
    row('Access policy', 'Effective access also depends on feature sets.', [
      button('Inspect', () => view('Policy', policy)),
    ]);
  } else if (page === 'Diagnostics') {
    const checks = data.checks || [];
    const okCount = checks.filter((c) => ['ok', 'pass', 'passed'].includes(c.status)).length;
    const issueCount = checks.length - okCount;
    stats({
      'Total checks': checks.length,
      Healthy: okCount,
      Issues: issueCount,
    });
    setFilters(
      [
        ['All', ''],
        ['Healthy', 'ok'],
        ['Issues', 'issue'],
      ],
      (r, f) => {
        const isOk = ['ok', 'pass', 'passed'].includes(r.dataset.status);
        return f === 'ok' ? isOk : !isOk;
      }
    );
    for (const c of checks)
      row(c.id, c.message + (c.hint ? ' · ' + c.hint : ''), [], c.status);
  }

  if (!rows.children.length)
    rows.append(
      emptyState(
        page === 'Servers'
          ? 'Add an HTTP or stdio server to this space.'
          : 'No entries yet.'
      )
    );
  filter();
}

const review = button('Review approvals', () => openPage('Approvals'), 'primary');
review.hidden = true;
$('#refresh').before(review);

function showPending(count) {
  setNavBadge('Approvals', count, 'warn');
  review.hidden = !count || page === 'Approvals';
  review.textContent = 'Review approvals (' + count + ')';
}

async function updatePending(ticket) {
  const count = await api('manage.pending-count');
  if (token && ticket === epoch) showPending(count);
}

async function refresh() {
  const ticket = ++epoch;
  if (page !== 'Approvals') updatePending(ticket).catch(report);
  const refreshBtn = $('#refresh');
  refreshBtn?.classList.add('loading');
  try {
    const [status, spaces] = await Promise.all([
      api('status'),
      api('spaces.list'),
    ]);
    if (ticket !== epoch) return;
    $('#health').textContent = status.gateway_url;
    $('#version').textContent = 'v' + status.version;
    if (!spaces.some((s) => s.id === space))
      space = (spaces.find((s) => s.is_default) || spaces[0])?.id;
    $('#space').replaceChildren(
      ...spaces.map((s) => new Option(s.name, s.id, false, s.id === space))
    );
    if (page === 'Stats') {
      const data = await api('stats');
      if (ticket === epoch) {
        search.hidden = false;
        usage(data.events, data.code_usage);
      }
      return;
    }
    await render(ticket);
  } finally {
    refreshBtn?.classList.remove('loading');
  }
}

navigation(groups);
$('#space').onchange = (e) => {
  space = e.target.value;
  openPage(page).catch(report);
};
$('#refresh').onclick = () => {
  snapshot = '';
  refresh().catch(report);
};
function connectWizard(opts = {}) {
  const baseUrl = ($('#health')?.textContent || 'http://127.0.0.1:45818').replace(/\/$/, '');
  const state = {
    format: opts.format || 'json',
    transport: opts.transport || 'http',
    endpoint: opts.endpoint || 'unified',
    portalId: opts.portalId || Object.keys(currentPolicy.portals || {})[0] || 'default',
    serverId: opts.serverId || Object.keys(currentPolicy.servers || {})[0] || 'my-server',
    name: opts.clientName || 'beacongw',
  };
  const wrap = el('div', null, 'modal-list');
  const out = el('div');
  const mkSel = (labelText, key, options) => {
    const l = el('label', labelText);
    const s = el('select');
    for (const [t, v] of options) s.append(new Option(t, v, false, state[key] === v));
    s.onchange = () => {
      state[key] = s.value;
      update();
    };
    l.append(s);
    return l;
  };
  const mkIn = (labelText, key) => {
    const l = el('label', labelText);
    const i = el('input');
    i.value = state[key];
    i.oninput = () => {
      state[key] = i.value.trim();
      update();
    };
    l.append(i);
    return l;
  };
  const portalIn = mkIn('Portal ID', 'portalId');
  const serverIn = mkIn('Server ID', 'serverId');
  wrap.append(
    mkSel('Client format', 'format', [
      ['Claude Desktop / Cursor / VS Code (JSON)', 'json'],
      ['Codex (TOML)', 'toml'],
      ['Claude Code CLI', 'cli'],
      ['Direct Streamable HTTP', 'http'],
    ]),
    mkSel('Transport', 'transport', [
      ['Streamable HTTP (direct)', 'http'],
      ['beacongw bridge (stdio)', 'bridge'],
    ]),
    mkSel('Downstream endpoint', 'endpoint', [
      ['Unified (/mcp — lazy all-servers)', 'unified'],
      ['Portal (/portals/<id>/mcp)', 'portal'],
      ['Single Server (/servers/<id>/mcp)', 'server'],
    ]),
    portalIn,
    serverIn
  );
  function update() {
    portalIn.hidden = state.endpoint !== 'portal';
    serverIn.hidden = state.endpoint !== 'server';
    const path =
      state.endpoint === 'unified'
        ? '/mcp'
        : state.endpoint === 'portal'
          ? '/portals/' + (state.portalId || 'default') + '/mcp'
          : '/servers/' + (state.serverId || 'server') + '/mcp';
    const url = baseUrl + path;
    const bridgeArgs =
      state.endpoint === 'unified'
        ? ['bridge', '--unified', '--key-file', '/path/to/client.key']
        : state.endpoint === 'portal'
          ? ['bridge', '--portal', state.portalId || 'default', '--key-file', '/path/to/client.key']
          : ['bridge', state.serverId || 'server', '--key-file', '/path/to/client.key'];
    const keyName =
      state.endpoint === 'unified'
        ? 'beacongw'
        : state.endpoint === 'portal'
          ? 'beacongw-' + (state.portalId || 'portal')
          : state.serverId || 'beacongw';
    let snippet = '';
    if (state.format === 'http') {
      snippet = `URL: ${url}\nHeader: Authorization: Bearer <CLIENT_API_KEY>`;
    } else if (state.format === 'cli') {
      snippet =
        state.transport === 'bridge'
          ? `claude mcp add ${keyName} -- beacongw ${bridgeArgs.join(' ')}`
          : `claude mcp add --transport http ${keyName} ${url} --header "Authorization: Bearer <CLIENT_API_KEY>"`;
    } else if (state.format === 'toml') {
      snippet =
        state.transport === 'bridge'
          ? `[mcp_servers.${keyName}]\ncommand = "beacongw"\nargs = ${JSON.stringify(bridgeArgs)}\nenabled = true`
          : `[mcp_servers.${keyName}]\nurl = "${url}"\nbearer_token_env_var = "BEACONGW_API_KEY"\nenabled = true`;
    } else {
      const entry =
        state.transport === 'bridge'
          ? { command: 'beacongw', args: bridgeArgs }
          : { url, headers: { Authorization: 'Bearer <CLIENT_API_KEY>' } };
      snippet = JSON.stringify({ mcpServers: { [keyName]: entry } }, null, 2);
    }
    out.replaceChildren(codeBlock('Copy-paste configuration', snippet));
  }
  update();
  modal('Connect client · ' + state.name, wrap, out);
}

setInterval(() => {
  if (
    token &&
    !dialog.open &&
    !document.hidden &&
    ['Servers', 'Peers', 'Approvals'].includes(page)
  )
    refresh().catch(report);
  else if (token && !dialog.open && !document.hidden) updatePending(epoch).catch(report);
}, 5000);
