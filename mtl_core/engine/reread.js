// 認識で読み落とされた行を見つけて、そこだけ読み直す。
// 読み直しても読めない行は、消さずに原文のまま残す(訳文にも無いのに絵から消えるのを防ぐ)。
/* global median, dist, sampleColors, cleanText, isMeaningful, getTessWorker, parseVision, boxOf */

const letterCount = (t) => (t.match(/[\p{L}\p{N}]/gu) || []).length;
const spanOf = (lines) => median(lines.map((l) => Math.min(l.w, l.h))); // 文字の大きさのめやす
const holds = (l, x, y) => x > l.x - 2 && x < l.x + l.w + 2 && y > l.y - 2 && y < l.y + l.h + 2;

// 行の並ぶ向きを v(縦書きなら x)、行に沿う向きを u としてそろえる
const along = (o, vertical) => (vertical ? { u: o.y, ul: o.h, v: o.x, vl: o.w } : { u: o.x, ul: o.w, v: o.y, vl: o.h });
const between = (a0, al, b0, bl) => Math.max(a0, b0) - Math.min(a0 + al, b0 + bl); // 負なら重なり

const outsideLines = (r, lines) => r.letters.filter((o) => !lines.some((l) => holds(l, o.x + o.w / 2, o.y + o.h / 2)));

// 文字のうち、認識した行の外にあるものの割合
function missed(r, lines) {
  const cells = (list) => list.reduce((s, o) => s + o.cells.length, 0);
  return cells(outsideLines(r, lines)) / Math.max(1, cells(r.letters));
}

// 吹き出しの中で、まるごと読み落とされた行。句読点・ふりがな・行の端の 1〜2 字は数えない
function unreadLines(r, lines, vertical) {
  if (!lines.length) return [];
  const em = spanOf(lines);
  const groups = [];
  for (const o of outsideLines(r, lines)) {
    let g = { letters: [o], x: o.x, y: o.y, w: o.w, h: o.h };
    for (let i = groups.length - 1; i >= 0; i--) {
      const a = along(g, vertical), b = along(groups[i], vertical);
      if (between(a.u, a.ul, b.u, b.ul) > em * 0.9 || between(a.v, a.vl, b.v, b.vl) > em * 0.12) continue;
      g = { ...boxOf([g, groups[i]]), letters: g.letters.concat(groups[i].letters) };
      groups.splice(i, 1);
      i = groups.length;
    }
    groups.push(g);
  }
  return groups.filter((g) => {
    const a = along(g, vertical);
    if (a.vl < em * 0.62 || a.ul < em * 1.5) return false;
    const sameRow = lines.some((l) => { const b = along(l, vertical); return -between(a.v, a.vl, b.v, b.vl) > a.vl * 0.5; });
    return !sameRow || a.ul >= em * 3;
  });
}

// 枠を見つけられなかった文章で、行と行の間に文字らしいものが残っているところ
function gapsOf(ctx, W, H, b) {
  const lines = b.lines || [];
  if (lines.length < 2 || !lines.every((l) => l.text)) return [];
  const em = spanOf(lines), fg = sampleColors(ctx, W, H, b).fg;
  const list = [...lines].sort((p, q) => along(p, b.vertical).v - along(q, b.vertical).v);
  const out = [];
  let end = -Infinity;
  for (const l of list) {
    const a = along(l, b.vertical);
    if (a.v - end >= em * 0.9 && end > -Infinity) {
      const g = b.vertical ? { x: end, y: b.y, w: a.v - end, h: b.h } : { x: b.x, y: end, w: b.w, h: a.v - end };
      if (hasInk(ctx, W, H, g, fg, em, b.vertical)) out.push(g);
    }
    end = Math.max(end, a.v + a.vl);
  }
  return out;
}

function hasInk(ctx, W, H, g, fg, em, vertical) {
  const x0 = Math.max(0, Math.round(g.x)), y0 = Math.max(0, Math.round(g.y));
  const w = Math.min(W, Math.round(g.x + g.w)) - x0, h = Math.min(H, Math.round(g.y + g.h)) - y0;
  if (w < 4 || h < 4) return false;
  const d = ctx.getImageData(x0, y0, w, h).data;
  const cols = new Set();
  let n = 0;
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const k = (y * w + x) * 4;
    if (dist([d[k], d[k + 1], d[k + 2]], fg) < 80) { n++; cols.add(vertical ? y : x); }
  }
  // 文字なら、面積の一部だけが文字の色になり、行に沿って長く続く
  return n > w * h * 0.03 && n < w * h * 0.6 && cols.size > em;
}

