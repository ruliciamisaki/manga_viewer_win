# mtl_core

漫画翻訳ビューアの、画面の作りに依存しない部分です。

- `src/order.rs` 並び替え(6 種類。ファイル名は 2 < 10 の順)
- `src/spread.rs` 1 ページ / 見開きの組、開き方向による左右とクリックの割り当て
- `src/job.rs` ページ移動時の中止
- `src/api.rs` DeepL / Google Cloud Translation / Google Cloud Vision
- `src/gemini.rs` Gemini（話者の推定と口調を合わせた翻訳）
- `src/protocol.rs` 翻訳エンジンとやり取りする JSON
- `engine/` 翻訳エンジン。Chrome 拡張版の OCR・吹き出し検出・背景消し・訳文描画を移植したもの。
  非表示の WebView2 で動かす想定で、結果は元画像と同じ大きさの透明 PNG で返る。言語データは同梱(ダウンロード不要)。

確認: `cargo test`、`node tests/engine_test.mjs <出力フォルダ>`(playwright が必要)
