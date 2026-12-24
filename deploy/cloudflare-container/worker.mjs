import { Container } from '@cloudflare/containers';

const GATEWAY_PORT = 45818;
const ADMIN_PORT = 45820;

const CONSOLE_PATHS = new Set(['/', '/app.js', '/app.css', '/callback.js', '/oauth2redirect']);

function isConsolePath(pathname) {
  return CONSOLE_PATHS.has(pathname) || pathname.startsWith('/api/') || pathname.startsWith('/auth/');
}

function containerEnv(env) {
  const vars = {
    BEACONGW_DATA_DIR: '/data',
    BEACONGW_HOST: '0.0.0.0',
    BEACONGW_PORT: String(GATEWAY_PORT),
    BEACONGW_ADMIN_HOST: '0.0.0.0',
    BEACONGW_ADMIN_PORT: String(ADMIN_PORT),
    BEACONGW_KEY_PROVIDER: 'file',
    BEACONGW_CLOUD_MODE: '1',
    BEACONGW_WEB_CALLBACK: '1',
    RUST_LOG: env.RUST_LOG || 'info',
  };
  for (const key of [
    'BEACONGW_PUBLIC_BASE_URL',
    'BEACONGW_ADMIN_ORIGIN',
    'BEACONGW_ADMIN_TOKEN',
    'BEACONGW_ALLOW_STDIO',
    'BEACONGW_SPACE_CONFIG_B64',
    'BEACONGW_GATEWAY_TOML_B64',
  ]) {
    if (env[key]) vars[key] = env[key];
  }
  return vars;
}

export class BeaconGwContainer extends Container {
  defaultPort = GATEWAY_PORT;
  requiredPorts = [GATEWAY_PORT];
  pingEndpoint = 'localhost/health';
  sleepAfter = '10m';
  enableInternet = true;
  envVars = containerEnv(this.env);

  async fetch(request) {
    const { pathname } = new URL(request.url);
    const consoleRoute = isConsolePath(pathname);
    if (consoleRoute && !this.env.BEACONGW_ADMIN_TOKEN) {
      return new Response('Admin console disabled', { status: 404 });
    }
    const targetPort = consoleRoute ? ADMIN_PORT : GATEWAY_PORT;
    const ports = consoleRoute ? [GATEWAY_PORT, ADMIN_PORT] : [GATEWAY_PORT];
    await this.startAndWaitForPorts(ports, {
      instanceGetTimeoutMS: 30000,
      portReadyTimeoutMS: 60000,
    });
    return this.containerFetch(request, targetPort);
  }
}

export default {
  fetch(request, env) {
    const id = env.BEACONGW.idFromName('primary');
    return env.BEACONGW.get(id).fetch(request);
  },
};