// ------------------------------------------------------------ 読み直し
// 読み手は jobs: [{ region | rect, em }] を受け取り、同じ順に { lines: [{x,y,w,h,text}], vertical, conf } か null を返す
function rawCrop(finder, ctx, job, scale) {
  const { W, H } = finder, r = job.region || job.rect;
  const x = Math.max(0, Math.round(r.x)), y = Math.max(0, Math.round(r.y));
  const w = Math.min(W, Math.round(r.x + r.w)) - x, h = Math.min(H, Math.round(r.y + r.h)) - y;
  const img = ctx.getImageData(x, y, w, h);
  if (job.region) { // 吹き出しの外の絵と、枠線のにじみを隠す
    const within = (px, py) => px >= 0 && py >= 0 && px < r.w && py < r.h && r.inside[py * r.w + px];
    for (let i = 0; i < w * h; i++) {
      const px = x - r.x + i % w, py = y - r.y + (i / w | 0);
      if (within(px - 3, py) && within(px + 3, py) && within(px, py - 3) && within(px, py + 3)) continue;
      for (let c = 0; c < 3; c++) img.data[i * 4 + c] = r.bg[c];
    }
  }
  const c = document.createElement('canvas');
  c.width = w; c.height = h;
  c.getContext('2d').putImageData(img, 0, 0);
  return { canvas: c, x, y, w: w * scale, h: h * scale };
}

// Tesseract: 1 か所ずつ読む。縦書きの言語データがあれば、横書きと縦書きの両方で読んで良い方を採る
function tessReader(finder, ctx, lang, cjk) {
  return async (jobs) => {
    const worker = await getTessWorker(lang);
    const out = [];
    try {
      for (const job of jobs) {
        const scale = Math.max(1, Math.min(4, 44 / job.em));
        let image, ox, oy;
        const pad = 20;
        if (job.region) {
          image = finder.letterImage(job.region, scale);
          ox = job.region.x; oy = job.region.y;
        } else {
          const t = rawCrop(finder, ctx, job, scale);
          image = document.createElement('canvas');
          image.width = t.w + pad * 2; image.height = t.h + pad * 2;
          const g = image.getContext('2d');
          g.fillStyle = '#fff'; g.fillRect(0, 0, image.width, image.height);
          g.imageSmoothingQuality = 'high';
          g.drawImage(t.canvas, pad, pad, t.w, t.h);
          ox = t.x; oy = t.y;
        }
        let best = null;
        for (const vertical of /_vert/.test(lang) ? [true, false] : [false]) {
          await worker.setParameters({ tessedit_pageseg_mode: vertical ? '5' : '6' }); // ひとかたまりの文章
          const { data } = await worker.recognize(image, {}, { blocks: true, text: false, hocr: false, tsv: false });
          const lines = [], confs = [];
          for (const l of (data.blocks || []).flatMap((b) => b.paragraphs || []).flatMap((p) => p.lines || [])) {
            const words = (l.words || []).filter((w) => w.confidence >= 40 && w.text.trim());
            if (!words.length) continue;
            confs.push(...words.map((w) => w.confidence));
            const { x0, y0, x1, y1 } = l.bbox;
            lines.push({ x: (x0 - pad) / scale + ox, y: (y0 - pad) / scale + oy, w: (x1 - x0) / scale, h: (y1 - y0) / scale, text: words.map((w) => w.text).join(' ') });
          }
          if (!lines.length) continue;
          const conf = confs.reduce((s, c) => s + c, 0) / confs.length;
          const score = letterCount(cleanText(lines.map((l) => l.text).join('\n'), cjk)) * (conf - 30);
          if (!best || score > best.score) best = { lines, vertical, conf, score };
        }
        out.push(best);
      }
    } finally {
      await worker.setParameters({ tessedit_pageseg_mode: '3' });
    }
    return out;
  };
}

