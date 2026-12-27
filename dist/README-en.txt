Manga Translation Viewer

* Starting
Double-click MangaViewer.exe. No installation is needed.
Keep everything in this folder together.
Open images, folders, archives and PDFs by dropping them on the window or from the File menu.

* Language of the screen
The screen is in Japanese when Windows is in Japanese, and in English otherwise.
To change it, go to View > Settings > View and controls > Language.

* Getting ready to translate
In View > Settings, choose the translation method and service, and enter an API key.
- Standard translation (sentence by sentence)
  DeepL (default)
  Google Cloud Translation (Basic): a Google Cloud key with the Cloud Translation API enabled
- Speaker-aware translation (AI looks at the page and matches each speaker's voice)
  Gemini: a key made in Google AI Studio. Content sent on the free tier is used to improve Google's products.
  OpenAI (ChatGPT) / Claude: you pay for what you use. You need an API key, which is separate from a monthly subscription.
  All of these send the page image, as well as the text, to the service you choose.
Text recognition uses Tesseract.js by default (free, runs on this PC).
If you switch to Google Cloud Vision, the page image is sent to Google.
If a line was missed, only that part is sent once more (that page then counts as two uses).
In either case, the recognized text is sent to the translation service you choose.
API keys are saved as plain text in MangaViewer-settings.toml. Do not give the whole folder to someone else.
Translation needs the Microsoft Edge WebView2 Runtime (included with Windows 11).

* Controls
Right-to-left books: right-click for the next page, left-click for the previous one (the other way round for left-to-right)
Left / Right        Previous / next page
Home / End          First / last page
Wheel               Up for next, down for previous (can be reversed or turned off in Settings)
Drag                Move a page that does not fit
T                   Translate / stop / show the original
F11 / Enter         Full screen (Esc to leave)
Ctrl+O / Ctrl+S     Open / save

* File list
Show or hide the list on the left with the button to the left of the first-page button.
Images                      Click to show
Folders, archives, PDFs     Double-click to open. ".." goes up one folder
Ctrl+click / Shift+click / Ctrl+A (over the list)    Select several
The list is only for viewing. It cannot move or delete files, and does not accept drag and drop.
Thumbnails are kept in the thumbnail-cache folder. Set the size limit or clear them in Settings > File list.

* Saving translated images
File > Save translated image            Saves the pages on screen under a name you choose
File > Save translated images in bulk   Saves the images selected in the list that are marked "T", with text added to the name
Translations are kept until you close the program or change the translation settings
(for archives and PDFs, until you open something else).

* Supported formats
Images: JPEG / PNG / GIF / BMP / WebP / TIFF / HEIC / AVIF and more, plus the Japanese formats MAG / Pi / PIC
        (Susie plug-ins can also be set up in Settings)
Archives: ZIP / RAR / 7z / LZH (including cbz / cbr / cb7)
PDF

* Files
engine\                Text recognition and drawing
pdfium.dll             Shows PDFs
WebView2Loader.dll     Calls WebView2
rgv-susie32/64.exe     Calls Susie plug-ins
licenses\              Licenses
thumbnail-cache\       Thumbnails (created automatically; safe to delete)
