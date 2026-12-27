const { readFileSync } = require('node:fs');
const { runInNewContext } = require('node:vm');
const assert = require('node:assert/strict');
const test = require('node:test');
const library = readFileSync(require.resolve('../apps/daemon/src/web/library.js'), 'utf8');
const { compareServers, matchesServer, libraryView, sortModes } = runInNewContext(
  library + '\n({compareServers,matchesServer,libraryView,sortModes})',
  { space: 'test' }
);
const a = {
  server_id: 'old',
  name: 'Open Library',
  tags: ['books', 'research'],
  aliases: ['bookshelf'],
  categories: [],
  tools: ['search_books'],
  transport: 'http',
  source: 'registry',
  enabled: true,
  status: 'connected',
  created: '2020-01-01',
  updated: '2026-01-01',
  searchText: 'old open library',
};
const b = {
  ...a,
  server_id: 'new',
  name: 'Audio',
  created: '2025-01-01',
  updated: '2025-01-01',
  tags: [],
  tools: [],
  activity: { calls: 3, total_ms: 45, last_used: 100, failures: 1, response_bytes: 800 },
};

test('all sort modes are deterministic and install date differs from update time', () => {
  for (const [mode] of sortModes) {
    const compare = compareServers(mode, (x) => x);
    assert.equal(compare(a, a), 0, mode);
    assert.equal(Math.sign(compare(a, b)), -Math.sign(compare(b, a)), mode);
  }
  for (const [mode, first] of [
    ['new', b],
    ['old', a],
    ['updated', a],
    ['tag', a],
    ['tools', a],
    ['calls', b],
  ]) {
    assert.equal([a, b].sort(compareServers(mode, (x) => x))[0], first);
  }
});
test('combine tags, tool, transport and quoted fields', () => {
  const v = libraryView();
  v.tags.add('research');
  v.tags.add('books');
  assert(matchesServer(a, 'tool:search alias:shelf name:"open library"', v));
  assert(!matchesServer(b, '', v));
  v.transport = 'stdio';
  assert(!matchesServer(a, 'tag:books', v));
});
