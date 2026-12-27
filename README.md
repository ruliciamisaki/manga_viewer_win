# 漫画翻訳ビューア（Windows版）

フォルダ・圧縮ファイル（ZIP / RAR / 7z / LZH）・PDF の漫画を表示し、セリフの翻訳を元の位置に重ねる Windows 用の画像ビューアです。Rust で書いています。

- 文字認識: Tesseract.js（既定、PC 内で処理）/ Google Cloud Vision
- 翻訳: DeepL / Google Cloud Translation（Basic）
- 話者識別翻訳（話している人物を推定して口調を合わせる）: Gemini / OpenAI / Claude
- ファイル一覧（サムネイル付き）、翻訳済画像の保存・一括保存
- 画面は日本語と英語（初めは Windows の表示言語に合わせ、設定で選べます）
- 画像形式: JPEG / PNG / GIF / BMP / WebP / TIFF / HEIC / AVIF などのほか、国産の MAG / Pi / PIC。Susie プラグインにも対応

使い方は [dist/README.txt](dist/README.txt)（[English](dist/README-en.txt)）、作り方は [BUILD.txt](BUILD.txt) にあります。

**API キーについて**: キーは実行ファイルと同じ場所の `MangaViewer-settings.toml` にそのまま保存されます。このファイルは `.gitignore` で除いてあります。リポジトリに入れないでください。
