# Manga Overlay Translator (BETA) プライバシーポリシー

[English](chrome-extension-privacy-policy.en.md)

最終更新日: 2026年12月27日

Manga Overlay Translator(以下「本拡張機能」)は、ウェブページや PDF の画像に含まれる文字を読み取り、翻訳して元の位置に重ねて表示する Chrome 拡張機能です。

## 開発者が受け取る情報

ありません。本拡張機能は開発者のサーバーを持たず、利用状況の計測や広告も行いません。

## 外部のサービスへ送る情報

翻訳を実行したとき(「自動翻訳」をオンにしている間は、画像が表示されたとき)、利用者が設定で選んだサービスへ、次の情報を利用者の PC から直接送ります。

| 選んだサービス | 送る情報 |
|---|---|
| DeepL、Google Cloud Translation | 画像から読み取った文字、言語の指定 |
| Gemini(Google)、OpenAI、Claude(Anthropic) | ページの画像、読み取った文字とその位置、直前までの訳文、登場人物の呼び名と口調、言語の指定 |
| Google Cloud Vision(OCR に選んだ場合) | ページの画像、言語の指定 |

いずれの場合も、認証のために利用者自身の API キーを、そのキーを発行したサービスへ送ります。通信は HTTPS で行います。送った情報の扱いは、各サービスの規約とプライバシーポリシーに従います。

OCR に Tesseract(既定)を選んでいる場合、文字の読み取りは PC の中で行います。初回だけ、言語データを jsDelivr(cdn.jsdelivr.net)から受け取ります。その際、画像や文字は送りませんが、IP アドレスなど通信に伴う情報は jsDelivr に伝わります。

翻訳する画像や PDF は、掲載元のサイトから取得し直すことがあります。

## PC の中に保存する情報

- 設定と API キー: Chrome の拡張機能用の保存領域に、暗号化せずに保存します。設定画面で消すか、本拡張機能を削除すると消えます。
- 言語データ: 次回から受け取らずに済むよう保存します。
- 訳文、登場人物の口調、PDF を開いたタブの URL: 動作のために一時的に持ち、Chrome を終了すると消えます。

## 利用目的と制限

上記の情報は、画像の文字を翻訳して表示する目的だけに使います。販売、広告、信用調査や融資の判断には使わず、上に挙げたサービス以外の第三者には渡しません。

The use of information received from Google APIs will adhere to the Chrome Web Store User Data Policy, including the Limited Use requirements.

## 変更と問い合わせ

内容を変えるときは、このページを更新し、重要な変更は拡張機能の掲載ページでもお知らせします。問い合わせは、Chrome ウェブストアの掲載ページのサポート欄からお願いします。
