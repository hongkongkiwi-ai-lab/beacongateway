let consoleMode;
async function sessionRequest(op, body = {}, auth = token) {
  const headers = { 'Content-Type': 'application/json' };
  if (auth && auth !== 'cloudflare') headers.Authorization = 'Bearer ' + auth;
  const response = await fetch('/console/session/' + op, {
    method: 'POST',
    headers,
    body: JSON.stringify(body),
    redirect: 'error',
  });
  if (!response.ok) throw Error('Sign-in failed. Check your credentials and console access.');
  return response.json();
}

async function browserKey(action, value) {
  const db = await new Promise((resolve, reject) => {
    const request = indexedDB.open('beacongw-console', 1);
    request.onupgradeneeded = () => request.result.createObjectStore('keys');
    request.onerror = () => reject(request.error);
    request.onsuccess = () => resolve(request.result);
  });
  try {
    return await new Promise((resolve, reject) => {
      const tx = db.transaction('keys', action === 'get' ? 'readonly' : 'readwrite');
      const keys = tx.objectStore('keys');
      const request = action === 'put' ? keys.put(value, 'browser') : keys[action]('browser');
      tx.oncomplete = () => resolve(request.result);
      tx.onabort = () => reject(tx.error);
    });
  } finally {
    db.close();
  }
}

function base64url(bytes) {
  return btoa(String.fromCharCode(...new Uint8Array(bytes)))
    .replaceAll('+', '-')
    .replaceAll('/', '_')
    .replace(/=+$/, '');
}

async function resumeBrowser() {
  const saved = await browserKey('get');
  if (!saved) return;
  const { challenge } = await sessionRequest('resume-start', { id: saved.id });
  const signature = await crypto.subtle.sign(
    { name: 'ECDSA', hash: 'SHA-256' },
    saved.key,
    new TextEncoder().encode(challenge)
  );
  return sessionRequest('resume-finish', { challenge, signature: base64url(signature) });
}

async function localLogin(password) {
  if (!$('#remember').checked) return sessionRequest('login', {}, password);
  const pair = await crypto.subtle.generateKey({ name: 'ECDSA', namedCurve: 'P-256' }, false, [
    'sign',
    'verify',
  ]);
  const publicKey = base64url(await crypto.subtle.exportKey('raw', pair.publicKey));
  const login = await sessionRequest(
    'login',
    { publicKey, name: $('#browserName').value || 'Browser' },
    password
  );
  try {
    await browserKey('put', { id: login.id, key: pair.privateKey });
  } catch (error) {
    await sessionRequest('logout', {}, login.session);
    throw error;
  }
  return login;
}

async function passkey(register, password, name) {
  const op = register ? 'register' : 'passkey';
  const { challenge, options } = await sessionRequest(op + '-start', { name }, password);
  const publicKey = register
    ? PublicKeyCredential.parseCreationOptionsFromJSON(options)
    : PublicKeyCredential.parseRequestOptionsFromJSON(options);
  const result = await navigator.credentials[register ? 'create' : 'get']({ publicKey });
  return sessionRequest(op + '-finish', { challenge, credential: result.toJSON() }, password);
}

async function manageDevices() {
  const devices = await sessionRequest('list');
  const list = el('div', null, 'modal-list');
  for (const d of devices) {
    const label = (d.passkey ? 'Passkey' : 'Browser') + (d.current ? ' · This sign-in' : '');
    const expiry = d.expires ? ' · Expires ' + new Date(d.expires * 1000).toLocaleDateString() : '';
    row(
      d.name,
      label + ' · ' + d.origin + expiry,
      [
        button('Revoke', () =>
          modal(
            'Revoke ' + d.name + '?',
            el('p', 'This ends active sessions for this device and removes its sign-in key.'),
            button(
              'Revoke access',
              async () => {
                await sessionRequest('revoke', { id: d.id });
                if (!d.current) return manageDevices();
                logout();
                if (!d.passkey) await browserKey('delete');
              },
              'danger'
            ),
            button('Cancel', manageDevices)
          )
        ),
      ],
      '',
      list
    );
  }
  if (!devices.length) list.append(emptyState('No trusted browsers or passkeys yet.'));
  if (consoleMode.passkeys && supportsPasskeys()) {
    list.append(
      button(
        'Add passkey',
        () =>
          form(
            'Add passkey',
            [
              ['name', 'Passkey name'],
              ['password', 'Administrator token', 'password'],
            ],
            async ({ name, password }) => {
              await passkey(true, password, name);
              await manageDevices();
            },
            {},
            'Confirm your administrator token to register a new passkey.'
          ),
        'primary'
      )
    );
  } else if (consoleMode.alias && location.origin !== consoleMode.alias) {
    const link = el('a', 'Open localhost to set up a passkey');
    link.href = consoleMode.alias;
    list.append(link);
  }
  modal('Trusted browsers and passkeys', list);
}
function supportsPasskeys() {
  return (
    !!window.PublicKeyCredential?.parseCreationOptionsFromJSON &&
    !!window.PublicKeyCredential?.parseRequestOptionsFromJSON &&
    !!window.PublicKeyCredential?.prototype.toJSON
  );
}

