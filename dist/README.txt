漫画翻訳ビューア

■ 起動
MangaViewer.exe をダブルクリックします。インストールは要りません。
このフォルダの中身は、まとめて同じ場所に置いておいてください。
画像・フォルダ・圧縮ファイル・PDF は、ウィンドウへのドロップか「ファイル」メニューで開きます。

■ 翻訳の準備
「表示 → 設定」で翻訳に使うサービスを選び、APIキーを入れてください。
・DeepL（既定）
・Google Cloud Translation（Basic）: Google Cloud で Cloud Translation API を有効にしたキー
・Gemini: 話している人物を推定し、口調を合わせて訳す。Google AI Studio で作ったキー
  ページの画像も Google へ送られます。無料枠で送った内容は、Google の製品の改善に使われます。
文字認識は Tesseract.js（無料・PC内で処理）が既定です。
Google Cloud Vision に切り替えると、ページの画像が Google へ送られます。
どちらの場合も、読み取った文は、選んだ翻訳サービスへ送られます。
APIキーは MangaViewer-settings.toml にそのまま保存されます。フォルダごと人に渡さないでください。
翻訳には Microsoft Edge WebView2 ランタイムが要ります（Windows 11 には初めから入っています）。

■ 操作
右開き: 右クリックで次、左クリックで前（左開きは逆）
← / →             前 / 次のページ
Home / End         最初 / 最後
ホイール           上で次、下で前（設定で反転・無効）
ドラッグ           はみ出したページを動かす
T                  翻訳 / 中止 / 原文に戻す
F11 / Enter        全画面（Esc で戻る）
Ctrl+O / Ctrl+S    開く / 保存

■ 対応形式
画像: JPEG / PNG / GIF / BMP / WebP / TIFF / HEIC / AVIF などのほか、国産の MAG / Pi / PIC
      （Susie プラグインも設定で指定できます）
圧縮: ZIP / RAR / 7z / LZH（cbz / cbr / cb7 を含む）
PDF

■ ファイル
engine\                文字認識と描画の部品
pdfium.dll             PDF の表示
WebView2Loader.dll     WebView2 の呼び出し
rgv-susie32/64.exe     Susie プラグインの呼び出し
licenses\              各ライセンス
