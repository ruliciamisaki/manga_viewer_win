// 枠線で囲まれた吹き出しを画素単位で見つけ、中の文字を(認識できたかどうかによらず)すべて消す。
// 背景が透ける半透明の吹き出しにも使える。見つからないときは ocr.js の detectBubble に任せる。
/* global dist, median, sampleColors, cleanText, isMeaningful, CJK_RE, getTessWorker */

// 枠と文字の色を「壁」とし、壁でない画素のつながりを 1 枚の画像につき色ごとに調べる
class BubbleFinder {
  constructor(ctx, W, H) {
    this.W = W; this.H = H;
    this.d = ctx.getImageData(0, 0, W, H).data;
    this.layers = [];
  }

  // near=true: color に近い画素が壁(枠と文字が同じ色)。false: color(背景)から遠い画素が壁
  layer(color, tol, near) {
    let l = this.layers.find((o) => o.near === near && dist(o.color, color) < 12 && Math.abs(o.tol - tol) < 12);
    if (!l) {
      l = { color, tol, near, seen: new Int32Array(this.W * this.H), regions: [null] };
      this.layers.push(l);
    }
    return l;
  }

  isWall(l, i) {
    const { d } = this, c = l.color, k = i * 4;
    return ((d[k] - c[0]) ** 2 + (d[k + 1] - c[1]) ** 2 + (d[k + 2] - c[2]) ** 2 < l.tol ** 2) === l.near;
  }

  // 画素 start からつながる範囲。広すぎる・画像の端に届くものは吹き出しではないので null
  region(l, start) {
    if (l.seen[start]) return l.regions[l.seen[start]];
    const { W, H } = this, id = l.regions.length, limit = W * H * 0.3;
    l.regions.push(null);
    const stack = [start], pix = [];
    l.seen[start] = id;
    let x0 = W, y0 = H, x1 = 0, y1 = 0, open = false;
    while (stack.length) {
      const i = stack.pop(), x = i % W, y = (i / W) | 0;
      if (!open) pix.push(i);
      if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y;
      if (x === 0 || y === 0 || x === W - 1 || y === H - 1 || pix.length > limit) open = true;
      for (const j of [x > 0 ? i - 1 : -1, x < W - 1 ? i + 1 : -1, y > 0 ? i - W : -1, y < H - 1 ? i + W : -1]) {
        if (j >= 0 && !l.seen[j] && !this.isWall(l, j)) { l.seen[j] = id; stack.push(j); }
      }
    }
    if (!open) l.regions[id] = this.measure(pix, x0 - 1, y0 - 1, x1 - x0 + 3, y1 - y0 + 3);
    return l.regions[id];
  }

  // 囲まれた範囲の形・色・中にある文字(穴)を調べる。吹き出しらしくなければ null
  measure(pix, x0, y0, w, h) {
    const { W, d } = this;
    if (w < 24 || h < 16) return null;
    const inside = new Uint8Array(w * h); // 1: 背景 2: 穴 0: 外
    for (const i of pix) inside[((i / W | 0) - y0) * w + (i % W) - x0] = 1;
    // 外側をたどり、残りを穴とする
    const out = new Uint8Array(w * h), st = [0];
    out[0] = 1;
    while (st.length) {
      const i = st.pop(), x = i % w, y = (i / w) | 0;
      for (const j of [x > 0 ? i - 1 : -1, x < w - 1 ? i + 1 : -1, y > 0 ? i - w : -1, y < h - 1 ? i + w : -1]) {
        if (j >= 0 && !out[j] && inside[j] !== 1) { out[j] = 1; st.push(j); }
      }
    }
    let solid = 0;
    for (let i = 0; i < w * h; i++) if (!out[i]) { solid++; if (!inside[i]) inside[i] = 2; }
    if (solid < w * h * 0.45) return null;
    // 背景がだいたい一様か(絵のコマそのものを吹き出しとみなさない)
    const step = Math.max(1, Math.floor(pix.length / 4000)), px = [];
    for (let i = 0; i < pix.length; i += step) { const k = pix[i] * 4; px.push([d[k], d[k + 1], d[k + 2]]); }
    const bg = [0, 1, 2].map((c) => median(px.map((p) => p[c])));
    if (px.filter((p) => dist(p, bg) < 70).length < px.length * 0.85) return null;

    // 穴をひとつながりごとに分ける
    const mark = new Uint8Array(w * h), holes = [];
    for (let s = 0; s < w * h; s++) {
      if (inside[s] !== 2 || mark[s]) continue;
      const q = [s], cells = [];
      mark[s] = 1;
      let a = w, b = h, c = 0, e = 0;
      while (q.length) {
        const i = q.pop(), x = i % w, y = (i / w) | 0;
        cells.push(i);
        if (x < a) a = x; if (x > c) c = x; if (y < b) b = y; if (y > e) e = y;
        for (const j of [i - 1, i + 1, i - w, i + w, i - w - 1, i - w + 1, i + w - 1, i + w + 1]) {
          if (inside[j] === 2 && !mark[j]) { mark[j] = 1; q.push(j); }
        }
      }
      holes.push({ x: x0 + a, y: y0 + b, w: c - a + 1, h: e - b + 1, cells });
    }
    return { x: x0, y: y0, w, h, inside, solid, bg, holes, blocks: [] };
  }

