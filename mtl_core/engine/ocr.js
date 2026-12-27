// OCR(Tesseract.js / Google Cloud Vision の応答の解釈)と、背景色・吹き出し・インペイントの処理。
// Chrome 拡張版の src/offscreen.js を移植したもの。拡張 API には依存しない。
/* global Tesseract, BubbleFinder, groupByBubble, shapeOf, splitFar, tessReader, visionReader */

// ------------------------------------------------------------ 画像読み込み
async function loadCanvas(dataUrl, crop) {
  const blob = await (await fetch(dataUrl)).blob();
  const bmp = await createImageBitmap(blob);
  let sx = 0, sy = 0, sw = bmp.width, sh = bmp.height;
  if (crop) {
    // スクリーンショットから画像部分だけを切り出す(CSS px → 実ピクセル)
    const scale = bmp.width / crop.viewportWidth;
    sx = Math.max(0, Math.round(crop.rect.x * scale));
    sy = Math.max(0, Math.round(crop.rect.y * scale));
    sw = Math.min(bmp.width - sx, Math.round(crop.rect.width * scale));
    sh = Math.min(bmp.height - sy, Math.round(crop.rect.height * scale));
  }
  if (sw < 8 || sh < 8) throw new Error(uiText('画像が小さすぎます', 'The image is too small'));
  const c = document.createElement('canvas');
  c.width = sw;
  c.height = sh;
  const ctx = c.getContext('2d', { willReadFrequently: true });
  ctx.drawImage(bmp, sx, sy, sw, sh, 0, 0, sw, sh);
  bmp.close();
  return c;
}

async function runOcr(msg) {
  const canvas = await loadCanvas(msg.dataUrl, msg.crop);
  const raw = msg.engine === 'vision'
    ? parseVision(msg.visionResponse)
    : await ocrTesseract(canvas, msg.tessLang);

  // raw: [{x,y,w,h,lh,text,vertical,lines:[{x,y,w,h}]}] ピクセル座標(canvas 基準)
  const clean = raw.flatMap(splitFar).map((b) => ({ ...b, text: cleanText(b.text, msg.cjk) }));
  const near = mergeBlocks(clean.filter((b) => isMeaningful(b.text)), msg.cjk);
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  const W = canvas.width, H = canvas.height;
  const finder = new BubbleFinder(ctx, W, H);
  const vision = msg.engine === 'vision';
  const merged = await groupByBubble(finder, ctx, near,
    vision ? visionReader(finder, ctx, msg.askVision) : tessReader(finder, ctx, msg.tessLang, msg.cjk),
    { cjk: msg.cjk, strict: vision, ignore: vision ? clean.filter((b) => b.text && !isMeaningful(b.text)) : [] });
  const norm = (r) => ({ x: r.x / W, y: r.y / H, w: r.w / W, h: r.h / H });
  const blocks = merged.map((b) => {
    if (b.region) {
      const { region } = b, e = finder.erase(region);
      const patch = { patch: e.url, px: e.x / W, py: e.y / H, pw: e.w / W, ph: e.h / H };
      const rect = finder.rect(region), sh = shapeOf(region, rect.x + rect.w / 2);
      return {
        ...norm(b), text: b.text, vertical: !!b.vertical, lh: (b.lh || Math.min(b.w, b.h)) / W,
        lines: [{ ...norm(b), bg: region.bg, ...patch }],
        bubble: norm(rect),
        shape: { top: sh.top / H, bottom: sh.bottom / H, half: sh.half.map((v) => v / W) },
        bg: region.bg, fg: region.fg, busy: false,
      };
    }
    const colors = sampleColors(ctx, W, H, b);
    const lineCols = (b.lines?.length ? b.lines : [b]).map((l) => ({ l, c: sampleColors(ctx, W, H, l) }));
    // 吹き出しの判定には「行のすぐ周り」の色を使う(ブロック外周は吹き出しの枠線にかかりやすい)
    const lineBg = [0, 1, 2].map((i) => median(lineCols.map(({ c }) => c.bg[i])));
    const lineBusy = lineCols.filter(({ c }) => c.busy).length > lineCols.length / 2;
    const det = lineBusy ? null : detectBubble(ctx, W, H, b, lineBg);
    const bubble = det?.rect || null;
    if (det) { colors.bg = lineBg; colors.busy = false; }
    const lines = lineCols.map(({ l, c }) => {
      const out = { ...norm(det ? det.clipLine(l, b.vertical) : l), bg: c.bg };
      // 絵の上の文字: 単色で塗らず、文字の画素だけを周囲の絵から補間して消す
      if (!det) {
        const patch = inpaintLine(ctx, W, H, l, colors.fg);
        if (patch) Object.assign(out, { patch: patch.url, px: patch.x / W, py: patch.y / H, pw: patch.w / W, ph: patch.h / H });
      }
      return out;
    });
    return {
      ...norm(b),
      text: b.text,
      vertical: !!b.vertical,
      lh: (b.lh || Math.min(b.w, b.h)) / W, // 1 行の太さ(画像幅に対する割合)
      lines,                                 // 塗りつぶしは行ごと
      bubble: bubble ? norm(bubble) : null,  // 吹き出し内に収まる最大の矩形
      bg: colors.bg, fg: colors.fg, busy: colors.busy,
    };
  });
  return { blocks, width: W, height: H };
}

// ------------------------------------------------------------ Tesseract
let tessWorker = null;
let tessLang = null;
let tessGen = 0;

