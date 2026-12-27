# Manga Overlay Translator (BETA) Privacy Policy

[日本語](chrome-extension-privacy-policy.md)

Last updated: December 28, 2026

Manga Overlay Translator ("the extension") is a Chrome extension that reads the text in images on web pages and in PDFs, translates it, and overlays the translation in the original position.

## Information the developer receives

None. The extension has no developer-run server, and it includes no usage tracking or advertising.

## Information sent to external services

When you run a translation (or, while "Auto-translate" is on, whenever an image appears), the following information is sent directly from your computer to the service you chose in the settings.

| Service you chose | Information sent |
|---|---|
| DeepL, Google Cloud Translation | The text read from the image and the languages selected |
| Gemini (Google), OpenAI, Claude (Anthropic) | The page image, the text read from it and its position, the preceding translations, the names and manner of speaking of the characters, and the languages selected |
| Google Cloud Vision (if chosen for OCR) | The page image and the language selected |

In every case, your own API key is sent to the service that issued it, for authentication. All of this is sent over HTTPS. How each service handles the information is governed by its own terms and privacy policy.

If Tesseract (the default) is chosen for OCR, text is read on your computer. The first time only, language data is downloaded from jsDelivr (cdn.jsdelivr.net). No images or text are sent, but jsDelivr receives information that accompanies any connection, such as your IP address.

Images and PDFs to be translated may be fetched again from the site that hosts them.

## Information stored on your computer

- Settings and API keys: stored unencrypted in Chrome's storage area for the extension. They are removed when you clear them on the settings page or uninstall the extension.
- Language data: stored so that it does not have to be downloaded again.
- Translations, the characters' manner of speaking, and the URLs of tabs in which PDFs were opened: held temporarily for the extension to work, and removed when you quit Chrome.

## Purpose and limits

The information above is used only to translate and display the text in images. It is not sold, not used for advertising, and not used to determine creditworthiness or for lending purposes. It is not passed to any third party other than the services listed above.

The use of information received from Google APIs will adhere to the Chrome Web Store User Data Policy, including the Limited Use requirements.

## Changes and contact

If this policy changes, this page will be updated, and important changes will also be announced on the extension's store page. For questions, please use the support section of the extension's Chrome Web Store page.
