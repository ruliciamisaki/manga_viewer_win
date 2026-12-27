// アプリ本体(Rust)との窓口。非表示の WebView2 の中で動く。
//
// 受信: { id, cmd: 'ocr', image, tessLang | visionResponse, cjk, english }
//         → { id, ok, width, height, texts: [...], areas: [[上, 左, 下, 右], ...] }   areas は幅と高さを 1000 とした位置
//       { id, cmd: 'render', translations: [...], style: { targetLang, fontFamily, fillOpacity, displayWidth } }
//         → { id, ok, png }   元画像と同じ大きさの透明 PNG(data URL)
//       { id, cmd: 'drop' }   そのページの結果を捨てる
//       { cmd: 'abort' }      実行中の処理をすべて即座に止める
// 送信: 上記の応答と、準備完了時の { event: 'ready' }
// 画面の言語でのエラーの文。ocr の命令で届いた言語を使う
let uiEnglish = false;
const uiText = (ja, en) => (uiEnglish ? en : ja);

(() => {
  const pages = new Map(); // id -> { width, height, blocks }
  let epoch = 0;
  let cancelAll = () => {};
  let cancelled = null;
  const arm = () => { cancelled = new Promise((_, rej) => { cancelAll = () => rej(new Error(uiText('中止しました', 'Stopped'))); }); cancelled.catch(() => {}); };
  arm();

  async function ocr(m) {
    const mine = epoch;
    uiEnglish = !!m.english;
    const { blocks, width, height } = await runOcr({ dataUrl: m.image, engine: m.visionResponse ? 'vision' : 'tesseract', ...m });
    if (mine !== epoch) throw new Error(uiText('中止しました', 'Stopped'));
    pages.set(m.id, { width, height, blocks });
    // blocks の位置は画像の幅と高さを 1 とした値
    const per = (v) => Math.max(0, Math.min(1000, Math.round(v * 1000)));
    const areas = blocks.map((b) => [per(b.y), per(b.x), per(b.y + b.h), per(b.x + b.w)]);
    return { width, height, texts: blocks.map((b) => b.text), areas };
  }

  async function render(m) {
    const p = pages.get(m.id);
    if (!p) throw new Error(uiText('OCR の結果がありません', 'There is no text recognition result'));
    const blocks = p.blocks.map((b, i) => ({ ...b, translation: m.translations[i] || '' }));
    const c = await drawTranslation(p.width, p.height, blocks, m.style);
    return { png: c.toDataURL('image/png') };
  }

  async function handle(m) {
    if (m.cmd === 'abort') {
      epoch++;
      abortTesseract();
      cancelAll();
      arm();
      return null;
    }
    if (m.cmd === 'drop') { pages.delete(m.id); return null; }
    const fn = { ocr, render }[m.cmd];
    if (!fn) return { id: m.id, ok: false, error: uiText('不明な命令: ', 'Unknown command: ') + m.cmd };
    try {
      return { id: m.id, ok: true, ...(await Promise.race([fn(m), cancelled])) };
    } catch (e) {
      return { id: m.id, ok: false, error: String(e?.message || e) };
    }
  }

  window.mtlEngine = { handle };
  const host = window.chrome?.webview;
  if (host) {
    host.addEventListener('message', async (ev) => {
      const r = await handle(ev.data);
      if (r) host.postMessage(r);
    });
    host.postMessage({ event: 'ready' });
  }
})();