// 実行中の認識を即座に止める(recognize の途中では止められないので Worker ごと捨てる)
function abortTesseract() {
  tessGen++;
  tessWorker?.terminate().catch(() => {});
  tessWorker = null;
  tessLang = null;
}

async function getTessWorker(lang) {
  if (tessWorker && tessLang === lang) return tessWorker;
  if (tessWorker) await tessWorker.terminate().catch(() => {});
  tessWorker = null;
  const gen = tessGen;
  const worker = await Tesseract.createWorker(lang.split('+'), 1 /* LSTM_ONLY */, {
    workerPath: new URL('lib/worker.min.js', location.href).href,
    corePath: new URL('lib/core/', location.href).href,
    workerBlobURL: false,
    langPath: new URL('lang', location.href).href, // 言語データは同梱(ダウンロード不要)
    gzip: true,
    cacheMethod: 'none',
  });
  if (gen !== tessGen) { worker.terminate(); throw new Error(uiText('中止しました', 'Stopped')); }
  tessWorker = worker;
  await tessWorker.setParameters({
    tessedit_pageseg_mode: '3', // 自動レイアウト解析
    preserve_interword_spaces: '1',
  });
  tessLang = lang;
  return tessWorker;
}

// 横に並んだ 2 つの吹き出しを、Tesseract が 1 つの段落(行がつながったもの)として返すことがある。
// 行の中に行の高さの 2.5 倍を超える空きがあれば、そこで左右に分ける
function splitColumns(para) {
  const lines = para.lines || [];
  if (para.bbox.y1 - para.bbox.y0 > (para.bbox.x1 - para.bbox.x0) * 1.4) return [para]; // 縦書き
  const boxAll = (list) => ({
    x0: Math.min(...list.map((o) => o.bbox.x0)), y0: Math.min(...list.map((o) => o.bbox.y0)),
    x1: Math.max(...list.map((o) => o.bbox.x1)), y1: Math.max(...list.map((o) => o.bbox.y1)),
  });
  const pieces = [];
  let split = false;
  for (const l of lines) {
    // 空きに紛れた絵のごみ(確信度の低い語)は、つなぎ目と見なさない
    const words = (l.words || []).filter((w) => w.confidence >= 40 && w.text.trim()).sort((p, q) => p.bbox.x0 - q.bbox.x0);
    if (!words.length) continue;
    const gap = median(words.map((w) => w.bbox.y1 - w.bbox.y0)) * 2.5;
    let cur = [words[0]];
    for (const w of words.slice(1)) {
      if (w.bbox.x0 - Math.max(...cur.map((c) => c.bbox.x1)) > gap) { pieces.push(cur); cur = []; split = true; }
      cur.push(w);
    }
    pieces.push(cur);
  }
  if (!split) return [para];
  // 横の範囲が重なる行どうしを、同じ段落にまとめる
  const cols = [];
  for (const words of pieces) {
    const line = { words, bbox: boxAll(words) };
    const hits = cols.filter((c) => c.some((o) => o.bbox.x0 < line.bbox.x1 && o.bbox.x1 > line.bbox.x0));
    // 両方の列にまたがる行があるなら、本当に 1 つの段落かもしれないので分けない
    if (hits.length > 1) return [para];
    if (hits.length) hits[0].push(line);
    else cols.push([line]);
  }
  return cols.length > 1 ? cols.map((c) => ({ lines: c, bbox: boxAll(c) })) : [para];
}

async function ocrTesseract(canvas, lang) {
  const worker = await getTessWorker(lang);

  // 小さい画像は拡大した方が認識精度が上がる
  const maxSide = Math.max(canvas.width, canvas.height);
  const scale = maxSide < 1600 ? Math.min(2.5, 1600 / maxSide) : 1;
  let input = canvas;
  if (scale > 1.05) {
    input = document.createElement('canvas');
    input.width = Math.round(canvas.width * scale);
    input.height = Math.round(canvas.height * scale);
    const ictx = input.getContext('2d');
    ictx.imageSmoothingQuality = 'high';
    ictx.drawImage(canvas, 0, 0, input.width, input.height);
  }

  const { data } = await worker.recognize(input, {}, { blocks: true, text: false, hocr: false, tsv: false });
  const out = [];
  for (const block of data.blocks || []) {
    for (const para of (block.paragraphs || []).flatMap(splitColumns)) {
      const words = (para.lines || []).flatMap((l) => l.words || []);
      const good = words.filter((w) => w.confidence >= 55 && w.text.trim());
      if (!good.length) continue;
      const conf = good.reduce((a, w) => a + w.confidence, 0) / good.length;
      if (conf < 60) continue;
      const bb = para.bbox;
      const w = (bb.x1 - bb.x0) / scale, h = (bb.y1 - bb.y0) / scale;
      const boxes = (para.lines || []).map((l) => ({ w: l.bbox.x1 - l.bbox.x0, h: l.bbox.y1 - l.bbox.y0 }));
      const vertical = /jpn|chi|kor/.test(tessLang) && isVertical(boxes, h > w * 1.4);
      const nLines = Math.max(1, (para.lines || []).length);
      const lh = (vertical ? w : h) / nLines;
      // 段落テキスト(行ごとに連結)
      const text = (para.lines || [])
        .map((l) => (l.words || []).filter((wd) => wd.confidence >= 40).map((wd) => wd.text).join(' '))
        .join('\n');
      const lines = (para.lines || [])
        .filter((l) => (l.words || []).some((wd) => wd.confidence >= 40 && wd.text.trim()))
        .map((l) => ({ x: l.bbox.x0 / scale, y: l.bbox.y0 / scale, w: (l.bbox.x1 - l.bbox.x0) / scale, h: (l.bbox.y1 - l.bbox.y0) / scale,
          text: (l.words || []).filter((wd) => wd.confidence >= 40).map((wd) => wd.text).join(' ') }));
      out.push({ x: bb.x0 / scale, y: bb.y0 / scale, w, h, lh, text, vertical, lines });
    }
  }
  // 何も読めなかったときは、色ごとに分けた画像で読み直す(絵に直接描かれた色文字向け)。
  // 縦書きの日中韓は対象外(単語単位の再構成が横書き前提のため)
  if (!out.some((b) => isMeaningful(cleanText(b.text, false))) && !/jpn_vert|chi_.*_vert/.test(tessLang)) {
    await worker.setParameters({ tessedit_pageseg_mode: '11' }); // まばらな文字
    try {
      const found = await ocrColorLayers(input, worker);
      const sc = (r) => ({ x: r.x / scale, y: r.y / scale, w: r.w / scale, h: r.h / scale });
      for (const b of found) out.push({ ...sc(b), lh: b.lh / scale, text: b.text, vertical: false, lines: b.lines.map(sc) });
    } finally {
      await worker.setParameters({ tessedit_pageseg_mode: '3' });
    }
  }
  return out;
}

