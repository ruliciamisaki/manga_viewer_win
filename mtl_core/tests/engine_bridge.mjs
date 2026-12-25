// 開発用(Windows 以外)。本体から 1 行 1 件の JSON を受け取り、Chromium の中の翻訳エンジンに渡す。
// WebView2 と同じ window.chrome.webview の窓口を用意して、engine.js の受け渡しもそのまま通す。
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { createRequire } from 'node:module';
const { chromium } = createRequire(process.env.NODE_TOOLS || '/opt/node-tools/')('playwright');
const root = path.resolve(process.env.MTL_ENGINE_DIR || path.join(import.meta.dirname, '../engine'));
const types = { '.html': 'text/html', '.js': 'text/javascript' };
const srv = http.createServer((q, r) => {
  const f = path.join(root, decodeURIComponent(new URL(q.url, 'http://x').pathname));
  if (!f.startsWith(root) || !fs.existsSync(f)) { r.writeHead(404).end(); return; }
  r.writeHead(200, { 'content-type': types[path.extname(f)] || 'application/octet-stream' });
  fs.createReadStream(f).pipe(r);
}).listen(0);
const br = await chromium.launch({ executablePath: process.env.CHROME });
const pg = await br.newPage();
let ready;
const isReady = new Promise((r) => { ready = r; });
await pg.exposeFunction('__out', (s) => { if (JSON.parse(s).event === 'ready') ready(); else process.stdout.write(s + '\n'); });
await pg.addInitScript(() => {
  const fs = [];
  window.chrome = window.chrome || {};
  window.chrome.webview = { addEventListener: (_, f) => fs.push(f), postMessage: (m) => window.__out(JSON.stringify(m)) };
  window.__in = (s) => { for (const f of fs) f({ data: JSON.parse(s) }); };
});
await pg.goto(`http://127.0.0.1:${srv.address().port}/engine.html`);
await isReady;
for await (const line of readline.createInterface({ input: process.stdin })) {
  if (process.env.MTL_LOG) fs.appendFileSync(process.env.MTL_LOG, line.slice(0, 80) + '\n');
  pg.evaluate((s) => { window.__in(s); }, line).catch(() => {});
}
await br.close();
srv.close();
