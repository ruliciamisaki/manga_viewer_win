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
  // Vision が行を読み落としたとき: 読み落とした吹き出しだけを送り直し、それでも読めなければ原文を残す
  const row = (t, y) => ({ text: t, boundingBox: box(130, y, 240, 34), property: { detectedBreak: { type: 'LINE_BREAK' } } });
  const reply = (rows, r) => ({ responses: [{ fullTextAnnotation: { pages: [{ blocks: [{ boundingBox: box(...r), paragraphs: [{ words: [{ symbols: rows }] }] }] }] } }] });
  const lost = [];
  for (const found of [true, false]) {
    const id = found ? 7 : 8;
    const one = await H({ id, cmd: 'ocr', image, cjk: false, visionResponse: reply([row('WHERE DO YOU', 135)], [130, 135, 240, 34]) });
    let answer = null;
    if (found) { // 送り直した画像の中で、文字のある所に読めた行を置く
      const im = await loadImg(one.again), k = document.createElement('canvas');
      k.width = im.width; k.height = im.height;
      k.getContext('2d').drawImage(im, 0, 0);
      const h = im.height, at = (t, y) => ({ text: t, boundingBox: box(im.width * 0.2, y, im.width * 0.4, 40), property: { detectedBreak: { type: 'LINE_BREAK' } } });
      answer = reply([at('WHERE DO YOU', h * 0.4), at('THINK YOU ARE', h * 0.55)], [im.width * 0.2, h * 0.4, im.width * 0.4, h * 0.2]);
    }
    const re = await H({ id, cmd: 'more', visionResponse: answer });
    const png = (await H({ id, cmd: 'render', translations: re.texts.map(() => 'あ'), style: { targetLang: 'JA', fontFamily: 'sans-serif', fillOpacity: 1 } })).png;
    const k = document.createElement('canvas'); k.width = 900; k.height = 600;
    const q = k.getContext('2d'); q.drawImage(await loadImg(png), 0, 0);
    const d = q.getImageData(130, 183, 60, 34).data; // 2 行目の左端
    let touched = 0;
    for (let i = 3; i < d.length; i += 4) if (d[i]) touched++;
    lost.push({ again: !!one.again, texts: re.texts, touched });
  }
  // すき間でつながった上下の吹き出しは、別々に扱う(下の訳文を上の吹き出しに描かない)
  c.width = 700; c.height = 400;
  g.fillStyle = '#e4a0b0'; g.fillRect(0, 0, 700, 400);
  g.fillStyle = '#f2ecec'; g.fillRect(150, 90, 400, 80); g.fillRect(200, 195, 300, 50); g.fillRect(320, 165, 30, 35);
  g.fillStyle = '#111'; g.font = 'bold 24px sans-serif'; g.textAlign = 'center'; g.textBaseline = 'middle';
  const texts = [['WE ARE ALL FEELING', 115], ['KINDS OF THINGS', 145], ['WHAT DO YOU MEAN', 220]];
  for (const [t, y] of texts) g.fillText(t, 350, y);
  const wide = texts.map(([t, y]) => { const w = g.measureText(t).width; return { boundingBox: box(350 - w / 2, y - 12, w, 24), text: t, property: { detectedBreak: { type: 'LINE_BREAK' } } }; });
  const block = (rows, y, h) => ({ boundingBox: box(200, y, 300, h), paragraphs: [{ words: [{ symbols: rows }] }] });
  const two = await H({ id: 9, cmd: 'ocr', image: c.toDataURL(), cjk: false, visionResponse: { responses: [{ fullTextAnnotation: { pages: [{ blocks: [block(wide.slice(0, 2), 103, 54), block(wide.slice(2), 208, 24)] }] } }] } });
  const marks = [];
  for (const i of [0, 1]) { // 片方だけ訳文を描き、描かれた範囲の上下の端を調べる
    const png = (await H({ id: 9, cmd: 'render', translations: [0, 1].map((n) => (n === i ? 'あ' : '')), style: { targetLang: 'JA', fontFamily: 'sans-serif', fillOpacity: 1 } })).png;
    const k = document.createElement('canvas'); k.width = 700; k.height = 400;
    const q = k.getContext('2d'); q.drawImage(await loadImg(png), 0, 0);
    const d = q.getImageData(0, 0, 700, 400).data, ys = [];
    for (let n = 3; n < d.length; n += 4) if (d[n]) ys.push(Math.floor(n / 2800));
    marks.push([Math.min(...ys), Math.max(...ys)]);
  }
  // 輪郭が途切れた吹き出しの縦書きも、吹き出しごとに読む(背景も白いコマの中)
  c.width = 1200; c.height = 700;
  g.fillStyle = '#fff'; g.fillRect(0, 0, 1200, 700);
  g.strokeStyle = '#111'; g.lineWidth = 4; g.strokeRect(20, 20, 1160, 600);
  g.textAlign = 'center'; g.textBaseline = 'middle';
  for (const [x, rows] of [[320, ['お弁当は', '持ってきて', 'くれましたか']], [880, ['はい、', '魚も入れて', 'おきました']]]) {
    g.beginPath(); g.ellipse(x, 300, 240, 190, 0, 0, 7); g.stroke();
    g.fillStyle = '#fff'; g.fillRect(x - 6, 100, 12, 20); g.fillRect(x - 250, 294, 20, 12);
    g.fillStyle = '#111'; g.font = 'bold 36px sans-serif';
    rows.forEach((t, i) => [...t].forEach((ch, k) => g.fillText(ch, x + (1 - i) * 56 + (ch === '、' ? 22 : 0), 200 + k * 40 - (ch === '、' ? 22 : 0))));
  }
  const broken = await H({ id: 10, cmd: 'ocr', image: c.toDataURL(), tessLang: 'jpn+jpn_vert', cjk: true });
  const visErr = await H({ id: 5, cmd: 'ocr', image, visionResponse: { error: { message: 'bad key' } } });
  // 半透明の吹き出し(枠も文字も白)。行の端が欠けて認識されても、中の文字はすべて消え、訳文は中央に収まる
  c.width = 700; c.height = 400;
  g.fillStyle = '#000'; g.fillRect(0, 0, 700, 400);
  for (let i = 0; i < 700; i += 14) { g.fillStyle = i % 28 ? '#5a4038' : '#6b5048'; g.fillRect(i, 10, 14, 370); }
  g.beginPath(); g.ellipse(350, 200, 200, 110, 0, 0, 7);
  g.fillStyle = 'rgba(125,125,130,.72)'; g.fill(); g.strokeStyle = '#fff'; g.lineWidth = 7; g.stroke();
  const empty = g.getImageData(0, 0, 700, 400);
  g.fillStyle = '#fff'; g.font = 'italic bold 28px sans-serif'; g.textAlign = 'center'; g.textBaseline = 'middle';
  ['I should have', 'known it was', 'a prank...'].forEach((t, i) => g.fillText(t, 350, 160 + i * 38));
  const semi = c.toDataURL();
  const part = (t, x, y, w) => ({ text: t, boundingBox: box(x, y, w, 28), property: { detectedBreak: { type: 'LINE_BREAK' } } });
  await H({ id: 6, cmd: 'ocr', image: semi, cjk: false, visionResponse: { responses: [{ fullTextAnnotation: { pages: [{ blocks: [{ boundingBox: box(290, 146, 110, 104), paragraphs: [{ words: [{ symbols: [part('I should ha', 290, 146, 110), part('own it w', 290, 184, 110), part('a pran', 295, 222, 80)] }] }] }] }] } }] } });
  const style = { targetLang: 'JA', fontFamily: 'sans-serif', fillOpacity: 1 };
  const over = async (t) => {
    const im = await loadImg((await H({ id: 6, cmd: 'render', translations: [t], style })).png);
    g.drawImage(await loadImg(semi), 0, 0); g.drawImage(im, 0, 0);
    return g.getImageData(0, 0, 700, 400).data;
  };
  const erased = await over('　.');
  let left = 0; // 元の文字の跡(中央の「.」のまわりは除く)
  for (let y = 100; y < 300; y++) for (let x = 200; x < 500; x++) {
    const k = (y * 700 + x) * 4;
    if (Math.hypot(x - 350, y - 200) > 45 && Math.abs(erased[k] - empty.data[k]) > 40) left++;
  }
  const filled = await over('いたずらだって気づくべきだった。');
  let l = 700, rr = 0;
  for (let y = 100; y < 300; y++) for (let x = 180; x < 520; x++) {
    const k = (y * 700 + x) * 4;
    if (filled[k] > 200 && empty.data[k] < 180) { l = Math.min(l, x); rr = Math.max(rr, x); }
  }
  const semiPng = c.toDataURL();
  // 語の途中で折り返さない
  g.font = '700 20px sans-serif';
  const wrapped = fitText(g, '二人ともどこにいるの？', 150, 100, false, 26, (px) => `700 ${px}px sans-serif`, 6).lines;
  return { left, center: (l + rr) / 2, width: rr - l, semiPng, wrapped, image, ocr, png: ren.png, ab, abortMs, again: again.texts, vis: vis.texts, visErr, lost, two: two.texts, marks, broken: broken.texts };
});
await br.close(); srv.close();
const save = (n, u) => fs.writeFileSync(path.join(out, n), Buffer.from(u.split(',')[1], 'base64'));
save('page.png', res.image); save('overlay.png', res.png); save('semi.png', res.semiPng);
console.log(res.ocr.texts, res.ab, Math.round(res.abortMs) + 'ms', res.vis, res.visErr, { external });
assert.deepEqual(res.ocr.texts, ['WHERE DO YOU THINK YOU ARE', 'I HAVE TO STOP HIM NOW']);
for (const [t, l, b, r] of res.ocr.areas) assert(0 < t && t < b && b < 1000 && 0 < l && l < r && r < 1000);
assert.equal(res.ocr.areas.length, 2);
assert.equal(res.ab.ok, false); assert(res.abortMs < 200);
assert.deepEqual(res.again, res.ocr.texts);
assert.deepEqual(res.vis, ['HEY']); assert.match(res.visErr.error, /bad key/);
console.log(res.lost, res.two, res.marks);
assert.deepEqual(res.two, ['WE ARE ALL FEELING KINDS OF THINGS', 'WHAT DO YOU MEAN']);
assert(res.marks[0][1] < 185 && res.marks[1][0] > 185, '訳文は自分の吹き出しの中に描く');
console.log(res.broken);
assert.deepEqual([...res.broken].sort(), ['お弁当は持ってきてくれましたか', 'はい、魚も入れておきました'], '輪郭の途切れた吹き出しも読む');
assert(res.lost.every((l) => l.again));
assert.deepEqual(res.lost[0].texts, ['WHERE DO YOU THINK YOU ARE']);
assert(res.lost[0].touched > 0, '読み直せた行は消す');
assert.deepEqual(res.lost[1].texts, ['WHERE DO YOU']);
assert.equal(res.lost[1].touched, 0, '読めなかった行は残す');
assert.equal(external.length, 0);
console.log({ left: res.left, center: res.center, width: res.width, wrapped: res.wrapped });
assert(res.left < 30, `消し残り ${res.left}`);
// 句点の右の余白の分だけ左へ寄って見える
assert(Math.abs(res.center - 350) < 20 && res.width > 150);
assert(!/ど$/.test(res.wrapped[0]) && res.wrapped.join('') === '二人ともどこにいるの？');
console.log('OK');
