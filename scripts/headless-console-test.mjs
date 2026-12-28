// Run with node scripts/headless-console-test.mjs after pnpm install.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { JSDOM } from "jsdom";

const asset = (name) =>
  readFileSync(
    new URL("../apps/daemon/src/web/" + name, import.meta.url),
    "utf8",
  );
const { window: w } = new JSDOM(asset("index.html"), {
  url: "http://localhost:45820/",
  runScripts: "outside-only",
});
const find = (selector) => w.document.querySelector(selector);
const dialog = find("dialog");
dialog.showModal = () => {
  dialog.open = true;
};
dialog.close = () => {
  dialog.open = false;
  dialog.dispatchEvent(new w.Event("close"));
};
let template = { fields: [] },
  created,
  enabled,
  authenticated;

let tags = ["books"], comparing = false, savedPortal;
let status = "authenticating",
  submitted,
  response,
  allowSession = true,
  clients = null,
  audible,
  extra = [],
  account,
  checks = 0;
const target = { server_id: "demo", space_id: "test-space" };
const redirect = w.location.origin + "/oauth2redirect";
const auth = {
  ...target,
  authorization_url:
    "https://provider.test/auth?" +
    new URLSearchParams({ redirect_uri: redirect, state: "abc" }),
};
w.fetch = async (path, opts) => {
  const p = JSON.parse(opts.body);
  const routes = {
    "servers.authenticate": { ...auth, ...p },
    "servers.auth-status": { status },
    "servers.callback": { accepted: true },
    "servers.list": [{ ...target, id: "one", name: "Demo", status, enabled: true }, ...extra],
    "manage.audible-start": { id: "flow", url: "https://www.amazon.com/ap/signin" },
    "manage.audible-finish": {},
    "manage.audible-cancel": {},
    "manage.pending-count": 1,
    "manage.server-index": {
      two: { capabilities: ["book search"], missing_inputs: ["API_KEY"] },
      one: { capabilities: comparing ? ["book search"] : [], tags, tools: ["search_books"], transport: "http", source: "registry",
        created: "2026-01-01", updated: "2026-02-01" },
    },
    "manage.tags": { saved: true },
    "manage.auto-tags": { changed: 1 },
    "manage.approvals": {
      requests: [{
        request_id: "request-1",
        client_id: "client-1",
        payload: { summary: "Read history", allow_always: allowSession },
      }],
    },
    "manage.respond": {},
    "manage.rename-account": {},
    "manage.add-alias": {},
    "manage.account-template": template,
    "servers.create": { ...target, server_id: "audible" },
    "servers.add": { ...target, server_id: "music" },
    "servers.enable": p.server_id === "audible--work"
      ? { ...p, status: "connected", audible_login: true }
      : { ...p, status: "auth_required" },
    "registry.list": [
      { id: "demo", name: "Demo", transport: "http" },
      { id: "music", name: "Music", transport: "stdio", installed: true },
    ],
    "manage.account": { ...target, server_id: p.server_id + "--" + p.name?.toLowerCase() },
    status: { gateway_url: "loopback", version: "test" },
    "spaces.list": [{ id: target.space_id, name: "test", is_default: true }],
    "clients.list": [{ id: "mcp_test", name: "Test client" }],
    "manage.portal": {},
    policy: { portals: { unified: {space_id: target.space_id, servers: ["*"], mode: "compact", automatic: ["demo_read"]} }, servers: { demo: target.space_id }, managed: [], clients, bindings: {}, limits: {} },
    stats: {
      events: [
        {
          actor: "Test client",
          credential: "Test client",
          server: "demo",
          at: Date.now(),
          outcome: "ok",
          action: "Tool call",
        },
      ],
    },
    ping: {},
  };
  const method = path.slice(5);
  assert.ok(method in routes, method);
  if (method === "servers.create" || method === "servers.add") created = p;
  if (method === "manage.portal") savedPortal = p.portal;
  if (method === "servers.enable") enabled = p;
  if (method === "servers.authenticate") authenticated = p;
  if (method === "servers.auth-status") {
    checks++;
    assert.deepEqual(p, authenticated);
  }
  if (method.startsWith("manage.audible-")) audible = { method, ...p };
  if (method === "manage.tags") {
    assert.equal(p.id, "one");
    assert.equal(p.space_id, target.space_id);
    tags = p.tags;
  }
  if (method === "manage.auto-tags") tags = [...tags, "research"];
  if (method === "manage.respond") response = p;
  if (method === "servers.callback") submitted = p;
  if (
    ["manage.account", "manage.rename-account", "manage.add-alias"].includes(
      method,
    )
  )
    account = p;
  return { ok: true, status: 200, json: async () => routes[method] };
};
w.eval([asset("common.js"), asset("library.js"), asset("app.js")].join("\n") + "\nwindow.start=signInServer;");
const settle = () => new Promise((resolve) => setTimeout(resolve, 10));
try {
  find("#token").value = "test";
  await find("#signin").onsubmit(new w.Event("submit"));
  const click = async (text) => {
    const node = [...w.document.querySelectorAll("button")].find(
      (b) => b.textContent === text,
    );
    assert.ok(node, text);
    await node.onclick();
  };
  assert.match(find("#rows").textContent, /Demo · Default/);
  await click("Edit tags");
  find('input[aria-label="Tags"]').value = "books, history";
  await click("Save tags");
  await click("Auto-tag servers");
  assert.match(find("#rows").textContent, /history/);
  assert.match(find("#rows").textContent, /research/);
  find("#search").value = "tag:history tool:search";
  find("#search").oninput();
  assert.equal(find("#rows .row").hidden, false);
  find("#search").value = "tag:unknown";
  find("#search").oninput();
  assert.equal(find("#rows .row").hidden, true);
  await click("Reset");
  assert.equal(find("#rows .row").hidden, false);
  comparing = true;
  extra = [{...target, id: "two", server_id: "other", name: "Other", enabled: true, status: "connected"}];
  await click("Servers");
  await click("Supply credentials");
  assert.equal(find('#detail input').type, "password");
  dialog.close();
  await click("Compare providers");
  await click("unified · book search · Automatic");
  find("#detail select").value = "other";
  await find("#detail form").onsubmit(new w.Event("submit"));
  assert.deepEqual(savedPortal.preferred_providers, {"book search": "other"});
  assert.deepEqual(savedPortal.automatic, ["demo_read"]);
  extra = [];
  comparing = false;
  await click("Clients");
  assert.match(find("#rows").textContent, /mcp_test · inherited access/);
  clients = { mcp_test: ["demo"] };
  await click("Clients");
  assert.match(find("#rows").textContent, /mcp_test · configured: demo/);
  await click("Review approvals (1)");
  for (const [label, decision] of [
    ["Allow once", "allow_once"],
    ["Allow session", "always_for_this_session_and_client"],
    ["Deny", "deny"],
  ]) {
    await click("Review");
    await click(label);
    assert.deepEqual(response, { id: "request-1", decision });
  }
  allowSession = false;
  await find("#refresh").onclick();
  await settle();
  await click("Review");
  assert.doesNotMatch(find("#detail").textContent, /Allow session/);
  dialog.close();
  extra = [
    { server_id: "audible", name: "Audible", status: "connected", enabled: true,
      audible_login: true, recovery: { code: "AUTH_REQUIRED", tool: "history", action: "Sign in" } },
    { server_id: "carousell", name: "Carousell", status: "connected", enabled: true,
      recovery: { code: "CONFIG_REQUIRED", tool: "carousell_search_items", action: "Configure endpoints" } },
  ];
  await click("Servers");
  await click("Needs sign-in");
  const visibleServers = [...w.document.querySelectorAll("#rows .row")].filter((row) => !row.hidden);
  assert.deepEqual(visibleServers.map((row) => row.server.server_id), ["audible"]);
  await click("Reset");
  await click("Setup help");
  assert.match(find("#detail").textContent, /search_app_listings/);
  dialog.close();
  await click("Sign in to Audible");
  await click("Start sign-in");
  assert.equal(audible.locale, "us");
  assert.equal(find("#detail a").hostname, "www.amazon.com");
  dialog.close();
  assert.equal(audible.method, "manage.audible-cancel");
  await click("Sign in to Audible");
  await click("Start sign-in");
  const secret = find("#detail input");
  secret.value = "mock-redirect";
  await click("Complete sign-in");
  assert.equal(audible.method, "manage.audible-finish");
  assert.equal(audible.id, "flow");
  assert.equal(secret.value, "");
  template = { fields: [], stdio: true };
  const row = [...w.document.querySelectorAll("#rows .row")].find(
    (item) => item.server.server_id === "audible"
  );
  await [...row.querySelectorAll("button")].find((b) => b.textContent === "Add account").onclick();
  find("[name=account_name]").value = "Work";
  await find("dialog form").onsubmit(new w.Event("submit"));
  assert.match(find("#detail").textContent, /audible--work/);
  await click("Start sign-in");
  assert.equal(audible.server_id, "audible--work");
  dialog.close();
  template = { fields: [] };
  extra = [];
  await click("Stats");
  assert.match(find("#rows").textContent, /Test client/);
  assert.equal(w.document.querySelectorAll(".bars button").length, 24);
  await click("Details");
  assert.match(find("#detail").textContent, /Tool call/);
  dialog.close();
  await click("Servers");
  assert.equal(find(".scope-note"), null);
  await click("Add server");
  const field = (key) => find("dialog [name=" + key + "]");
  const submit = () => find("dialog form").onsubmit(new w.Event("submit"));
  assert.equal(field("account_name").required, false);
  assert.ok(field("command").disabled);
  field("server_id").value = "audible";
  field("url").value = "https://audible.example/mcp";
  await click("Add header");
  find('[aria-label="header name"]').value = "Authorization";
  find('[aria-label="header value"]').value = "test-value";
  await submit();
  assert.deepEqual(created, {
    space_id: target.space_id,
    server_id: "audible",
    enable: false,
    url: "https://audible.example/mcp",
    headers: { Authorization: "test-value" },
    inputs: {},
  });
  assert.deepEqual(enabled, { ...target, server_id: "audible" });
  assert.deepEqual(authenticated, enabled);
  dialog.close();
  await click("Add server");
  field("server_id").value = "local";
  field("url").value = "https://unused.example";
  field("transport").value = "stdio";
  field("transport").onchange();
  assert.ok(field("url").disabled);
  field("command").value = "helper";
  await click("Add argument");
  find('[aria-label="argument value"]').value = "two words";
  field("start").value = "disabled";
  await submit();
  assert.deepEqual(created.args, ["two words"]);
  assert.equal(created.url, undefined);
  assert.equal(created.command, "helper");
  assert.ok(!dialog.open);
  for (const [action, field, value] of [
    ["Rename account", "name", "Work"],
    ["Add alias", "alias", "mailbox"],
  ]) {
    await click("Manage");
    await click("Account name and aliases");
    await click(action);
    find("[name=" + field + "]").value = value;
    await find("dialog form").onsubmit(new w.Event("submit"));
    assert.equal(account[field], value);
  }
  await click("Add account");
  assert.ok(field("account_name").required);
  assert.ok(field("server_id").readOnly);
  assert.ok(field("transport").disabled);
  field("account_name").value = "Personal";
  find("[name=start]").value = "disabled";
  await find("dialog form").onsubmit(new w.Event("submit"));
  assert.equal(account.name, "Personal");
  assert.ok(!dialog.open);
  assert.equal(enabled.server_id, "audible");
  await click("Catalog");
  await click("Install");
  assert.equal(field("server_id").value, "music");
  field("start").value = "disabled";
  await submit();
  assert.equal(created.server_id, "music");
  template = { fields: ["Authorization"], needs_url: true };
  await click("Add account");
  field("account_name").value = "Personal";
  field("url").value = "https://new.example/mcp";
  assert.equal(field("v_Authorization").value, "");
  field("v_Authorization").value = "new-token";
  await submit();
  assert.deepEqual(account.values, { Authorization: "new-token" });
  assert.deepEqual(enabled, { ...target, server_id: "demo--personal" });
  assert.deepEqual(authenticated, enabled);
  dialog.close();
  await click("Servers");
  template = {
    stdio: true,
    needs_args: true,
    registration: true,
    fields: ["GOOGLE_MCP_CLIENT_ID", "GOOGLE_MCP_CLIENT_SECRET", "TOKEN"],
  };
  await click("Add account");
  field("account_name").value = "Work";
  assert.ok(field("v_GOOGLE_MCP_CLIENT_SECRET").disabled);
  field("registration").value = "new";
  field("registration").onchange();
  assert.ok(field("v_GOOGLE_MCP_CLIENT_SECRET").required);
  field("v_GOOGLE_MCP_CLIENT_SECRET").value = "unused";
  field("registration").value = "shared";
  field("registration").onchange();
  field("v_TOKEN").value = "fresh";
  find('[aria-label="argument value"]').value = "--stdio";
  field("start").value = "disabled";
  await submit();
  assert.deepEqual(account.args, ["--stdio"]);
  assert.deepEqual(account.values, { TOKEN: "fresh" });
  assert.equal(account.reuse_registration, true);
  await w.start(target);
  await settle();
  const input = find("details input");
  for (const link of [
    "https://wrong.test/oauth2redirect?state=abc&code=x",
    redirect + "?state=invalid&code=x",
    redirect + "?state=abc&code=x&code=y",
  ]) {
    input.value = link;
    await click("Complete sign-in");
    assert.equal(submitted, undefined);
    assert.ok(find("#dialogError").textContent);
  }
  input.value = redirect + "?state=abc&code=a%2Bb&iss=issuer";
  await click("Complete sign-in");
  assert.deepEqual(submitted, {
    ...target,
    callback: { state: "abc", code: "a+b", iss: "issuer" },
  });
  assert.equal(input.value, "");
  assert.ok(dialog.open);
  status = "connected";
  await new Promise((resolve) => setTimeout(resolve, 2100));
  assert.ok(!dialog.open);
  assert.match(find("#notice").textContent, /demo connected/);
  status = "authenticating";
  await w.start(target);
  await settle();
  dialog.close();
  const before = checks;
  w.dispatchEvent(new w.Event("focus"));
  await settle();
  assert.equal(checks, before);
  console.log(
    "Console account, manual callback, polling and cancellation passed",
  );
} finally {
  w.close();
}