  // 文字の範囲 b を囲む吹き出し
  find(b, colors) {
    const { W, H } = this;
    const bx0 = Math.max(0, Math.floor(b.x)), by0 = Math.max(0, Math.floor(b.y));
    const bx1 = Math.min(W, Math.ceil(b.x + b.w)), by1 = Math.min(H, Math.ceil(b.y + b.h));
    const gap = dist(colors.fg, colors.bg);
    const tries = [[colors.fg, Math.min(110, gap * 0.5), true]];
    if (!colors.busy) tries.push([colors.bg, 60, false]);
    for (const t of tries) {
      const l = this.layer(...t);
      // 文字の範囲の中でいちばん多く現れるつながりを選ぶ
      const votes = new Map();
      const step = Math.max(1, Math.floor(Math.min(bx1 - bx0, by1 - by0) / 24));
      let total = 0;
      for (let y = by0; y < by1; y += step) for (let x = bx0; x < bx1; x += step) {
        const i = y * W + x;
        if (this.isWall(l, i)) continue;
        this.region(l, i);
        votes.set(l.seen[i], (votes.get(l.seen[i]) || 0) + 1);
        total++;
      }
      const [id, n] = [...votes].sort((p, q) => q[1] - p[1])[0] || [];
      const r = id && l.regions[id];
      if (!r || n < total * 0.6 || b.w * b.h < r.solid * 0.04) continue;
      if (!this.text(r, b.lh || Math.min(b.w, b.h))) continue;
      r.layer = l;
      return r;
    }
    return null;
  }

  // 穴のうち文字とみなすもの。絵のような大きな塊が目立つ範囲は吹き出しではない
  text(r, lh) {
    const big = (o) => o.h > lh * 3 && o.w > lh * 3;
    const area = (list) => list.reduce((s, o) => s + o.cells.length, 0);
    const letters = r.holes.filter((o) => !big(o));
    if (area(r.holes.filter(big)) > r.solid * 0.1 || !letters.length || area(letters) > r.solid * 0.6) return null;
    r.letters = letters;
    r.lh = lh;
    return letters;
  }

  // すでに見つかった吹き出しと同じ枠の色で、文字を 1 つも読めなかった吹き出しを探す
  others(found) {
    const out = [];
    const { W, H } = this;
    for (const l of new Set(found.map((r) => r.layer))) {
      const like = found.filter((r) => r.layer === l);
      const lhs = like.map((r) => r.lh), lh = median(lhs);
      const used = new Set(found);
      for (let y = 4; y < H; y += 8) for (let x = 4; x < W; x += 8) {
        const i = y * W + x;
        if (l.seen[i] || this.isWall(l, i)) continue;
        const r = this.region(l, i);
        if (!r || used.has(r)) continue;
        used.add(r);
        if (r.w < lh * 3 || r.h < lh * 1.5 || !like.some((o) => dist(o.bg, r.bg) < 60)) continue;
        const t = this.text(r, lh);
        if (t && t.filter((o) => o.h > lh * 0.25 && o.h < lh * 1.6).length >= 3) { r.layer = l; out.push(r); }
      }
    }
    return out;
  }