// Vision: 読み落としのあった所だけを拡大して 1 枚に並べ、まとめて 1 回だけ送る。
// send(dataUrl) は images:annotate の応答を返す
function visionReader(finder, ctx, send) {
  return async (jobs) => {
    const gap = 60, limit = 2400;
    const tiles = jobs.map((job) => {
      const r = job.region || job.rect;
      return rawCrop(finder, ctx, job, Math.max(0.5, Math.min(3, 48 / job.em, limit / Math.max(r.w, r.h))));
    });
    let x = gap, y = gap, row = 0, width = 0;
    for (const t of tiles) {
      if (x > gap && x + t.w > limit) { x = gap; y += row + gap; row = 0; }
      t.left = x; t.top = y;
      x += t.w + gap; row = Math.max(row, t.h); width = Math.max(width, x);
    }
    const c = document.createElement('canvas');
    c.width = Math.ceil(width); c.height = Math.ceil(y + row + gap);
    const g = c.getContext('2d');
    g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height);
    g.imageSmoothingQuality = 'high';
    for (const t of tiles) g.drawImage(t.canvas, t.left, t.top, t.w, t.h);
    const blocks = parseVision(await send(c.toDataURL('image/jpeg', 0.95)));
    return tiles.map((t) => {
      const k = t.w / t.canvas.width;
      const mine = blocks.filter((b) => holds({ x: t.left, y: t.top, w: t.w, h: t.h }, b.x + b.w / 2, b.y + b.h / 2) && isMeaningful(b.text.trim()));
      if (!mine.length) return null;
      const vertical = mine[0].vertical;
      mine.sort((p, q) => (vertical ? q.x - p.x : p.y - q.y || p.x - q.x));
      const lines = mine.flatMap((b) => b.lines).map((l) => ({ x: (l.x - t.left) / k + t.x, y: (l.y - t.top) / k + t.y, w: l.w / k, h: l.h / k, text: l.text }));
      return { lines, vertical, conf: 100 };
    });
  };
}

// 1 つの文章として返ってきた行のうち、離れた所にあるものを別の文章に分ける(隣や下の吹き出しの文が混ざるのを防ぐ)
function splitFar(b) {
  const lines = (b.lines || []).filter((l) => /[\p{L}\p{N}]/u.test(l.text || ''));
  if (lines.length < 2) return [b];
  const em = spanOf(lines), groups = [];
  for (const l of lines) {
    const a = along(l, b.vertical);
    const near = groups.filter((g) => g.some((o) => { const c = along(o, b.vertical); return between(a.u, a.ul, c.u, c.ul) < 0 && between(a.v, a.vl, c.v, c.vl) < em * 1.8; }));
    groups.push([...near.flat(), l]);
    for (const g of near) groups.splice(groups.indexOf(g), 1);
  }
  if (groups.length < 2) return [b];
  return groups.map((g) => ({ ...b, ...boxOf(g), lh: spanOf(g), lines: lines.filter((l) => g.includes(l)), text: lines.filter((l) => g.includes(l)).map((l) => l.text).join('\n') }));
}

// 行を、読む順で正しい位置に差し込む(もとの行どうしの順は変えない)
function insertLines(b, extra, cjk) {
  const lines = [...b.lines];
  const before = (p, q) => {
    const a = along(p, b.vertical), c = along(q, b.vertical);
    if (-between(a.v, a.vl, c.v, c.vl) > Math.min(a.vl, c.vl) * 0.5) return a.u < c.u;
    return b.vertical ? a.v > c.v : a.v < c.v;
  };
  for (const l of extra) {
    const at = lines.findIndex((o) => before(l, o));
    lines.splice(at < 0 ? lines.length : at, 0, l);
  }
  b.lines = lines;
  b.text = cleanText(lines.map((l) => l.text).join('\n'), cjk);
}

function applyReread(b, got, cjk) {
  const text = cleanText(got.lines.map((l) => l.text).join('\n'), cjk);
  const r = b.region;
  if (missed(r, got.lines) <= missed(r, b.lines) && letterCount(text) >= letterCount(b.text)) {
    Object.assign(b, { text, lines: got.lines, vertical: got.vertical, lh: spanOf(got.lines) });
    return;
  }
  // 全体としては前の方が良いときも、読み落としていた行だけは足す
  if (got.vertical !== !!b.vertical || !b.lines.every((l) => l.text)) return;
  const lost = unreadLines(r, b.lines, b.vertical);
  insertLines(b, got.lines.filter((l) => isMeaningful(cleanText(l.text, cjk)) && lost.some((g) => holds(g, l.x + l.w / 2, l.y + l.h / 2))), cjk);
}

