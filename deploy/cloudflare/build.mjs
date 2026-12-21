import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
const source = '../../apps/daemon/src/web/';
mkdirSync('.assets', { recursive: true });
for (const file of ['index.html', 'common.js', 'app.css']) {
  writeFileSync('.assets/' + file + '.txt', readFileSync(source + file));
}
