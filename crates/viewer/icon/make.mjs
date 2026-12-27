// 3 つの SVG（大・小・16px 専用）から app.ico を作る。
// 使い方: node crates/viewer/icon/make.mjs（playwright と Chromium が必要）
import { createRequire } from "node:module";
import { readFileSync, writeFileSync } from "node:fs";
const { chromium } = createRequire(import.meta.url)("playwright");

const here = new URL("./", import.meta.url);
const sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256];
const browser = await chromium.launch();
const pngs = [];
for (const size of sizes) {
  const svg = readFileSync(new URL(size === 16 ? "icon-16.svg" : size <= 40 ? "icon-small.svg" : "icon-large.svg", here), "utf8");
  const page = await browser.newPage({ viewport: { width: size, height: size } });
  await page.setContent(`<style>body{margin:0}svg{display:block;width:${size}px;height:${size}px}</style>${svg}`);
  pngs.push(await page.screenshot({ omitBackground: true }));
  await page.close();
}
await browser.close();

// ICO: 見出し 6 バイト、1 枚ごとに 16 バイトの目次、そのあとに PNG を並べる
const head = Buffer.alloc(6 + 16 * sizes.length);
head.writeUInt16LE(1, 2);
head.writeUInt16LE(sizes.length, 4);
let offset = head.length;
sizes.forEach((size, i) => {
  const at = 6 + 16 * i;
  head.writeUInt8(size % 256, at); // 256 は 0 と書く決まり
  head.writeUInt8(size % 256, at + 1);
  head.writeUInt16LE(1, at + 4);
  head.writeUInt16LE(32, at + 6);
  head.writeUInt32LE(pngs[i].length, at + 8);
  head.writeUInt32LE(offset, at + 12);
  offset += pngs[i].length;
});
writeFileSync(new URL("app.ico", here), Buffer.concat([head, ...pngs]));