// ------------------------------------------------------------ 色レイヤー OCR
// 絵の上に直接描かれた色付きの手書き風文字は、そのままだと Tesseract が文字として拾えない。
// 画像を代表色に分け、各色だけを黒・それ以外を白にした画像で読み直す。
function kmeansColors(d, n, k) {
  const step = Math.max(1, Math.floor(n / 20000));
  const pts = [];
  for (let i = 0; i < n; i += step) pts.push([d[i * 4], d[i * 4 + 1], d[i * 4 + 2]]);
  // k-means++ 風の初期化(決定的)
  const cs = [pts[0].slice()];
  while (cs.length < k) {
    let best = null, bd = -1;
    for (let i = 0; i < pts.length; i += 7) {
      const p = pts[i];
      let m = Infinity;
      for (const c of cs) m = Math.min(m, (p[0]-c[0])**2 + (p[1]-c[1])**2 + (p[2]-c[2])**2);
      if (m > bd) { bd = m; best = p; }
    }
    cs.push(best.slice());
  }
  const asg = new Int32Array(pts.length);
  for (let it = 0; it < 12; it++) {
    const sum = cs.map(() => [0, 0, 0, 0]);
    pts.forEach((p, i) => {
      let bi = 0, bd = Infinity;
      cs.forEach((c, j) => { const v = (p[0]-c[0])**2 + (p[1]-c[1])**2 + (p[2]-c[2])**2; if (v < bd) { bd = v; bi = j; } });
      asg[i] = bi; const s = sum[bi]; s[0] += p[0]; s[1] += p[1]; s[2] += p[2]; s[3]++;
    });
    sum.forEach((s, j) => { if (s[3]) cs[j] = [s[0] / s[3], s[1] / s[3], s[2] / s[3]]; });
  }
  const cnt = new Array(k).fill(0);
  for (const a of asg) cnt[a]++;
  return cs.map((c, j) => ({ c, frac: cnt[j] / pts.length }));
}

async function ocrColorLayers(canvas, worker, opts = {}) {
  const W = canvas.width, H = canvas.height;
  const ctx = canvas.getContext('2d', { willReadFrequently: true });
  const src = ctx.getImageData(0, 0, W, H);
  const d = src.data, n = W * H;
  const sat = (c) => Math.max(...c) - Math.min(...c);
  const layers = kmeansColors(d, n, opts.k || 32)
    .filter((l) => l.frac > 0.003 && l.frac < 0.3)
    // 彩度が高い色・ごく明るい/暗い色(白文字・黒文字)を優先
    .sort((a, b) => score(b.c) - score(a.c))
    .slice(0, opts.maxLayers || 8);
  function score(c) { const L = (c[0] + c[1] + c[2]) / 3; return sat(c) + Math.abs(L - 128) * 0.6; }

  // 色ごとに 2 段階の許容幅で読む(文字の芯だけ / 縁のにじみも含める)
  const out = document.createElement('canvas');
  out.width = W; out.height = H;
  const octx = out.getContext('2d');
  const words = [];
  for (const { c } of layers) for (const tol of opts.tols || [50, 65]) {
    const img = octx.createImageData(W, H);
    const o = img.data;
    const TOL2 = tol ** 2;
    for (let i = 0; i < n; i++) {
      const k = i * 4;
      const v = (d[k]-c[0])**2 + (d[k+1]-c[1])**2 + (d[k+2]-c[2])**2 < TOL2 ? 0 : 255;
      o[k] = o[k + 1] = o[k + 2] = v; o[k + 3] = 255;
    }
    octx.putImageData(img, 0, 0);
    const { data } = await worker.recognize(out, {}, { blocks: true, text: false, hocr: false, tsv: false });
    for (const b of data.blocks || []) for (const p of b.paragraphs || []) for (const l of p.lines || []) for (const w of l.words || []) {
      const t = w.text.trim();
      const letters = (t.match(/[\p{L}]/gu) || []).length;
      const core = t.replace(/[^\p{L}']/gu, '');
      const ok = (letters >= 2 && w.confidence >= 55) || (/^[IAa]$/.test(core) && w.confidence >= 85);
      if (!ok) continue;
      // 文字らしくない形(極端に細長い等)は捨てる
      const bw = w.bbox.x1 - w.bbox.x0, bh = w.bbox.y1 - w.bbox.y0;
      if (bh < 6 || bw / bh > 25) continue;
      words.push({ text: t, conf: w.confidence, x: w.bbox.x0, y: w.bbox.y0, w: bw, h: bh, layer: c });
    }
  }
  return groupWords(dedupeWords(words));
}

// 複数レイヤーで同じ場所の単語が重複したら信頼度の高い方を残す
function dedupeWords(ws) {
  ws.sort((a, b) => b.conf - a.conf);
  const keep = [];
  for (const w of ws) {
    if (keep.some((k) => overlap(k, w) > 0.4)) continue;
    keep.push(w);
  }
  return keep;
}
function overlap(a, b) {
  const ix = Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x));
  const iy = Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));
  return (ix * iy) / Math.min(a.w * a.h, b.w * b.h);
}