  // 文字だけを黒、ほかを白にした画像(読み直し用)
  letterImage(r, scale) {
    const c = document.createElement('canvas');
    c.width = r.w; c.height = r.h;
    const g = c.getContext('2d'), img = g.createImageData(r.w, r.h), { d, W } = this, o = img.data;
    const near = this.grown(r, 2);
    const fg = [0, 1, 2].map((k) => median(r.letters.flatMap((t) => t.cells.filter((_, n) => n % 5 === 0).map((i) => d[((r.y + (i / r.w | 0)) * W + r.x + i % r.w) * 4 + k]))));
    const len = Math.max(1, dist(fg, r.bg));
    for (let i = 0; i < r.w * r.h; i++) {
      let v = 255;
      if (near[i]) {
        const k = ((r.y + (i / r.w | 0)) * W + r.x + i % r.w) * 4;
        // 背景色から文字色へどれだけ寄っているか(縁の濃淡を残すと読みやすい)
        const t = [0, 1, 2].reduce((s, n) => s + (d[k + n] - r.bg[n]) * (fg[n] - r.bg[n]), 0) / (len * len);
        v = 255 * (1 - Math.max(0, Math.min(1, (t - 0.15) / 0.7)));
      }
      o[i * 4] = o[i * 4 + 1] = o[i * 4 + 2] = v; o[i * 4 + 3] = 255;
    }
    g.putImageData(img, 0, 0);
    const pad = 20, big = document.createElement('canvas');
    big.width = r.w * scale + pad * 2; big.height = r.h * scale + pad * 2;
    const bg = big.getContext('2d');
    bg.fillStyle = '#fff'; bg.fillRect(0, 0, big.width, big.height);
    bg.imageSmoothingQuality = 'high';
    bg.drawImage(c, pad, pad, r.w * scale, r.h * scale);
    return big;
  }

  // 文字の画素を n 画素ぶん太らせたもの。吹き出しの外へは出ない
  grown(r, n) {
    const { w, h, inside } = r;
    let mask = new Uint8Array(w * h), edge = [];
    for (const t of r.letters) for (const i of t.cells) { mask[i] = 1; edge.push(i); }
    for (let it = 0; it < n; it++) {
      const next = [];
      for (const i of edge) for (const j of [i - 1, i + 1, i - w, i + w]) if (inside[j] && !mask[j]) { mask[j] = 1; next.push(j); }
      edge = next;
    }
    return mask;
  }

  // 文字を消した画像片。文字の画素だけを、周りの背景からなめらかに補う
  erase(r) {
    const { W, d } = this, { w, h, inside } = r;
    const mask = this.grown(r, Math.max(2, Math.round(r.lh * 0.1)));
    const at = (i) => ((r.y + (i / w | 0)) * W + r.x + i % w) * 4;
    const f = new Float32Array(w * h * 3), idx = [];
    for (let y = 0; y < h; y++) {
      let last = -1;
      for (let x = 0; x < w; x++) {
        const i = y * w + x;
        if (!inside[i]) { last = -1; continue; }
        if (!mask[i]) { const k = at(i); for (let c = 0; c < 3; c++) f[i * 3 + c] = d[k + c]; last = x; continue; }
        idx.push(i);
        let z = x + 1;
        while (z < w && inside[y * w + z] && mask[y * w + z]) z++;
        const right = z < w && inside[y * w + z] ? at(y * w + z) : -1;
        const left = last >= 0 ? at(y * w + last) : -1;
        for (let c = 0; c < 3; c++) {
          const a = left >= 0 ? d[left + c] : right >= 0 ? d[right + c] : r.bg[c];
          const b = right >= 0 ? d[right + c] : a;
          const from = last >= 0 ? last : x;
          f[i * 3 + c] = a + (b - a) * (z > from ? (x - from) / (z - from) : 0);
        }
      }
    }
    for (let it = 0, n = idx.length > 200000 ? 20 : 60; it < n; it++) {
      for (const i of idx) {
        let k = 0, s0 = 0, s1 = 0, s2 = 0;
        for (const j of [i - 1, i + 1, i - w, i + w]) {
          if (!inside[j]) continue;
          s0 += f[j * 3]; s1 += f[j * 3 + 1]; s2 += f[j * 3 + 2]; k++;
        }
        if (k) { f[i * 3] = s0 / k; f[i * 3 + 1] = s1 / k; f[i * 3 + 2] = s2 / k; }
      }
    }
    const c = document.createElement('canvas');
    c.width = w; c.height = h;
    const g = c.getContext('2d'), img = g.createImageData(w, h);
    for (const i of idx) { for (let n = 0; n < 3; n++) img.data[i * 4 + n] = f[i * 3 + n]; img.data[i * 4 + 3] = 255; }
    g.putImageData(img, 0, 0);
    return { url: c.toDataURL('image/png'), x: r.x, y: r.y, w, h };
  }

