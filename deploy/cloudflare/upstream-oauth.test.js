import assert from 'node:assert/strict';
import test from 'node:test';
import {
  buildAuthorizeUrl,
  discoverOAuthMetadata,
  exchangeCodeForToken,
  generatePkce,
  refreshAccessToken,
  registerDynamicClient,
} from './upstream-oauth.js';

test('generatePkce produces S256 verifier and matching challenge', async () => {
  const pkce = await generatePkce();
  assert.equal(pkce.method, 'S256');
  assert.match(pkce.verifier, /^[A-Za-z0-9_-]{43}$/);
  assert.match(pkce.challenge, /^[A-Za-z0-9_-]{43}$/);
  assert.notEqual(pkce.verifier, pkce.challenge);
});

test('discoverOAuthMetadata resolves RFC 9728 + RFC 8414 endpoints', async () => {
  const calls = [];
  const fakeFetch = async (url) => {
    calls.push(url);
    if (url === 'https://mcp.example.com/.well-known/oauth-protected-resource/v1/mcp') {
      return Response.json({
        authorization_servers: ['https://auth.example.com'],
        scopes_supported: ['mcp:read'],
      });
    }
    if (url === 'https://auth.example.com/.well-known/oauth-authorization-server') {
      return Response.json({
        issuer: 'https://auth.example.com',
        authorization_endpoint: 'https://auth.example.com/authorize',
        token_endpoint: 'https://auth.example.com/token',
        registration_endpoint: 'https://auth.example.com/register',
      });
    }
    return new Response('', { status: 404 });
  };
  const meta = await discoverOAuthMetadata('https://mcp.example.com/v1/mcp', fakeFetch);
  assert.equal(meta.authorization_endpoint, 'https://auth.example.com/authorize');
  assert.equal(meta.token_endpoint, 'https://auth.example.com/token');
  assert.equal(meta.registration_endpoint, 'https://auth.example.com/register');
  assert.deepEqual(meta.scopes_supported, ['mcp:read']);
});

test('registerDynamicClient, buildAuthorizeUrl, exchangeCodeForToken, and refreshAccessToken', async () => {
  const reg = await registerDynamicClient(
    'https://auth.example.com/register',
    { clientName: 'Test', redirectUri: 'https://gw.example.com/oauth2redirect' },
    async (url, init) => {
      assert.equal(url, 'https://auth.example.com/register');
      const body = JSON.parse(init.body);
      assert.deepEqual(body.redirect_uris, ['https://gw.example.com/oauth2redirect']);
      return Response.json({ client_id: 'cid_123' });
    }
  );
  assert.equal(reg.client_id, 'cid_123');

  const authUrl = new URL(
    buildAuthorizeUrl({
      authorizationEndpoint: 'https://auth.example.com/authorize',
      clientId: 'cid_123',
      redirectUri: 'https://gw.example.com/oauth2redirect',
      scope: 'mcp',
      state: 'st_1',
      codeChallenge: 'ch_1',
      resource: 'https://mcp.example.com/mcp',
    })
  );
  assert.equal(authUrl.searchParams.get('code_challenge_method'), 'S256');
  assert.equal(authUrl.searchParams.get('client_id'), 'cid_123');
  assert.equal(authUrl.searchParams.get('state'), 'st_1');

  const tokens = await exchangeCodeForToken(
    {
      tokenEndpoint: 'https://auth.example.com/token',
      code: 'code_abc',
      redirectUri: 'https://gw.example.com/oauth2redirect',
      clientId: 'cid_123',
      codeVerifier: 'ver_1',
    },
    async (_url, init) => {
      const form = new URLSearchParams(init.body);
      assert.equal(form.get('grant_type'), 'authorization_code');
      assert.equal(form.get('code'), 'code_abc');
      return Response.json({
        access_token: 'tok_1',
        refresh_token: 'ref_1',
        expires_in: 3600,
      });
    }
  );
  assert.equal(tokens.access_token, 'tok_1');
  assert.equal(tokens.refresh_token, 'ref_1');
  assert.ok(tokens.expires_at > Date.now());

  const refreshed = await refreshAccessToken(
    {
      tokenEndpoint: 'https://auth.example.com/token',
      refreshToken: 'ref_1',
      clientId: 'cid_123',
    },
    async (_url, init) => {
      const form = new URLSearchParams(init.body);
      assert.equal(form.get('grant_type'), 'refresh_token');
      assert.equal(form.get('refresh_token'), 'ref_1');
      return Response.json({ access_token: 'tok_2', expires_in: 3600 });
    }
  );
  assert.equal(refreshed.access_token, 'tok_2');
  assert.equal(refreshed.refresh_token, 'ref_1');
});

test('discoverOAuthMetadata rejects non-HTTPS OAuth endpoints', async () => {
  const fakeFetch = async (url) => {
    if (url === 'https://mcp.example.com/.well-known/oauth-authorization-server') {
      return Response.json({
        issuer: 'https://auth.example.com',
        authorization_endpoint: 'http://auth.example.com/authorize',
        token_endpoint: 'https://auth.example.com/token',
      });
    }
    return new Response('', { status: 404 });
  };
  await assert.rejects(
    () => discoverOAuthMetadata('https://mcp.example.com/v1/mcp', fakeFetch),
    /must use HTTPS/
  );
});