// 単語 → 行(縦位置が重なり、横の隙間が文字の高さ程度まで)
function groupWords(ws) {
  ws.sort((a, b) => a.x - b.x);
  const lines = [];
  for (const w of ws) {
    const ln = lines.find((l) => {
      const last = l.ws[l.ws.length - 1];
      const vo = Math.min(l.y + l.h, w.y + w.h) - Math.max(l.y, w.y);
      const gap = w.x - (last.x + last.w);
      return vo > Math.min(l.h, w.h) * 0.5 && Math.max(last.h, w.h) < Math.min(last.h, w.h) * 1.8 && gap < Math.max(l.h, w.h) * 1.2 && gap > -w.w * 0.5;
    });
    if (ln) {
      ln.ws.push(w);
      const x1 = Math.max(ln.x + ln.w, w.x + w.w), y1 = Math.max(ln.y + ln.h, w.y + w.h);
      ln.x = Math.min(ln.x, w.x); ln.y = Math.min(ln.y, w.y); ln.w = x1 - ln.x; ln.h = y1 - ln.y;
    } else lines.push({ x: w.x, y: w.y, w: w.w, h: w.h, ws: [w] });
  }
  // ノイズ除去: 単独の短い語は絵の模様の誤認識であることが多い。
  // 近くの行と縦に並ぶ(同じ吹き出し/文章)か、それ自体が十分に長い語のときだけ採用する
  const near = (a, b) => a !== b && Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x) > -Math.max(a.h, b.h) * 0.5
    && Math.max(a.y, b.y) - Math.min(a.y + a.h, b.y + b.h) < Math.min(a.h, b.h) * 0.8
    && Math.max(a.h, b.h) < Math.min(a.h, b.h) * 2;
  const good = (l) => {
    const letters = l.ws.reduce((s, w) => s + (w.text.match(/\p{L}/gu) || []).length, 0);
    const conf = l.ws.reduce((s, w) => s + w.conf, 0) / l.ws.length;
    const lowerish = /\p{Ll}/u.test(l.ws.map((w) => w.text).join('')) || letters >= 4;
    const shortOk = l.ws.every((w) => (w.text.match(/\p{L}/gu) || []).length > 2 || w.conf >= 80);
    return lowerish && shortOk && conf >= 70 && (l.ws.length >= 2 || (letters >= 4 && conf >= 80));
  };
  const keep = lines.filter((l) => good(l) || lines.some((o) => good(o) && near(l, o) && (o.ws.length + l.ws.length >= 2)));
  return keep.map((l) => ({
    x: l.x, y: l.y, w: l.w, h: l.h, lh: l.h, vertical: false,
    text: l.ws.map((w) => w.text).join(' '),
    lines: [{ x: l.x, y: l.y, w: l.w, h: l.h }],
  }));
}


// ------------------------------------------------------------ Google Cloud Vision
// 通信は Rust 側で行う。ここでは images:annotate の応答だけを受け取る
function parseVision(json) {
  const err = json?.error?.message || json?.responses?.[0]?.error?.message;
  if (err) throw new Error('Vision API: ' + err);
  const out = [];
  for (const page of json.responses?.[0]?.fullTextAnnotation?.pages || []) {
    for (const block of page.blocks || []) {
      let text = '';
      const lines = [];
      let cur = null; // 現在の行の外接矩形
      const addBox = (bp) => {
        const r = polyRect(bp);
        if (!cur) cur = { ...r };
        else {
          const x1 = Math.max(cur.x + cur.w, r.x + r.w), y1 = Math.max(cur.y + cur.h, r.y + r.h);
          cur.x = Math.min(cur.x, r.x); cur.y = Math.min(cur.y, r.y);
          cur.w = x1 - cur.x; cur.h = y1 - cur.y;
        }
      };
      let from = 0; // 現在の行の、text の中での始まり
      const endLine = () => { if (cur) lines.push({ ...cur, text: text.slice(from).trim() }); cur = null; from = text.length; };
      for (const p of block.paragraphs || []) {
        for (const w of p.words || []) {
          for (const sym of w.symbols || []) {
            // 同じ行の中で大きく離れていたら、隣の吹き出しの文かもしれないので行を分ける
            if (cur && sym.boundingBox) {
              const r = polyRect(sym.boundingBox), gap = Math.max(r.x - cur.x - cur.w, r.y - cur.y - cur.h);
              if (gap > Math.max(r.w, r.h, Math.min(cur.w, cur.h)) * 2.5) { text += '\n'; endLine(); }
            }
            text += sym.text;
            if (sym.boundingBox) addBox(sym.boundingBox);
            const br = sym.property?.detectedBreak?.type;
            if (br === 'SPACE' || br === 'SURE_SPACE') text += ' ';
            else if (br === 'EOL_SURE_SPACE' || br === 'LINE_BREAK') { text += '\n'; endLine(); }
            else if (br === 'HYPHEN') { text += '-\n'; endLine(); }
          }
        }
        text += '\n';
        endLine();
      }
      const { x, y, w, h } = polyRect(block.boundingBox);
      const cjk = /[\u3040-\u30ff\u4e00-\u9fff\uac00-\ud7af]/.test(text);
      const vertical = cjk && isVertical(lines, h > w * 1.2);
      const nLines = Math.max(1, lines.length);
      out.push({ x, y, w, h, lh: (vertical ? w : h) / nLines, text, vertical, lines });
    }
  }
  return out;
}