  // 吹き出しの内側に収まる最大の矩形(しっぽや丸みを避ける)
  rect(r) {
    const s = Math.max(1, Math.ceil(Math.max(r.w, r.h) / 300));
    const gw = Math.floor(r.w / s), gh = Math.floor(r.h / s), hist = new Int32Array(gw);
    let best = { area: 0 };
    for (let y = 0; y < gh; y++) {
      const st = [];
      for (let x = 0; x <= gw; x++) {
        if (x < gw) hist[x] = r.inside[y * s * r.w + x * s] ? hist[x] + 1 : 0;
        const hgt = x < gw ? hist[x] : 0;
        let start = x;
        while (st.length && st[st.length - 1][1] >= hgt) {
          const [sx, sh] = st.pop(), area = sh * (x - sx);
          if (area > best.area) best = { area, x: sx, y: y - sh + 1, w: x - sx, h: sh };
          start = sx;
        }
        st.push([start, hgt]);
      }
    }
    const m = Math.min(best.w, best.h) * s * 0.03 + s;
    return { x: r.x + best.x * s + m, y: r.y + best.y * s + m, w: best.w * s - 2 * m, h: best.h * s - 2 * m };
  }
}

// 吹き出しの各高さで、中心から左右へ均等に使える幅
function shapeOf(r, cx) {
  const rows = Math.min(120, r.h), half = [];
  const x = Math.round(cx - r.x);
  for (let n = 0; n < rows; n++) {
    let least = Infinity;
    for (let y = Math.floor(n * r.h / rows); y < Math.floor((n + 1) * r.h / rows); y++) {
      let k = -1;
      while (x - k - 1 >= 0 && x + k + 1 < r.w && r.inside[y * r.w + x - k - 1] && r.inside[y * r.w + x + k + 1]) k++;
      least = Math.min(least, Math.max(0, k));
    }
    half.push(least);
  }
  return { top: r.y, bottom: r.y + r.h, half };
}

const boxOf = (list) => {
  const x = Math.min(...list.map((o) => o.x)), y = Math.min(...list.map((o) => o.y));
  return { x, y, w: Math.max(...list.map((o) => o.x + o.w)) - x, h: Math.max(...list.map((o) => o.y + o.h)) - y };
};

