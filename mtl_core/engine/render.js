// ------------------------------------------------------------ 訳文の描画(Chrome 拡張版の src/viewer.js から移植)
const loadImg = (src) => new Promise((res, rej) => {
  const im = new Image();
  im.onload = () => res(im);
  im.onerror = rej;
  im.src = src;
});

// 元画像と同じ大きさの透明な canvas に、消し跡と訳文だけを描く
async function drawTranslation(W, H, blocks, s) {
  const c = document.createElement('canvas');
  c.width = W; c.height = H;
  const ctx = c.getContext('2d');
  const k = W / Math.max(1, s.displayWidth || W); // 画面上の 1px が画像の何 px か
  const opacity = Number(s.fillOpacity) || 1;
  const verticalTarget = /^(JA|ZH-HANT)$/.test(s.targetLang);
  const rgba = (col, a = 1) => `rgba(${col[0]},${col[1]},${col[2]},${a})`;

  for (const b of blocks) {
    if (!b.translation) continue;
    const vertical = b.vertical && verticalTarget;
    // 1) 元の文字を消す(行ごと)
    for (const l of b.lines?.length ? b.lines : [b]) {
      if (l.patch) {
        ctx.drawImage(await loadImg(l.patch), l.px * W, l.py * H, l.pw * W, l.ph * H);
        continue;
      }
      const lw = l.w * W, lh = l.h * H;
      const pad = Math.max(1.5 * k, Math.min(lw, lh) * 0.2);
      ctx.save();
      if (b.busy) ctx.filter = `blur(${1.5 * k}px)`;
      ctx.fillStyle = rgba(l.bg || b.bg, opacity);
      ctx.beginPath();
      ctx.roundRect(l.x * W - pad, l.y * H - pad, lw + 2 * pad, lh + 2 * pad, (b.busy ? 10 : 6) * k);
      ctx.fill();
      ctx.restore();
    }

    // 2) 訳文の範囲
    let x, y, w, h;
    if (b.bubble) {
      x = b.bubble.x * W; y = b.bubble.y * H; w = b.bubble.w * W; h = b.bubble.h * H;
    } else {
      x = b.x * W; y = b.y * H; w = b.w * W; h = b.h * H;
      if (b.vertical && !vertical && h > w * 1.3) {
        const nw = Math.min(h * 0.75, w * 2.2, W);
        x = Math.max(0, Math.min(W - nw, x - (nw - w) / 2));
        w = nw;
      }
      const pad = Math.max(2 * k, Math.min(w, h) * 0.04);
      x -= pad; y -= pad; w += pad * 2; h += pad * 2;
    }

    // 3) 文字サイズと配置
    const linePx = (b.lh || 0) * W;
    const maxPx = linePx ? Math.max(10 * k, linePx * (b.bubble ? 1.25 : 1.1)) : 48 * k;
    const font = (px) => `700 ${px}px ${s.fontFamily}`;
    const fit = fitText(ctx, b.translation, w - 2 * k, h - 2 * k, vertical, maxPx, font, 6 * k);
    ctx.save();
    ctx.font = font(fit.px);
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.lineJoin = 'round';
    ctx.strokeStyle = rgba(b.bg, 0.95);
    ctx.lineWidth = fit.px * (b.bubble ? 0.14 : 0.3);
    ctx.fillStyle = rgba(b.fg);
    const cx = x + w / 2, cy = y + h / 2;
    const glyphs = [];
    if (!vertical) {
      const lh = fit.px * 1.18;
      fit.lines.forEach((t, i) => glyphs.push([t, cx, cy + (i - (fit.lines.length - 1) / 2) * lh]));
    } else {
      const colW = fit.px * 1.18;
      const maxLen = Math.max(...fit.lines.map((t) => [...t].length));
      const top = cy - (maxLen * fit.px) / 2;
      fit.lines.forEach((t, i) => {
        const colX = cx + ((fit.lines.length - 1) / 2 - i) * colW;
        [...t].forEach((ch, j) => glyphs.push([ch, colX, top + (j + 0.5) * fit.px]));
      });
    }
    for (const [t, gx, gy] of glyphs) ctx.strokeText(t, gx, gy);
    for (const [t, gx, gy] of glyphs) ctx.fillText(t, gx, gy);
    ctx.restore();
  }
  return c;
}

// 行頭に来てはいけない文字(禁則)
const NO_START = new Set([...'、。，．,.!?！？・：；:;ー～…‥」』）］｝〕〉》】)]}ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ︑︒︶﹂﹄︰']);
// 縦書き用の字形
const VERT = { 'ー': '︱', '～': '︴', '…': '︙', '‥': '︰', '、': '︑', '。': '︒', '「': '﹁', '」': '﹂', '『': '﹃', '』': '﹄', '（': '︵', '）': '︶', '(': '︵', ')': '︶', '【': '︻', '】': '︼', '〔': '︹', '〕': '︺', '―': '︱', '-': '︱', '!': '！', '?': '？' };

// 箱に収まる最大のフォントサイズと、そのときの行(縦書きなら列)を二分探索で求める
function fitText(ctx, text, w, h, vertical, maxPx, font, minPx) {
  const t = vertical ? [...text].map((ch) => VERT[ch] || ch).join('') : text;
  let lo = minPx, hi = Math.max(minPx + 2, Math.min(maxPx, vertical ? w : h));
  let best = wrap(ctx, t, w, h, vertical, lo, font);
  for (let i = 0; i < 10; i++) {
    const mid = (lo + hi) / 2;
    const r = wrap(ctx, t, w, h, vertical, mid, font);
    if (r.fits) { lo = mid; best = r; } else hi = mid;
  }
  return best;
}

function wrap(ctx, text, w, h, vertical, px, font) {
  ctx.font = font(px);
  if (vertical) {
    const perCol = Math.max(1, Math.floor(h / px));
    const lines = breakUnits([...text.replace(/\s+/g, '')], perCol, (s) => [...s].length);
    return { px, lines, fits: lines.length * px * 1.18 <= w + 0.5 };
  }
  // 英単語(と直後の句読点)はひとかたまり、日中韓の文字は 1 文字ずつ
  const units = text.trim().match(/[\p{Script=Latin}\p{N}'’\-]+[.,!?:;)\]"”]*|\s+|./gsu) || [];
  const measure = (s) => ctx.measureText(s).width;
  const lines = breakUnits(units, w, measure, true);
  const fits = lines.length * px * 1.18 <= h + 0.5 && lines.every((l) => measure(l) <= w + 0.5);
  return { px, lines, fits };
}

// units を limit に収まるように行へ詰める(禁則文字は前の行へ追い込む)
function breakUnits(units, limit, measure, spaced = false) {
  const lines = [];
  let cur = '';
  for (const u of units) {
    if (spaced && /^\s+$/.test(u)) { if (cur) cur += ' '; continue; }
    const next = cur + u;
    if (!cur.trim() || measure(next.trimEnd()) <= limit || NO_START.has(u)) { cur = next; continue; }
    lines.push(cur.trimEnd());
    cur = u;
  }
  if (cur.trim()) lines.push(cur.trimEnd());
  return lines.length ? lines : [''];
}