async function enterConsole(login) {
  token = login.session;
  snapshot = '';
  $('#login').hidden = true;
  $('#shell').hidden = false;
  $('#token').value = '';
  $('#remember').checked = false;
  $('#browserName').hidden = true;
  $('#browserName').value = '';
  $('#error').textContent = '';
  const target = location.pathname.match(/^\/auth\/([^/]+)$/);
  space = new URLSearchParams(location.search).get('space') || '';
  await openPage('Servers');
  if (target) {
    const server_id = decodeURIComponent(target[1]);
    modal(
      'Authorize ' + server_id,
      el('p', 'Start sign-in for the selected server?'),
      button('Continue', () => signInServer({ space_id: space, server_id }), 'primary')
    );
  }
}

function loginError(error) {
  if ($('#login').hidden) report(error);
  else $('#error').textContent = error.message;
}

async function initLogin() {
  consoleMode = await sessionRequest('info');
  const local = consoleMode.mode === 'local';
  $('#localLogin').hidden = !local;
  $('#token').disabled = !local;
  $('#devices').hidden = !local || !consoleMode.remember;
  $('#rememberLabel').hidden = !consoleMode.remember;
  $('#usePasskey').hidden = !consoleMode.passkeys || !supportsPasskeys();
  if (consoleMode.mode === 'cloudflare') return enterConsole({ session: 'cloudflare' });
  if (consoleMode.mode === 'oidc') {
    $('#providerLogin').hidden = false;
    if (consoleMode.google) $('#providerLogin').textContent = 'Sign in with Google';
    if (location.pathname !== '/console/callback') return;
    const query = new URLSearchParams(location.search);
    const binding = sessionStorage.getItem('console-sign-in');
    sessionStorage.removeItem('console-sign-in');
    history.replaceState(null, '', '/');
    if (!binding || !query.get('code')) throw Error('Sign-in cancelled or expired. Try again.');
    return enterConsole(
      await sessionRequest('oidc-finish', {
        binding,
        state: query.get('state'),
        code: query.get('code'),
      })
    );
  }
  if (consoleMode.remember) {
    let login;
    try {
      login = await resumeBrowser();
    } catch {
      $('#error').textContent = 'Could not restore this browser. Sign in again to continue.';
    }
    if (login) await enterConsole(login);
  }
}

$('#remember').onchange = () => {
  $('#browserName').hidden = !$('#remember').checked;
};
$('#devices').onclick = () => manageDevices().catch(report);
$('#providerLogin').onclick = async () => {
  try {
    const start = await sessionRequest('oidc-start');
    sessionStorage.setItem('console-sign-in', start.binding);
    location.assign(start.url);
  } catch (error) {
    loginError(error);
  }
};
$('#usePasskey').onclick = () => passkey(false).then(enterConsole).catch(loginError);
$('#signin').onsubmit = async (event) => {
  event.preventDefault();
  if (consoleMode?.mode !== 'local') return;
  const submit = $('#localLogin button.primary');
  submit.disabled = true;
  try {
    await enterConsole(await localLogin($('#token').value.trim()));
  } catch (error) {
    loginError(error);
  } finally {
    submit.disabled = false;
  }
};
$('#logout').onclick = async () => {
  if (consoleMode.mode === 'cloudflare') {
    logout();
    location.assign('/cdn-cgi/access/logout');
    return;
  }
  try {
    await sessionRequest('logout');
    logout();
    if (consoleMode.remember) await browserKey('delete');
  } catch (error) {
    loginError(error);
  }
};
initLogin().catch(loginError);
