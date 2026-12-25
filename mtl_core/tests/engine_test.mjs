// 翻訳エンジンを Chromium で動かす確認。使い方: node tests/engine_test.mjs <出力フォルダ>
// (playwright が必要。DeepL は呼ばず、偽の訳文で描画する)
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import assert from 'node:assert';
const { chromium } = createRequire(process.env.NODE_TOOLS || '/opt/node-tools/')('playwright');
const root = path.resolve(import.meta.dirname, '../engine');
const out = process.argv[2] || '.';
const types = { '.html': 'text/html', '.js': 'text/javascript' };
const srv = http.createServer((q, r) => {
  const f = path.join(root, decodeURIComponent(new URL(q.url, 'http://x').pathname));
  if (!f.startsWith(root) || !fs.existsSync(f)) { r.writeHead(404).end(); return; }
  r.writeHead(200, { 'content-type': types[path.extname(f)] || 'application/octet-stream' });
  fs.createReadStream(f).pipe(r);
}).listen(0);
const base = `http://127.0.0.1:${srv.address().port}/`;
const br = await chromium.launch({ executablePath: process.env.CHROME });
const pg = await br.newPage();
const external = [];
pg.on('request', (q) => { if (!/^(data|blob):/.test(q.url()) && !q.url().startsWith(base)) external.push(q.url()); });
await pg.goto(base + 'engine.html');
const res = await pg.evaluate(async () => {
  const c = document.createElement('canvas'); c.width = 900; c.height = 600;
  const g = c.getContext('2d');
  g.fillStyle = '#c9b79c'; g.fillRect(0, 0, 900, 600);
  g.fillStyle = '#fff'; g.strokeStyle = '#000'; g.lineWidth = 3; g.textAlign = 'center';
  for (const [x, y] of [[250, 180], [640, 420]]) { g.beginPath(); g.ellipse(x, y, 220, 120, 0, 0, 7); g.fill(); g.stroke(); }
  g.fillStyle = '#111'; g.font = 'bold 34px sans-serif';
  g.fillText('WHERE DO YOU', 250, 165); g.fillText('THINK YOU ARE', 250, 210);
  g.fillText('I HAVE TO', 640, 405); g.fillText('STOP HIM NOW', 640, 450);
  const image = c.toDataURL();
  const H = mtlEngine.handle;
  const ocr = await H({ id: 1, cmd: 'ocr', image, tessLang: 'eng', cjk: false });
  const ren = await H({ id: 1, cmd: 'render', translations: ocr.texts.map((t) => (/^WHERE/.test(t) ? 'ここをどこだと思っているんだ？' : '今すぐ彼を止めなければ！')), style: { targetLang: 'JA', fontFamily: 'sans-serif', fillOpacity: 1 } });
  // 中止: 認識の途中で abort → すぐにエラーで返り、次の認識は普通に動く
  const p = H({ id: 2, cmd: 'ocr', image, tessLang: 'eng', cjk: false });
  await new Promise((r) => setTimeout(r, 60));
  const t0 = performance.now(); H({ cmd: 'abort' });
  const ab = await p; const abortMs = performance.now() - t0;
  const again = await H({ id: 3, cmd: 'ocr', image, tessLang: 'eng', cjk: false });
  // Vision の応答の解釈
  const box = (x, y, w, h) => ({ vertices: [{ x, y }, { x: x + w, y }, { x: x + w, y: y + h }, { x, y: y + h }] });
  const sym = (t, x, br) => ({ text: t, boundingBox: box(x, 135, 30, 34), property: br ? { detectedBreak: { type: br } } : undefined });
  const vis = await H({ id: 4, cmd: 'ocr', image, cjk: false, visionResponse: { responses: [{ fullTextAnnotation: { pages: [{ blocks: [{ boundingBox: box(150, 135, 90, 34), paragraphs: [{ words: [{ symbols: [sym('H', 150), sym('E', 180), sym('Y', 210, 'LINE_BREAK')] }] }] }] }] } }] } });
  const visErr = await H({ id: 5, cmd: 'ocr', image, visionResponse: { error: { message: 'bad key' } } });
  return { image, ocr, png: ren.png, ab, abortMs, again: again.texts, vis: vis.texts, visErr };
});
await br.close(); srv.close();
const save = (n, u) => fs.writeFileSync(path.join(out, n), Buffer.from(u.split(',')[1], 'base64'));
save('page.png', res.image); save('overlay.png', res.png);
console.log(res.ocr.texts, res.ab, Math.round(res.abortMs) + 'ms', res.vis, res.visErr, { external });
assert.deepEqual(res.ocr.texts, ['WHERE DO YOU THINK YOU ARE', 'I HAVE TO STOP HIM NOW']);
for (const [t, l, b, r] of res.ocr.areas) assert(0 < t && t < b && b < 1000 && 0 < l && l < r && r < 1000);
assert.equal(res.ocr.areas.length, 2);
assert.equal(res.ab.ok, false); assert(res.abortMs < 200);
assert.deepEqual(res.again, res.ocr.texts);
assert.deepEqual(res.vis, ['HEY']); assert.match(res.visErr.error, /bad key/);
assert.equal(external.length, 0);
console.log('OK');
