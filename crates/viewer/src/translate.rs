//! ページの翻訳。OCR → 翻訳 → 訳文の描画を別スレッドで行い、重ねる画像を返す。

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use image::codecs::{jpeg::JpegEncoder, png};
use image::{ExtendedColorType, ImageEncoder};
use mtl_core::speaker::{self, Model};
use mtl_core::{api, claude, gemini, openai};
use mtl_core::job::{Jobs, Ticket};
use mtl_core::protocol::{Command, Style};
use rgv_core::RgbaImage;

use crate::book::PageSource;
use crate::engine::{Engine, CANCELLED};
use crate::settings::{OcrEngine, Settings, TranslateApi};
use ui_text::{t, tf};

/// 認識に回す画像の長い方の辺の上限。これより大きいと、時間ばかりかかって精度は上がらない。
const MAX_SIDE: u32 = 4096;
/// 話者識別翻訳で AI に見せる画像の長い方の辺。人物と吹き出しが分かれば足りる
const SPEAKER_SIDE: u32 = 2048;
/// Gemini の応答を待つ時間。これを過ぎたら軽いモデルに替える
const GEMINI_TIMEOUT: Duration = Duration::from_secs(60);
/// OpenAI と Claude の応答を待つ時間。代わりのモデルには替えないので長めにする
const SPEAKER_TIMEOUT: Duration = Duration::from_secs(120);
/// 選んだモデルが応答しないときの代わり
const GEMINI_FALLBACK: &str = "gemini-3.5-flash-lite";
/// 代わりに替えた後、選んだモデルを次に試すまでの時間。ページごとに待たされるのを防ぐ
const GEMINI_REST: Duration = Duration::from_secs(10 * 60);

pub struct Input {
    pub source: PageSource,
    pub image: Arc<RgbaImage>,
    /// 画面での表示幅（物理ピクセル）
    pub display_width: u32,
}

pub enum Event {
    Page {
        source: PageSource,
        /// 重ねる透明 PNG。文字が無ければ None
        result: Result<Option<Vec<u8>>, String>,
    },
    Finished,
}

/// 訳した文の控え。同じ文を訳し直して API の文字数を無駄にしないため。
type Memo = Arc<Mutex<HashMap<(TranslateApi, String, String, String), String>>>;

/// 話者識別翻訳の訳と、本の中で引き継ぐ人物の口調。
/// 訳は前後の文脈で変わるので、文ごとではなくページごとに控える。回数や料金を無駄にしないため。
#[derive(Default)]
struct SpeakerState {
    pages: HashMap<SpeakerPage, Vec<String>>,
    context: speaker::Context,
    /// 応答しなかった Gemini のモデルと、その時刻
    resting: Option<(String, Instant)>,
}

impl SpeakerState {
    fn is_resting(&self, model: &str) -> bool {
        self.resting.as_ref().is_some_and(|(m, t)| m == model && t.elapsed() < GEMINI_REST)
    }
}

#[derive(PartialEq, Eq, Hash)]
struct SpeakerPage {
    source: PageSource,
    model: String,
    langs: (String, String),
    texts: Vec<String>,
}

/// 翻訳のスレッドが共有するもの
#[derive(Clone, Default)]
struct Shared {
    memo: Memo,
    speaker: Arc<Mutex<SpeakerState>>,
}

pub struct Translator {
    jobs: Jobs,
    engine: Engine,
    shared: Shared,
    tx: Sender<(Ticket, Event)>,
    rx: Receiver<(Ticket, Event)>,
    running: bool,
}