// 輪郭の途切れた吹き出しは、1 回目の認識では隣の吹き出しと混ざったり、縦書きが横書きとして読まれたりする。
// 吹き出しごとに読み直した文 fresh で、枠なし(またはコマの枠だけを見つけた)の文章 blocks のうち重なる行を置き換える
function replaceMixed(blocks, fresh, isPanel, cjk) {
  const lap = (l, t) => Math.max(0, -between(l.x, l.w, t.x, t.w)) * Math.max(0, -between(l.y, l.h, t.y, t.h)) / Math.max(1, l.w * l.h);
  const linesOf = (b) => (b.lines?.length ? b.lines : [b]);
  const loose = blocks.filter((b) => !b.region || isPanel(b.region));
  // 置き換えきれない行(片方の吹き出ししか読めなかったときなど)に重なるものは、二重に訳さないようあきらめる
  let use = fresh.filter((f) => {
    const old = loose.filter((b) => linesOf(b).some((l) => lap(l, f) > 0.1));
    const mixed = old.some((b) => !!b.vertical !== f.vertical || linesOf(b).some((l) => lap(l, f) > 0.1 && lap(l, f.region) < 0.8));
    const had = old.reduce((s, b) => s + letterCount(linesOf(b).filter((l) => lap(l, f) > 0.5).map((l) => l.text || '').join('')), 0);
    return mixed || letterCount(f.text) >= had;
  });
  const covered = (l) => use.reduce((s, f) => s + lap(l, f.region), 0);
  for (let n = -1; n !== use.length;) {
    n = use.length;
    use = use.filter((f) => !loose.some((b) => linesOf(b).some((l) => lap(l, f) > 0.1 && covered(l) < 0.5)));
  }
  for (const b of loose) {
    const rest = linesOf(b).filter((l) => covered(l) < 0.5);
    if (rest.length === linesOf(b).length) continue;
    const text = cleanText(rest.map((l) => l.text || '').join('\n'), cjk);
    blocks.splice(blocks.indexOf(b), 1, ...(isMeaningful(text) ? [{ ...b, ...boxOf(rest), lines: rest, text }] : []));
  }
  blocks.push(...use);
}

/**
 * blocks(吹き出しごとにまとめた後)の読み落としを read で読み直し、足りない行・吹き出しを足す。
 * read: tessReader か visionReader の戻り値。 strict: 通信のたびに料金がかかるので、行ごと抜けたときだけ読み直す
 * ignore: 読めたが訳さないと決めた所(記号だけの吹き出しなど)
 */
