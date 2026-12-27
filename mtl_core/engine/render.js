/* global budouxJa */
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

  // 1) 元の文字を消す(行ごと)。先にすべて消す(後から消すと、隣の訳文まで消してしまう)
  for (const b of blocks) {
    if (!b.translation) continue;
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
  }

  for (const b of blocks) {
    if (!b.translation) continue;
    const vertical = b.vertical && verticalTarget;
    // 2) 訳文の範囲
    let x, y, w, h, widthAt = null;
    if (b.bubble && b.shape && !vertical) {
      // 吹き出しの形がわかるとき: 中心の上下の範囲で、行ごとに使える幅を変える
      const { top, bottom, half } = b.shape;
      const cy = (b.bubble.y + b.bubble.h / 2) * H, room = Math.min(cy - top * H, bottom * H - cy) * 0.94;
      w = Math.max(...half) * 2 * W; h = room * 2;
      x = (b.bubble.x + b.bubble.w / 2) * W - w / 2; y = cy - room;
      const row = (v) => Math.floor(((cy + v) / H - top) / (bottom - top) * half.length);
      widthAt = (from, to) => {
        let m = Infinity;
        for (let i = row(from); i <= row(to - 0.01); i++) m = Math.min(m, half[i] ?? 0);
        return m * 2 * W;
      };
    } else if (b.bubble) {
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
    const fit = fitText(ctx, b.translation, w - 2 * k, h - 2 * k, vertical, maxPx, font, 6 * k, widthAt);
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

// 日本語を文節に分ける(行の途中で語が切れないように)。英単語の間でも折り返せるように空白でも分ける
function phrases(text) {
  if (!/[\u3040-\u30ff]/.test(text)) return null;
  const out = [];
  for (const p of budouxJa.parse(text).flatMap((s) => s.split(/(\s+)/)).filter(Boolean)) {
    // 仮名 1 字だけの文節や、小さい仮名で始まる文節は、分け誤り
    const last = out[out.length - 1];
    if (last && (/^[\u3040-\u30ff]$/.test(last) || NO_START.has(p[0]))) out[out.length - 1] += p;
    else out.push(p);
  }
  return out;
}

// 長い文節を、さらに語に分ける
const wordSplitter = new Intl.Segmenter('ja', { granularity: 'word' });
function shorter(units) {
  return units.flatMap((u) => {
    if (u.length < 7) return [u];
    const out = [];
    for (const { segment: s } of wordSplitter.segment(u)) {
      const last = out[out.length - 1];
      const join = last && (/^[\u3040-\u309f]$/.test(s) || NO_START.has(s[0]) || !/[\p{L}\p{N}]/u.test(s) || /[「『（(]$/.test(last)
        || (/[\u30a0-\u30ff]$/.test(last) && /^[\u30a0-\u30ff]/.test(s)));
      if (join) out[out.length - 1] += s; else out.push(s);
    }
    return out;
  });
}

// 行頭に来てはいけない文字(禁則)
const NO_START = new Set([...'、。，．,.!?！？・：；:;ー～…‥」』）］｝〕〉》】)]}ぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ︑︒︶﹂﹄︰']);
// 縦書き用の字形
const VERT = { 'ー': '︱', '～': '︴', '…': '︙', '‥': '︰', '、': '︑', '。': '︒', '「': '﹁', '」': '﹂', '『': '﹃', '』': '﹄', '（': '︵', '）': '︶', '(': '︵', ')': '︶', '【': '︻', '】': '︼', '〔': '︹', '〕': '︺', '―': '︱', '-': '︱', '!': '！', '?': '？' };

// 箱に収まる最大のフォントサイズと、そのときの行(縦書きなら列)を求める。
// widthAt(上端, 下端) があれば、箱の代わりに、その高さで使える幅(吹き出しの形)に合わせる
function fitText(ctx, text, w, h, vertical, maxPx, font, minPx, widthAt) {
  if (vertical) {
    const t = [...text].map((ch) => VERT[ch] || ch).join('');
    return largest((px) => wrapVertical(t, w, h, px), minPx, Math.min(maxPx, w));
  }
  const t = text.trim();
  const measure = (s) => ctx.measureText(s).width;
  const free = t.match(/[\p{Script=Latin}\p{N}'’\-]+[.,!?:;)\]"”]*|\s+|./gsu) || [];
  const fit = (units) => largest((px) => {
    ctx.font = font(px);
    return wrapHorizontal(units, w, h, px, measure, widthAt);
  }, minPx, Math.min(maxPx, h));
  const loose = fit(free);
  const units = phrases(t);
  if (!units) return loose;
  // 文節、語の順に、切れ目のよい折り返しを選ぶ。字がひどく小さくなるときだけ、語の途中でも折り返す
  for (const [u, least] of [[units, 0.85], [shorter(units), 0.7]]) {
    const r = fit(u);
    if (r.fits && r.px >= loose.px * least) return r;
  }
  return loose;
}

function largest(attempt, minPx, maxPx) {
  let lo = minPx, hi = Math.max(minPx + 2, maxPx);
  const top = attempt(hi);
  if (top.fits) return top;
  let best = attempt(lo);
  for (let i = 0; i < 10; i++) {
    const mid = (lo + hi) / 2;
    const r = attempt(mid);
    if (r.fits) { lo = mid; best = r; } else hi = mid;
  }
  return best;
}

function wrapVertical(text, w, h, px) {
  const lines = breakUnits([...text.replace(/\s+/g, '')], () => Math.max(1, Math.floor(h / px)), (s) => [...s].length);
  return { px, lines, fits: lines.length * px * 1.18 <= w + 0.5 };
}

// できるだけ少ない行数で収め、行の長さをそろえる(最後の行に 1〜2 字だけ残さない)
function wrapHorizontal(units, w, h, px, measure, widthAt) {
  const lh = px * 1.18;
  const rows = Math.max(1, Math.floor((h + 0.5) / lh));
  const attempt = (n, scale) => {
    const limit = (i) => (widthAt ? widthAt((i - n / 2) * lh, (i + 1 - n / 2) * lh) - px * 0.9 : w) * scale;
    const lines = breakUnits(units, limit, measure, true);
    return { px, lines, fits: lines.length <= n && lines.every((l, i) => measure(l) <= limit(i) + 0.5) };
  };
  for (let n = 1; n <= rows; n++) {
    let best = attempt(n, 1);
    if (!best.fits || best.lines.length !== n) continue;
    for (let i = 0, lo = 1 / n, hi = 1; i < 7; i++) {
      const mid = (lo + hi) / 2, r = attempt(n, mid);
      if (r.fits && r.lines.length === n) { hi = mid; best = r; } else lo = mid;
    }
    return best;
  }
  return { ...attempt(rows, 1), fits: false };
}

// units を、行ごとの上限 limit(行番号) に収まるように詰める(禁則文字は前の行へ追い込む)
function breakUnits(units, limit, measure, spaced = false) {
  const lines = [];
  let cur = '';
  for (const u of units) {
    if (spaced && /^\s+$/.test(u)) { if (cur) cur += ' '; continue; }
    const next = cur + u;
    if (!cur.trim() || measure(next.trimEnd()) <= limit(lines.length) || NO_START.has(u)) { cur = next; continue; }
    lines.push(cur.trimEnd());
    cur = u;
  }
  if (cur.trim()) lines.push(cur.trimEnd());
  return lines.length ? lines : [''];
}