impl Translator {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self { jobs: Jobs::default(), engine: Engine::default(), shared: Shared::default(), tx, rx, running: false }
    }

    /// 別の本を開いたとき。前の本の人物の口調を持ち込まない
    pub fn forget_characters(&mut self) {
        let resting = self.shared.speaker.lock().unwrap().resting.clone();
        self.shared.speaker = Arc::new(Mutex::new(SpeakerState { resting, ..Default::default() }));
    }

    /// 選んだモデルの代わりを使っているときの断り書き
    pub fn note(&self, s: &Settings) -> Option<String> {
        let name = |id: &str| gemini::MODELS.iter().find(|m| m.0 == id).map_or(id, |m| m.1.get()).split(['（', '(']).next().unwrap_or_default().trim().to_string();
        let on = s.translate_api == TranslateApi::Gemini && self.shared.speaker.lock().unwrap().is_resting(&s.gemini_model);
        on.then(|| tf!("{} が応答しないため、{} で翻訳しています", "{} is not responding, so {} is translating instead", name(&s.gemini_model), name(GEMINI_FALLBACK)))
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// 実行中の翻訳を即座にやめる。
    pub fn cancel(&mut self) {
        if self.running {
            self.jobs.cancel();
            self.engine.abort();
            self.running = false;
        }
    }

    pub fn start(&mut self, inputs: Vec<Input>, settings: Settings, ctx: eframe::egui::Context) {
        self.cancel();
        self.running = true;
        let ticket = self.jobs.start();
        let (engine, shared, tx) = (self.engine.clone(), self.shared.clone(), self.tx.clone());
        std::thread::spawn(move || {
            for input in inputs {
                let result = translate(&engine, &shared, &ticket, &input, &settings);
                if ticket.is_cancelled() {
                    return;
                }
                let _ = tx.send((ticket.clone(), Event::Page { source: input.source, result }));
                ctx.request_repaint();
            }
            let _ = tx.send((ticket, Event::Finished));
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self) -> Option<Event> {
        while let Ok((ticket, ev)) = self.rx.try_recv() {
            if ticket.is_cancelled() {
                continue;
            }
            if matches!(ev, Event::Finished) {
                self.running = false;
            }
            return Some(ev);
        }
        None
    }
}

fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ID: AtomicU64 = AtomicU64::new(1);
    ID.fetch_add(1, Ordering::Relaxed)
}

fn translate(engine: &Engine, shared: &Shared, ticket: &Ticket, input: &Input, s: &Settings) -> Result<Option<Vec<u8>>, String> {
    let check = || if ticket.is_cancelled() { Err(CANCELLED.get().to_string()) } else { Ok(()) };
    let (w, h, rgb) = flatten(&input.image, MAX_SIDE);
    let mut png = Vec::new();
    png::PngEncoder::new_with_quality(&mut png, png::CompressionType::Fast, png::FilterType::Up)
        .write_image(&rgb, w, h, ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    check()?;

    let hint = api::SOURCE_LANGS.iter().find(|l| l.0 == s.source_lang).and_then(|l| l.3);
    let vision_response = match s.ocr_engine {
        OcrEngine::Tesseract => None,
        OcrEngine::Vision => {
            // 1 回の送信量に上限があるので JPEG で送る
            let jpg = jpeg(w, h, &rgb, 92)?;
            Some(api::vision_annotate(api::VISION_ENDPOINT, &s.vision_key, &jpg, hint)?)
        }
    };

    let id = next_id();
    let ocr = Command::Ocr {
        id,
        image: format!("data:image/png;base64,{}", BASE64.encode(&png)),
        tess_lang: vision_response.is_none().then(|| api::tess_lang(&s.source_lang, s.vertical_ja).to_string()),
        vision_response,
        cjk: api::is_cjk(&s.source_lang),
        english: ui_text::english(),
    };
    let mut found = engine.call(ticket, id, &ocr)?;
    // Vision が行を読み落としたところだけを、もう一度送る。失敗しても 1 回目の結果で続ける
    if let Some(again) = found.again.take() {
        let vision_response = again
            .split_once(',')
            .and_then(|(_, b)| BASE64.decode(b).ok())
            .and_then(|jpg| api::vision_annotate(api::VISION_ENDPOINT, &s.vision_key, &jpg, hint).ok());
        found = engine.call(ticket, id, &Command::More { id, vision_response })?;
    }
    let texts = found.texts.unwrap_or_default();
    let result = if texts.is_empty() {
        Ok(None)
    } else {
        let translated = match s.translate_api {
            a if a.is_speaker() => {
                let areas = found.areas.unwrap_or_default();
                by_speaker(&shared.speaker, ticket, input, &texts, &areas, s)
            }
            _ => by_line(&shared.memo, &texts, s),
        };
        translated.and_then(|t| draw(engine, ticket, id, t, input.display_width, s)).map(Some)
    };
    engine.post(&Command::Drop { id });
    result
}

fn jpeg(w: u32, h: u32, rgb: &[u8], quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality).write_image(rgb, w, h, ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
    Ok(out)
}

/// ページ全体を AI に見せて訳す。
fn by_speaker(
    state: &Mutex<SpeakerState>,
    ticket: &Ticket,
    input: &Input,
    texts: &[String],
    areas: &[[u32; 4]],
    s: &Settings,
) -> Result<Vec<String>, String> {
    let page = SpeakerPage {
        source: input.source.clone(),
        model: s.model().into(),
        langs: (s.source_lang.clone(), s.target_lang.clone()),
        texts: texts.to_vec(),
    };
    let (mut context, resting) = {
        let st = state.lock().unwrap();
        if let Some(t) = st.pages.get(&page) {
            return Ok(t.clone());
        }
        (st.context.clone(), s.translate_api == TranslateApi::Gemini && st.is_resting(&s.gemini_model))
    };
    let (w, h, rgb) = flatten(&input.image, SPEAKER_SIDE);
    let jpg = jpeg(w, h, &rgb, 85)?;
    let lines: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(i, t)| speaker::Line { text: t.clone(), area: areas.get(i).copied().unwrap_or_default() })
        .collect();
    let endpoint = endpoint(s);
    let mut ask = |model: &str| {
        // ページを移っていたら、回数を使わずにやめる
        if ticket.is_cancelled() {
            return Err(CANCELLED.get().to_string().into());
        }
        let (endpoint, key) = (&*endpoint, s.translate_key());
        let m: Box<dyn Model> = match s.translate_api {
            TranslateApi::OpenAi => Box::new(openai::OpenAi { endpoint, key, model, timeout: SPEAKER_TIMEOUT }),
            TranslateApi::Claude => Box::new(claude::Claude { endpoint, key, model, timeout: SPEAKER_TIMEOUT }),
            _ => Box::new(gemini::Gemini { endpoint, key, model, timeout: GEMINI_TIMEOUT }),
        };
        speaker::translate(&*m, &jpg, &lines, (&s.source_lang, &s.target_lang), &mut context)
    };
    let got = if resting {
        ask(GEMINI_FALLBACK)?
    } else {
        match ask(s.model()) {
            Err(e) if e.unavailable && s.translate_api == TranslateApi::Gemini && s.gemini_model != GEMINI_FALLBACK => {
                state.lock().unwrap().resting = Some((s.gemini_model.clone(), Instant::now()));
                ask(GEMINI_FALLBACK)?
            }
            r => r?,
        }
    };
    // 途中でページを移っても、届いた訳は控えておく（戻ったときに使える）
    let mut st = state.lock().unwrap();
    st.context = context;
    st.pages.insert(page, got.clone());
    Ok(got)
}

/// DeepL と Google 翻訳。文ごとに訳す。
fn by_line(memo: &Memo, texts: &[String], s: &Settings) -> Result<Vec<String>, String> {
    let key = |t: &String| (s.translate_api, s.source_lang.clone(), s.target_lang.clone(), t.clone());
    let mut missing: Vec<String> = {
        let m = memo.lock().unwrap();
        texts.iter().filter(|t| !m.contains_key(&key(t))).cloned().collect()
    };
    missing.sort();
    missing.dedup();
    if !missing.is_empty() {
        let call = match s.translate_api {
            TranslateApi::Google => api::google_translate,
            _ => api::deepl_translate,
        };
        let got = call(&endpoint(s), s.translate_key(), &missing, &s.source_lang, &s.target_lang)?;
        memo.lock().unwrap().extend(missing.iter().map(key).zip(got));
    }
    let m = memo.lock().unwrap();
    Ok(texts.iter().map(|t| m.get(&key(t)).cloned().unwrap_or_default()).collect())
}

fn draw(engine: &Engine, ticket: &Ticket, id: u64, translations: Vec<String>, display_width: u32, s: &Settings) -> Result<Vec<u8>, String> {
    let style = Style {
        target_lang: s.target_lang.clone(),
        font_family: s.font_family.clone(),
        fill_opacity: s.fill_opacity,
        display_width,
    };
    let png = engine.call(ticket, id, &Command::Render { id, translations, style })?.png.unwrap_or_default();
    let (_, b64) = png.split_once(',').ok_or(t("訳文の画像を作れませんでした", "Could not draw the translation"))?;
    BASE64.decode(b64).map_err(|e| e.to_string())
}

fn endpoint(s: &Settings) -> String {
    #[cfg(debug_assertions)]
    if let Ok(u) = std::env::var("MTL_TRANSLATE_ENDPOINT") {
        return u; // 試験用の偽サーバー
    }
    match s.translate_api {
        TranslateApi::DeepL => api::deepl_endpoint(&s.deepl_key),
        TranslateApi::Google => api::GOOGLE_ENDPOINT,
        TranslateApi::Gemini => gemini::ENDPOINT,
        TranslateApi::OpenAi => openai::ENDPOINT,
        TranslateApi::Claude => claude::ENDPOINT,
    }
    .to_string()
}

/// 認識用に、大きすぎれば縮め、透明部分は画面と同じ黒に重ねて RGB にする。
fn flatten(img: &RgbaImage, max_side: u32) -> (u32, u32, Vec<u8>) {
    let long = img.width().max(img.height());
    let (w, h, small) = if long > max_side {
        let f = |v: u32| (v as u64 * max_side as u64 / long as u64).max(1) as u32;
        let size = [f(img.width()), f(img.height())];
        (size[0], size[1], crate::layer::resize(img, size))
    } else {
        (img.width(), img.height(), None)
    };
    let (w, h, px) = match &small {
        Some(px) => (w, h, px.as_slice()),
        None => (img.width(), img.height(), img.as_raw()),
    };
    let mut rgb = Vec::with_capacity(px.len() / 4 * 3);
    for p in px.chunks_exact(4) {
        rgb.extend(p[..3].iter().map(|&c| (c as u16 * p[3] as u16 / 255) as u8));
    }
    (w, h, rgb)
}

/// 重ねる PNG を画素に戻す。
pub fn decode_overlay(png: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
    RgbaImage::from_raw(img.width(), img.height(), img.into_raw())
}