// 認識した文字を吹き出しごとにまとめる。戻り値の block.region が吹き出し。
// tessLang があれば、読み残しのある吹き出しを Tesseract で読み直す
async function groupByBubble(finder, ctx, blocks, tessLang, cjk) {
  const { W, H } = finder, out = [], found = [];
  for (const b of blocks) {
    const colors = sampleColors(ctx, W, H, b);
    const r = finder.find(b, colors);
    if (!r) { out.push(b); continue; }
    if (!r.blocks.length) found.push(r);
    r.fg = r.fg || colors.fg;
    r.blocks.push(b);
  }
  for (const r of found) {
    // 2 つの吹き出しがつながっていると、文字のかたまりが離れて並ぶ。そのときは 1 つにしない
    const far = r.blocks.some((a) => r.blocks.some((b) => a !== b && !a.vertical
      && Math.max(a.x, b.x) - Math.min(a.x + a.w, b.x + b.w) > Math.max(a.lh, b.lh) * 2
      && Math.min(a.y + a.h, b.y + b.h) > Math.max(a.y, b.y)));
    if (far) { out.push(...r.blocks); r.skip = true; continue; }
    const vertical = r.blocks[0].vertical;
    const parts = [...r.blocks].sort((p, q) => (vertical ? q.x - p.x : p.y - q.y || p.x - q.x));
    const sep = cjk && CJK_RE.test(parts[0].text) ? '' : ' ';
    out.push({ ...boxOf(r.letters), lh: median(parts.map((p) => p.lh)), text: parts.map((p) => p.text).join(sep), vertical, region: r, lines: parts.flatMap((p) => p.lines || [p]) });
  }
  if (!tessLang) return out;

  const horizontal = !/_vert/.test(tessLang) && !out.some((b) => b.vertical);
  if (!horizontal) return out;
  const good = found.filter((r) => !r.skip);
  const worker = await getTessWorker(tessLang);
  await worker.setParameters({ tessedit_pageseg_mode: '6' }); // ひとかたまりの文章
  try {
    for (const b of out) if (b.region && missed(b.region, b.lines) > 0.06) {
      const again = await reread(finder, worker, b.region, cjk);
      if (again && again.letters >= letterCount(b.text)) Object.assign(b, { text: again.text, lh: again.lh });
    }
    for (const r of good.length ? finder.others(good) : []) {
      // 読めた文字と重なるもの(ほかの色で見つけた同じ吹き出しなど)は、二重に訳さない
      const t = boxOf(r.letters);
      if (out.some((b) => Math.min(b.x + b.w, t.x + t.w) - Math.max(b.x, t.x) > t.w * 0.2 && Math.min(b.y + b.h, t.y + t.h) - Math.max(b.y, t.y) > t.h * 0.2)) continue;
      const got = await reread(finder, worker, r, cjk);
      if (!got || got.letters < 3 || got.conf < 65) continue;
      r.fg = good.find((o) => o.layer === r.layer).fg;
      out.push({ ...boxOf(r.letters), lh: got.lh, text: got.text, vertical: false, region: r, lines: [] });
    }
  } finally {
    await worker.setParameters({ tessedit_pageseg_mode: '3' });
  }
  return out;
}

const letterCount = (t) => (t.match(/[\p{L}\p{N}]/gu) || []).length;

// 文字のうち、認識した行の外にあるものの割合
function missed(r, lines) {
  let all = 0, lost = 0;
  for (const o of r.letters) {
    const cx = o.x + o.w / 2, cy = o.y + o.h / 2;
    all += o.cells.length;
    if (!lines.some((l) => cx > l.x - 2 && cx < l.x + l.w + 2 && cy > l.y - 2 && cy < l.y + l.h + 2)) lost += o.cells.length;
  }
  return lost / Math.max(1, all);
}

async function reread(finder, worker, r, cjk) {
  const scale = Math.max(1, Math.min(4, 44 / r.lh));
  const { data } = await worker.recognize(finder.letterImage(r, scale), {}, { blocks: true, text: false, hocr: false, tsv: false });
  const lines = (data.blocks || []).flatMap((b) => b.paragraphs || []).flatMap((p) => p.lines || []);
  const kept = lines.map((l) => ({ h: l.bbox.y1 - l.bbox.y0, words: (l.words || []).filter((w) => w.confidence >= 40 && w.text.trim()) })).filter((l) => l.words.length);
  const text = cleanText(kept.map((l) => l.words.map((w) => w.text).join(' ')).join('\n'), cjk);
  if (!isMeaningful(text)) return null;
  const words = kept.flatMap((l) => l.words);
  return { text, letters: letterCount(text), conf: words.reduce((s, w) => s + w.confidence, 0) / words.length, lh: median(kept.map((l) => l.h)) / scale };
}