// 縦書きか。行(列)の形の多数決で決め、1 文字だけの行しかないなど決まらないときは全体の形で決める
function isVertical(lines, fallback) {
  const n = lines.reduce((s, l) => s + (l.h > l.w * 1.4 ? l.h : l.w > l.h * 1.4 ? -l.w : 0), 0);
  return n ? n > 0 : fallback;
}

function polyRect(bp) {
  const vs = bp?.vertices || [];
  const xs = vs.map((v) => v.x || 0), ys = vs.map((v) => v.y || 0);
  const x = Math.min(...xs), y = Math.min(...ys);
  return { x, y, w: Math.max(...xs) - x, h: Math.max(...ys) - y };
}

// ------------------------------------------------------------ テキスト整形
const CJK_RE = /[\u3000-\u30ff\u3400-\u9fff\uf900-\ufaff\uff00-\uffef\uac00-\ud7af]/;

function cleanText(t, cjkSource) {
  // 英語の I は縦棒と誤認識されやすい。単独の縦棒は、消さずに I とみなす("| HAVE" → "I HAVE")
  let s = cjkSource ? t : t.replace(/(^|\s)\|(?=\s+\p{L}|['’]\p{L})/gu, '$1I');
  s = s.replace(/[|¦_~`^]+/g, ' ');
  if (cjkSource && CJK_RE.test(s)) {
    // 日中韓は文字間・改行の空白を除去(ハングルは単語間スペースを残す)
    s = s.replace(/\n+/g, /[\uac00-\ud7af]/.test(s) ? ' ' : '');
    s = s.replace(/([^\uac00-\ud7af\w])\s+|\s+([^\uac00-\ud7af\w])/g, '$1$2');
  } else {
    // 英語など: 行末ハイフンを結合し、改行は空白に
    s = s.replace(/-\n(?=\w)/g, '').replace(/\n+/g, ' ');
  }
  return s.replace(/\s{2,}/g, ' ').trim();
}

function isMeaningful(t) {
  if (!t) return false;
  const letters = (t.match(/[\p{L}\p{N}]/gu) || []).length;
  if (CJK_RE.test(t)) return letters >= 1 && !/^[ー一二丁三ノ\-・。、]+$/.test(t);
  return letters >= 2;
}

// 近接する文字ブロック(同じ吹き出しの段落)を 1 つにまとめる
// lh = 1 行(縦書きなら 1 列)の太さ。行間がそれ以下なら同じ吹き出しとみなす
function mergeBlocks(blocks, cjkSource) {
  if (blocks.length < 2) return blocks;
  let list = blocks.map((b) => ({ ...b, lh: b.lh || Math.min(b.w, b.h), parts: [b] }));
  let changed = true;
  while (changed) {
    changed = false;
    outer: for (let i = 0; i < list.length; i++) {
      for (let j = i + 1; j < list.length; j++) {
        const a = list[i], b = list[j];
        if (a.vertical !== b.vertical) continue;
        const lh = Math.min(a.lh, b.lh);
        const gx = Math.max(a.x, b.x) - Math.min(a.x + a.w, b.x + b.w); // 負なら重なり
        const gy = Math.max(a.y, b.y) - Math.min(a.y + a.h, b.y + b.h);
        const near = a.vertical
          ? gy < lh * 0.5 && gx < lh * 1.0   // 縦書き: 列が横に並ぶ
          : gx < lh * 0.5 && gy < lh * 1.0;  // 横書き: 行が縦に並ぶ
        if (near) {
          const x = Math.min(a.x, b.x), y = Math.min(a.y, b.y);
          const m = {
            x, y,
            w: Math.max(a.x + a.w, b.x + b.w) - x,
            h: Math.max(a.y + a.h, b.y + b.h) - y,
            vertical: a.vertical,
            lh: Math.max(a.lh, b.lh),
            parts: a.parts.concat(b.parts),
          };
          list.splice(j, 1);
          list[i] = m;
          changed = true;
          break outer;
        }
      }
    }
  }
  return list.map((m) => {
    if (m.parts.length === 1) return m.parts[0];
    // 縦書きは右の列から、横書きは上の行から読む
    const ordered = [...m.parts].sort((p, q) => (m.vertical ? q.x - p.x : p.y - q.y || p.x - q.x));
    const sep = cjkSource && CJK_RE.test(ordered[0].text) ? '' : ' ';
    return {
      x: m.x, y: m.y, w: m.w, h: m.h, vertical: m.vertical,
      lh: Math.min(...ordered.map((p) => p.lh || Math.min(p.w, p.h))),
      lines: ordered.flatMap((p) => (p.lines?.length ? p.lines : [{ x: p.x, y: p.y, w: p.w, h: p.h }])),
      text: ordered.map((p) => p.text).join(sep),
    };
  });
}

// ------------------------------------------------------------ 簡易インペイント
// 文字色に近い画素(+少し膨張)をマスクし、周囲の画素から拡散補間で埋めた画像片を返す
function inpaintLine(ctx, W, H, l, fg) {
  // 文字が明るければ暗い縁取り、暗ければ明るい縁取りを想定
  const lum = 0.299 * fg[0] + 0.587 * fg[1] + 0.114 * fg[2];
  const outline = lum > 150 ? [20, 20, 20] : lum < 90 ? [245, 245, 245] : null;
  const pad = Math.max(3, Math.round(Math.min(l.w, l.h) * 0.25));
  const x0 = Math.max(0, Math.floor(l.x - pad)), y0 = Math.max(0, Math.floor(l.y - pad));
  const x1 = Math.min(W, Math.ceil(l.x + l.w + pad)), y1 = Math.min(H, Math.ceil(l.y + l.h + pad));
  const w = x1 - x0, h = y1 - y0;
  if (w < 4 || h < 4 || w * h > 600000) return null;
  const img = ctx.getImageData(x0, y0, w, h);
  const d = img.data;
  const n = w * h;
  // 文字の画素: 文字色に近い / 内側の矩形の中だけ
  let mask = new Uint8Array(n);
  const ix0 = Math.round(l.x - x0), iy0 = Math.round(l.y - y0), ix1 = ix0 + Math.round(l.w), iy1 = iy0 + Math.round(l.h);
  let cnt = 0;
  const ext = Math.max(3, Math.round(Math.min(l.w, l.h) * 0.08));
  for (let y = Math.max(0, iy0 - ext); y < Math.min(h, iy1 + ext); y++) {
    for (let x = Math.max(0, ix0 - ext); x < Math.min(w, ix1 + ext); x++) {
      const k = (y * w + x) * 4;
      if (Math.hypot(d[k] - fg[0], d[k + 1] - fg[1], d[k + 2] - fg[2]) < 110) { mask[y * w + x] = 1; cnt++; }
      else if (outline && Math.hypot(d[k] - outline[0], d[k + 1] - outline[1], d[k + 2] - outline[2]) < 120) { mask[y * w + x] = 2; }
    }
  }
  if (!cnt) return null;
  // 縁取り色の画素は、文字の画素に(数画素以内で)つながっているものだけ残す
  if (outline) {
    const reach = Math.max(3, Math.round(Math.min(l.w, l.h) * 0.15));
    for (let it = 0; it < reach; it++) {
      let grew = false;
      for (let i = 0; i < n; i++) {
        if (mask[i] !== 2) continue;
        const x = i % w;
        if ((x > 0 && mask[i - 1] === 1) || (x < w - 1 && mask[i + 1] === 1) || mask[i - w] === 1 || mask[i + w] === 1) { mask[i] = 3; grew = true; }
      }
      for (let i = 0; i < n; i++) if (mask[i] === 3) mask[i] = 1;
      if (!grew) break;
    }
    for (let i = 0; i < n; i++) if (mask[i] === 2) mask[i] = 0;
  }
  // 膨張(縁取り・アンチエイリアスも消す)
  const r = Math.max(3, Math.round(Math.min(l.w, l.h) * 0.12));
  for (let it = 0; it < r; it++) {
    const m2 = mask.slice();
    for (let y = 1; y < h - 1; y++) for (let x = 1; x < w - 1; x++) {
      const i = y * w + x;
      if (!mask[i] && (mask[i - 1] || mask[i + 1] || mask[i - w] || mask[i + w])) m2[i] = 1;
    }
    mask = m2;
  }
  // 拡散補間: マスク画素を 4 近傍の平均で繰り返し更新(粗い→細かいの 2 段)
  const f = new Float32Array(n * 3);
  for (let i = 0; i < n; i++) for (let c = 0; c < 3; c++) f[i * 3 + c] = d[i * 4 + c];
  // 初期値: 行ごとに左右の既知画素の線形補間
  for (let y = 0; y < h; y++) {
    let last = -1;
    for (let x = 0; x <= w; x++) {
      const known = x === w || !mask[y * w + x];
      if (!known) continue;
      if (x - last > 1) {
        for (let xx = last + 1; xx < x; xx++) {
          const a = last >= 0 ? last : x, b = x < w ? x : last;
          const t = b === a ? 0 : (xx - a) / (b - a);
          for (let c = 0; c < 3; c++) f[(y * w + xx) * 3 + c] = f[(y * w + a) * 3 + c] * (1 - t) + f[(y * w + b) * 3 + c] * t;
        }
      }
      last = x;
    }
  }
  const idx = [];
  for (let i = 0; i < n; i++) if (mask[i]) idx.push(i);
  for (let it = 0; it < 60; it++) {
    for (const i of idx) {
      const x = i % w, y = (i / w) | 0;
      let sr = 0, sg = 0, sb = 0, k = 0;
      for (const j of [x > 0 ? i - 1 : -1, x < w - 1 ? i + 1 : -1, y > 0 ? i - w : -1, y < h - 1 ? i + w : -1]) {
        if (j < 0) continue;
        sr += f[j * 3]; sg += f[j * 3 + 1]; sb += f[j * 3 + 2]; k++;
      }
      f[i * 3] = sr / k; f[i * 3 + 1] = sg / k; f[i * 3 + 2] = sb / k;
    }
  }
  for (const i of idx) { d[i * 4] = f[i * 3]; d[i * 4 + 1] = f[i * 3 + 1]; d[i * 4 + 2] = f[i * 3 + 2]; d[i * 4 + 3] = 255; }
  // マスク外は透明にして、元画像をそのまま見せる
  for (let i = 0; i < n; i++) if (!mask[i]) d[i * 4 + 3] = 0;
  const c = document.createElement('canvas');
  c.width = w; c.height = h;
  c.getContext('2d').putImageData(img, 0, 0);
  return { url: c.toDataURL('image/png'), x: x0, y: y0, w, h };
}

// ------------------------------------------------------------ 吹き出しの検出
// 文字の周りの背景色の領域を塗りつぶし(flood fill)、外に漏れずに閉じていれば吹き出しとみなす。
// 吹き出し内部に収まる最大の矩形を返す(見つからなければ null)。
function detectBubble(ctx, W, H, b, bg) {
  const L = Math.max(b.w, b.h);
  const ex = L * 0.9 + 8;
  const rx0 = Math.max(0, Math.floor(b.x - ex)), ry0 = Math.max(0, Math.floor(b.y - ex));
  const rx1 = Math.min(W, Math.ceil(b.x + b.w + ex)), ry1 = Math.min(H, Math.ceil(b.y + b.h + ex));
  const rw = rx1 - rx0, rh = ry1 - ry0;
  if (rw < 10 || rh < 10) return null;
  const s = Math.max(1, Math.ceil(Math.max(rw, rh) / 240)); // グリッド 1 マスの画素数
  const gw = Math.ceil(rw / s), gh = Math.ceil(rh / s);
  const d = ctx.getImageData(rx0, ry0, rw, rh).data;

  // 背景色に近いマス
  const TOL = 48;
  const bgLike = new Uint8Array(gw * gh);
  for (let gy = 0; gy < gh; gy++) {
    for (let gx = 0; gx < gw; gx++) {
      const px = Math.min(rw - 1, gx * s + (s >> 1)), py = Math.min(rh - 1, gy * s + (s >> 1));
      const k = (py * rw + px) * 4;
      bgLike[gy * gw + gx] = Math.hypot(d[k] - bg[0], d[k + 1] - bg[1], d[k + 2] - bg[2]) < TOL ? 1 : 0;
    }
  }

  // 文字範囲の中の背景色マスから塗りつぶし開始
  const filled = new Uint8Array(gw * gh);
  const stack = [];
  const cx0 = Math.max(0, Math.floor((b.x - rx0) / s)), cy0 = Math.max(0, Math.floor((b.y - ry0) / s));
  const cx1 = Math.min(gw - 1, Math.floor((b.x + b.w - rx0) / s)), cy1 = Math.min(gh - 1, Math.floor((b.y + b.h - ry0) / s));
  for (let gy = cy0; gy <= cy1; gy++) {
    for (let gx = cx0; gx <= cx1; gx++) {
      const i = gy * gw + gx;
      if (bgLike[i] && !filled[i]) { filled[i] = 1; stack.push(i); }
    }
  }
  if (!stack.length) return null;
  let leaked = false;
  while (stack.length) {
    const i = stack.pop();
    const gx = i % gw, gy = (i / gw) | 0;
    if (gx === 0 || gy === 0 || gx === gw - 1 || gy === gh - 1) { leaked = true; break; }
    for (const j of [i - 1, i + 1, i - gw, i + gw]) {
      if (bgLike[j] && !filled[j]) { filled[j] = 1; stack.push(j); }
    }
  }
  if (leaked) return null; // 閉じていない = 吹き出しではない(絵の上の文字など)

  // 文字そのもの(穴)を埋める: 外周から未塗りマスをたどれないところは内側
  const outside = new Uint8Array(gw * gh);
  const st2 = [];
  for (let gx = 0; gx < gw; gx++) { st2.push(gx, (gh - 1) * gw + gx); }
  for (let gy = 0; gy < gh; gy++) { st2.push(gy * gw, gy * gw + gw - 1); }
  for (const i of st2) outside[i] = 1;
  while (st2.length) {
    const i = st2.pop();
    const gx = i % gw, gy = (i / gw) | 0;
    const nb = [];
    if (gx > 0) nb.push(i - 1);
    if (gx < gw - 1) nb.push(i + 1);
    if (gy > 0) nb.push(i - gw);
    if (gy < gh - 1) nb.push(i + gw);
    for (const j of nb) if (!filled[j] && !outside[j]) { outside[j] = 1; st2.push(j); }
  }

  // 内側マスの中で面積最大の矩形(ヒストグラム法)
  const hist = new Int32Array(gw);
  let best = { area: 0 };
  for (let gy = 0; gy < gh; gy++) {
    for (let gx = 0; gx < gw; gx++) hist[gx] = outside[gy * gw + gx] ? 0 : hist[gx] + 1;
    const st = [];
    for (let gx = 0; gx <= gw; gx++) {
      const hgt = gx < gw ? hist[gx] : 0;
      let start = gx;
      while (st.length && st[st.length - 1][1] >= hgt) {
        const [sx, sh] = st.pop();
        const area = sh * (gx - sx);
        if (area > best.area) best = { area, x: sx, y: gy - sh + 1, w: gx - sx, h: sh };
        start = sx;
      }
      st.push([start, hgt]);
    }
  }
  if (!best.area) return null;
  let r = { x: rx0 + best.x * s, y: ry0 + best.y * s, w: best.w * s, h: best.h * s };
  // 文字の中心を含み、元の文字範囲の 6 割以上の広さがあるときだけ採用
  const tcx = b.x + b.w / 2, tcy = b.y + b.h / 2;
  if (tcx < r.x || tcx > r.x + r.w || tcy < r.y || tcy > r.y + r.h) return null;
  if (r.w * r.h < b.w * b.h * 0.6) return null;
  // 縁から少し内側へ
  const m = Math.min(r.w, r.h) * 0.04 + s;
  r = { x: r.x + m, y: r.y + m, w: r.w - 2 * m, h: r.h - 2 * m };

  // 行の塗りつぶしが吹き出しの枠を越えないように切り詰める関数
  const inside = (gx, gy) => gx >= 0 && gy >= 0 && gx < gw && gy < gh && !outside[gy * gw + gx];
  const clipLine = (l, vertical) => {
    const p = Math.max(1.5, Math.min(l.w, l.h) * 0.2) + s; // 表示側で足される余白ぶん
    const g0 = (v, o) => Math.floor((v - o) / s);
    if (!vertical) {
      let left = -Infinity, right = Infinity;
      const cx = g0(l.x + l.w / 2, rx0);
      for (let gy = g0(l.y, ry0); gy <= g0(l.y + l.h, ry0); gy++) {
        if (!inside(cx, gy)) continue;
        let a = cx, z = cx;
        while (inside(a - 1, gy)) a--;
        while (inside(z + 1, gy)) z++;
        left = Math.max(left, rx0 + a * s);
        right = Math.min(right, rx0 + (z + 1) * s);
      }
      if (!isFinite(left)) return l;
      const x0 = Math.max(l.x, left + p), x1 = Math.min(l.x + l.w, right - p);
      return x1 > x0 ? { ...l, x: x0, w: x1 - x0 } : l;
    }
    let top = -Infinity, bottom = Infinity;
    const cy = g0(l.y + l.h / 2, ry0);
    for (let gx = g0(l.x, rx0); gx <= g0(l.x + l.w, rx0); gx++) {
      if (!inside(gx, cy)) continue;
      let a = cy, z = cy;
      while (inside(gx, a - 1)) a--;
      while (inside(gx, z + 1)) z++;
      top = Math.max(top, ry0 + a * s);
      bottom = Math.min(bottom, ry0 + (z + 1) * s);
    }
    if (!isFinite(top)) return l;
    const y0 = Math.max(l.y, top + p), y1 = Math.min(l.y + l.h, bottom - p);
    return y1 > y0 ? { ...l, y: y0, h: y1 - y0 } : l;
  };
  return { rect: r, clipLine };
}

// ------------------------------------------------------------ 背景色・文字色の推定
function sampleColors(ctx, W, H, b) {
  const pad = Math.max(3, Math.round(Math.min(b.w, b.h) * 0.08));
  const x0 = Math.max(0, Math.floor(b.x - pad)), y0 = Math.max(0, Math.floor(b.y - pad));
  const x1 = Math.min(W, Math.ceil(b.x + b.w + pad)), y1 = Math.min(H, Math.ceil(b.y + b.h + pad));
  const rw = x1 - x0, rh = y1 - y0;
  if (rw < 2 || rh < 2) return { bg: [255, 255, 255], fg: [0, 0, 0], busy: false };
  const d = ctx.getImageData(x0, y0, rw, rh).data;

  // 外周リング(文字ボックスの少し外側)= 背景
  const ring = [];
  const inner = [];
  const ix0 = b.x - x0, iy0 = b.y - y0, ix1 = ix0 + b.w, iy1 = iy0 + b.h;
  const step = Math.max(1, Math.floor(Math.sqrt((rw * rh) / 40000)));
  for (let y = 0; y < rh; y += step) {
    for (let x = 0; x < rw; x += step) {
      const k = (y * rw + x) * 4;
      const px = [d[k], d[k + 1], d[k + 2]];
      if (x < ix0 || x >= ix1 || y < iy0 || y >= iy1) ring.push(px);
      else inner.push(px);
    }
  }
  const src = ring.length >= 8 ? ring : inner;
  const bg = [0, 1, 2].map((c) => median(src.map((p) => p[c])));

  // 背景のばらつき(絵の上の文字かどうか)
  const dev = src.reduce((a, p) => a + dist(p, bg), 0) / src.length;

  // 文字色: 内側で背景から最も離れた画素群の中央値
  let fg = luminance(bg) > 140 ? [0, 0, 0] : [255, 255, 255];
  if (inner.length > 10) {
    const far = inner.map((p) => [dist(p, bg), p]).sort((a, c) => c[0] - a[0]);
    const top = far.slice(0, Math.max(3, Math.floor(far.length * 0.12))).map((e) => e[1]);
    const cand = [0, 1, 2].map((c) => median(top.map((p) => p[c])));
    if (dist(cand, bg) > 90) fg = cand;
  }
  return { bg, fg, busy: dev > 40 };
}

function median(arr) {
  if (!arr.length) return 255;
  const s = Float32Array.from(arr).sort();
  return Math.round(s[Math.floor(s.length / 2)]);
}
const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
const luminance = (c) => 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