async function readMissed(finder, ctx, blocks, found, read, { cjk, strict, ignore = [] }) {
  const { W, H } = finder;
  const covers = (list, t) => list.some((b) => Math.min(b.x + b.w, t.x + t.w) - Math.max(b.x, t.x) > t.w * 0.2 && Math.min(b.y + b.h, t.y + t.h) - Math.max(b.y, t.y) > t.h * 0.2);
  const missing = finder.others(found, !strict), closed = missing.filter((r) => r.layer.reach);
  // 途切れた吹き出しがいくつも入っている、ずっと広い所は、吹き出しではなくコマの枠
  const isPanel = (p) => {
    const area = p.layer?.reach ? 0 : closed.filter((r) => holds(p, r.x + r.w / 2, r.y + r.h / 2)).reduce((sum, r) => sum + r.solid, 0);
    return area > 0 && area < p.solid * 0.5;
  };
  const jobs = [];
  for (const b of blocks) {
    if (b.region) {
      if (isPanel(b.region) || !b.lines.length) continue;
      if (unreadLines(b.region, b.lines, b.vertical).length || (!strict && missed(b.region, b.lines) > 0.06)) jobs.push({ b, region: b.region, em: spanOf(b.lines) });
      continue;
    }
    const gaps = gapsOf(ctx, W, H, b);
    if (!gaps.length) continue;
    const em = spanOf(b.lines), e = em * 0.8;
    jobs.push({ b, gaps, em, rect: { x: b.x - e, y: b.y - e, w: b.w + e * 2, h: b.h + e * 2 } });
  }
  for (const r of missing) {
    if (isPanel(r)) continue;
    const t = boxOf(r.letters);
    // 読めた文字と重なるもの(ほかの色で見つけた同じ吹き出しなど)は、二重に訳さない。
    // 輪郭の途切れた吹き出しだけは、枠なしやコマごとで読めた文章と重なっても読み直す(replaceMixed)
    if (!covers(r.layer.reach ? blocks.filter((b) => b.region && !isPanel(b.region)) : blocks, t) && !covers(ignore, t) && !covers(jobs.filter((j) => !j.b).map((j) => boxOf(j.region.letters)), t)) jobs.push({ region: r, em: r.lh });
  }
  const fresh = [];
  if (jobs.length) {
    let results = [];
    try {
      results = await read(jobs);
    } catch (e) {
      console.warn('読み直しに失敗しました:', e); // 1 回目の結果だけで続ける
    }
    results.forEach((got, i) => {
      const { b, region, gaps } = jobs[i];
      if (!got) return;
      if (b?.region) { applyReread(b, got, cjk); return; }
      if (b) {
        if (got.vertical !== !!b.vertical) return;
        insertLines(b, got.lines.filter((l) => isMeaningful(cleanText(l.text, cjk)) && gaps.some((g) => holds(g, l.x + l.w / 2, l.y + l.h / 2))), cjk);
        return;
      }
      const text = cleanText(got.lines.map((l) => l.text).join('\n'), cjk);
      if (!isMeaningful(text) || letterCount(text) < (cjk ? 2 : 3) || got.conf < (region.alike ? 65 : 75)) return;
      if (!region.fg) region.fg = found.find((o) => o.layer === region.layer)?.fg || region.layer.color;
      (region.layer.reach ? fresh : blocks).push({ ...boxOf(region.letters), lh: spanOf(got.lines), text, vertical: got.vertical, region, lines: got.lines });
    });
    replaceMixed(blocks, fresh, isPanel, cjk);
  }
  // それでも読めなかった行
  for (const b of [...blocks]) {
    if (b.region) {
      const lost = unreadLines(b.region, b.lines, b.vertical);
      if (lost.length) keepUnread(b, lost);
    } else {
      const gaps = gapsOf(ctx, W, H, b);
      if (gaps.length) blocks.splice(blocks.indexOf(b), 1, ...splitAt(b, gaps, cjk));
    }
  }
}

// 読めなかった行を消さずに残し、訳文は残りの場所のうちいちばん広い所に置く
function keepUnread(b, lost) {
  const r = b.region, keep = new Set(lost.flatMap((g) => g.letters));
  r.letters = r.letters.filter((o) => !keep.has(o));
  Object.assign(b, boxOf(r.letters));
  const v = b.vertical, start = v ? r.x : r.y, size = v ? r.w : r.h;
  const bands = [];
  let from = 0;
  for (const g of lost.map((o) => along(o, v)).sort((p, q) => p.v - q.v)) {
    bands.push([from, g.v - start - 2]);
    from = Math.max(from, g.v + g.vl - start + 2);
  }
  bands.push([from, size]);
  // 枠に近い端は狭いので、広さは面積で比べる
  const area = ([p, q]) => {
    let n = 0;
    for (let i = 0; i < r.w * r.h; i++) { const k = v ? i % r.w : (i / r.w) | 0; if (k >= p && k < q && r.inside[i]) n++; }
    return n;
  };
  const [p, q] = bands.map((s) => [s, area(s)]).sort((m, n) => n[1] - m[1])[0][0];
  r.room = r.inside.map((c, i) => { const k = v ? i % r.w : (i / r.w) | 0; return k >= p && k < q ? c : 0; });
}

// 枠のない文章は、読めなかった行を境に分ける(訳文が原文に重ならないように)
function splitAt(b, gaps, cjk) {
  const part = (l) => gaps.filter((g) => along(g, b.vertical).v < along(l, b.vertical).v).length;
  const groups = new Map();
  for (const l of b.lines) groups.set(part(l), [...(groups.get(part(l)) || []), l]);
  return [...groups.values()].map((lines) => ({ ...b, ...boxOf(lines), lines, text: cleanText(lines.map((l) => l.text).join('\n'), cjk) })).filter((p) => isMeaningful(p.text));
}
