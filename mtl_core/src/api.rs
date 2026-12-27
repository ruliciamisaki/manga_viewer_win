//! DeepL・Google Cloud Translation・Google Cloud Vision の呼び出し(どちらも応答を待つので、画面とは別のスレッドで使う)。
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::Duration;
use ui_text::{t, tf, Text};

/// 翻訳元言語: (DeepL のコード, 表示名, Tesseract の言語データ, Vision の言語ヒント)
pub const SOURCE_LANGS: [(&str, Text, &str, Option<&str>); 11] = [
    ("AUTO", Text("自動判別", "Detect automatically"), "eng+jpn", None),
    ("JA", Text("日本語", "Japanese"), "jpn", Some("ja")),
    ("EN", Text("英語", "English"), "eng", Some("en")),
    ("ZH", Text("中国語", "Chinese"), "chi_sim+chi_tra", Some("zh")),
    ("KO", Text("韓国語", "Korean"), "kor", Some("ko")),
    ("FR", Text("フランス語", "French"), "fra", Some("fr")),
    ("DE", Text("ドイツ語", "German"), "deu", Some("de")),
    ("ES", Text("スペイン語", "Spanish"), "spa", Some("es")),
    ("IT", Text("イタリア語", "Italian"), "ita", Some("it")),
    ("PT", Text("ポルトガル語", "Portuguese"), "por", Some("pt")),
    ("RU", Text("ロシア語", "Russian"), "rus", Some("ru")),
];

pub const TARGET_LANGS: [(&str, Text); 12] = [
    ("JA", Text("日本語", "Japanese")),
    ("EN-US", Text("英語(米)", "English (US)")),
    ("EN-GB", Text("英語(英)", "English (UK)")),
    ("ZH-HANS", Text("中国語(簡体)", "Chinese (Simplified)")),
    ("ZH-HANT", Text("中国語(繁体)", "Chinese (Traditional)")),
    ("KO", Text("韓国語", "Korean")),
    ("FR", Text("フランス語", "French")),
    ("DE", Text("ドイツ語", "German")),
    ("ES", Text("スペイン語", "Spanish")),
    ("IT", Text("イタリア語", "Italian")),
    ("PT-BR", Text("ポルトガル語(ブラジル)", "Portuguese (Brazil)")),
    ("RU", Text("ロシア語", "Russian")),
];

/// AI への依頼に書く言語の名前。画面の言語で訳が変わらないよう、いつも同じ名前にする。知らないコードはそのまま返す
pub(crate) fn lang_name(code: &str) -> &str {
    let source = SOURCE_LANGS.iter().map(|l| (l.0, l.1));
    source.chain(TARGET_LANGS).find(|l| l.0 == code).map_or(code, |l| l.1.0)
}

pub fn tess_lang(source: &str, vertical_ja: bool) -> &'static str {
    if source == "JA" && vertical_ja {
        return "jpn+jpn_vert";
    }
    SOURCE_LANGS.iter().find(|l| l.0 == source).unwrap_or(&SOURCE_LANGS[0]).2
}

/// 文字間の空白を詰めるなど、日中韓向けの整形をするか
pub fn is_cjk(source: &str) -> bool {
    matches!(source, "JA" | "ZH" | "KO" | "AUTO")
}

pub fn deepl_endpoint(key: &str) -> &'static str {
    // 無料版のキーは末尾が ":fx"
    if key.trim().ends_with(":fx") {
        "https://api-free.deepl.com/v2/translate"
    } else {
        "https://api.deepl.com/v2/translate"
    }
}

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build()
        .into()
}

const TIMEOUT: Duration = Duration::from_secs(60);

/// DeepL の 1 回の要求に入れられる text は 50 件まで
const DEEPL_BATCH: usize = 50;

pub fn deepl_translate(endpoint: &str, key: &str, texts: &[String], source: &str, target: &str) -> Result<Vec<String>, String> {
    let agent = agent(TIMEOUT);
    let mut out = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(DEEPL_BATCH) {
        let mut body = json!({ "text": chunk, "target_lang": target });
        if source != "AUTO" && !source.is_empty() {
            body["source_lang"] = json!(source);
        }
        let mut res = agent
            .post(endpoint)
            .header("Authorization", &format!("DeepL-Auth-Key {}", key.trim()))
            .content_type("application/json")
            .send(body.to_string())
            .map_err(|e| tf!("DeepL に接続できません: {e}", "Could not connect to DeepL: {e}"))?;
        let status = res.status().as_u16();
        let text = res.body_mut().read_to_string().map_err(|e| tf!("DeepL の応答を読めません: {e}", "Could not read the reply from DeepL: {e}"))?;
        if status != 200 {
            return Err(match status {
                403 => t("DeepL: APIキーが無効です", "DeepL: the API key is not valid").into(),
                456 => t("DeepL: 今月の文字数上限に達しました", "DeepL: this month's character limit has been reached").into(),
                429 => t("DeepL: リクエストが多すぎます。少し待ってください", "DeepL: too many requests. Please wait a moment").into(),
                _ => format!("DeepL: HTTP {status} {}", text.chars().take(120).collect::<String>()),
            });
        }
        let v: Value = serde_json::from_str(&text).map_err(|e| tf!("DeepL の応答が不正です: {e}", "DeepL sent an invalid reply: {e}"))?;
        let got: Vec<String> = v["translations"].as_array().into_iter().flatten().filter_map(|t| t["text"].as_str().map(String::from)).collect();
        if got.len() != chunk.len() {
            return Err(t("DeepL の応答の件数が合いません", "DeepL returned the wrong number of translations").into());
        }
        out.extend(got);
    }
    Ok(out)
}

/// キーを確かめる。今月使った文字数と上限を返す(文字数は消費しない)。
pub fn deepl_usage(key: &str) -> Result<(u64, u64), String> {
    let url = deepl_endpoint(key).replace("/translate", "/usage");
    let mut res = agent(TIMEOUT)
        .get(&url)
        .header("Authorization", &format!("DeepL-Auth-Key {}", key.trim()))
        .call()
        .map_err(|e| tf!("DeepL に接続できません: {e}", "Could not connect to DeepL: {e}"))?;
    match res.status().as_u16() {
        200 => {}
        403 => return Err(t("APIキーが無効です", "The API key is not valid").into()),
        n => return Err(format!("HTTP {n}")),
    }
    let v: Value = res.body_mut().read_json().map_err(|e| tf!("DeepL の応答が不正です: {e}", "DeepL sent an invalid reply: {e}"))?;
    Ok((v["character_count"].as_u64().unwrap_or(0), v["character_limit"].as_u64().unwrap_or(0)))
}

/// API キーで使えるのは Basic (v2) だけ。Advanced (v3) はサービスアカウントが要る。
pub const GOOGLE_ENDPOINT: &str = "https://translation.googleapis.com/language/translate/v2";

const GOOGLE: Text = Text("Google 翻訳", "Google Translate");

/// 1 回の要求に入れられるのは 128 件まで。文字数は 5000 字までが推奨されている
const GOOGLE_BATCH: usize = 128;
const GOOGLE_CHARS: usize = 5000;

/// DeepL の言語コードを Google のものに直す
fn google_lang(code: &str) -> String {
    match code {
        "EN-US" | "EN-GB" => "en".into(),
        "PT-BR" => "pt".into(),
        "ZH" | "ZH-HANS" => "zh-CN".into(),
        "ZH-HANT" => "zh-TW".into(),
        c => c.to_lowercase(),
    }
}

/// 件数と文字数の両方の上限に収まるように分ける
fn google_chunks(texts: &[String]) -> Vec<&[String]> {
    let (mut out, mut start, mut chars) = (vec![], 0, 0);
    for (i, t) in texts.iter().enumerate() {
        let n = t.chars().count();
        if i > start && (i - start == GOOGLE_BATCH || chars + n > GOOGLE_CHARS) {
            out.push(&texts[start..i]);
            (start, chars) = (i, 0);
        }
        chars += n;
    }
    if start < texts.len() {
        out.push(&texts[start..]);
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub message: String,
    /// 時間切れや混雑など、相手側の都合で応答が得られなかった
    pub unavailable: bool,
}

impl From<ApiError> for String {
    fn from(e: ApiError) -> String {
        e.message
    }
}

impl From<String> for ApiError {
    fn from(message: String) -> Self {
        Self { message, unavailable: false }
    }
}

/// 応答の番号・本文・JSON を取り出す。つながらない・時間切れはここでエラーにする。`service` は文に出すサービス名
pub(crate) fn receive(service: &str, res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(u16, String, Value), ApiError> {
    let lost = |what: &str, e: ureq::Error| match e {
        ureq::Error::Timeout(_) => {
            ApiError { message: tf!("{service}: 時間内に応答がありませんでした。混み合っているようです", "{service}: no reply in time. The service seems to be busy"), unavailable: true }
        }
        e => tf!("{service} {what}: {e}", "{service}: {what}: {e}").into(),
    };
    let mut res = res.map_err(|e| lost(t("に接続できません", "could not connect"), e))?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().map_err(|e| lost(t("の応答を読めません", "could not read the reply"), e))?;
    let v = serde_json::from_str(&text).unwrap_or_default();
    Ok((status, text, v))
}

/// 相手の混雑
pub(crate) fn busy(service: &str, status: u16) -> ApiError {
    ApiError { message: tf!("{service}: 混み合っています。少し待ってからお試しください（HTTP {status}）", "{service}: the service is busy. Please try again in a moment (HTTP {status})"), unavailable: true }
}

/// Google の応答を読み、エラーなら理由を画面の言語で返す。
pub(crate) fn google_json(service: &str, res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, ApiError> {
    let (status, text, v) = receive(service, res)?;
    if status == 200 {
        return Ok(v);
    }
    let message = v["error"]["message"].as_str().unwrap_or(&text).to_string();
    let has = |s: &str| text.contains(s);
    let why = if has("API_KEY_INVALID") || message.contains("API key not valid") {
        t("APIキーが無効です", "The API key is not valid")
    } else if has("SERVICE_DISABLED") || has("accessNotConfigured") {
        t("このキーのプロジェクトで API が有効になっていません", "The API is not enabled in this key's project")
    } else if has("API_KEY_SERVICE_BLOCKED") {
        t("このキーは、この API に使えない設定です（キーの「API の制限」を見直してください）", "This key is not allowed to use this API (check the key's \"API restrictions\")")
    } else if status == 429 && has("PerDay") {
        t("1日の回数の上限に達しました。日本時間の午後4〜5時ごろに戻ります。別のモデルなら使えることがあります", "The daily limit has been reached. It resets around midnight Pacific Time. Another model may still work")
    } else if let Some(s) = (status == 429).then(|| retry_seconds(&v)).flatten() {
        return Err(tf!("{service}: 短い間に使いすぎました。あと {s} 秒ほど待ってください", "{service}: too many requests in a short time. Please wait about {s} seconds").into());
    } else if matches!(status, 500 | 503 | 504) {
        return Err(busy(service, status));
    } else if status == 429 || message.contains("Limit Exceeded") {
        t("利用の上限に達しました。少し待つか、割り当てを確かめてください", "The usage limit has been reached. Wait a moment, or check your quota")
    } else {
        return Err(format!("{service}: HTTP {status} {}", message.chars().take(120).collect::<String>()).into());
    };
    Err(format!("{service}: {why}").into())
}

/// 429 の応答にある、待つべき秒数
fn retry_seconds(v: &Value) -> Option<u64> {
    let d = v["error"]["details"].as_array()?.iter().find_map(|d| d["retryDelay"].as_str())?;
    d.trim_end_matches('s').parse::<f64>().ok().map(|s| s.ceil() as u64)
}

pub fn google_translate(endpoint: &str, key: &str, texts: &[String], source: &str, target: &str) -> Result<Vec<String>, String> {
    let agent = agent(TIMEOUT);
    let mut out = Vec::with_capacity(texts.len());
    for chunk in google_chunks(texts) {
        let mut body = json!({ "q": chunk, "target": google_lang(target), "format": "text" });
        if source != "AUTO" && !source.is_empty() {
            body["source"] = json!(google_lang(source));
        }
        let v = google_json(
            GOOGLE.get(),
            agent.post(endpoint).header("X-Goog-Api-Key", key.trim()).content_type("application/json").send(body.to_string()),
        )?;
        let got: Vec<String> =
            v["data"]["translations"].as_array().into_iter().flatten().filter_map(|t| t["translatedText"].as_str().map(String::from)).collect();
        if got.len() != chunk.len() {
            return Err(t("Google 翻訳の応答の件数が合いません", "Google Translate returned the wrong number of translations").into());
        }
        out.extend(got);
    }
    Ok(out)
}

/// キーを確かめる。言語の一覧を取るだけなので、文は送らない。
pub fn google_check(endpoint: &str, key: &str) -> Result<(), String> {
    google_json(GOOGLE.get(), agent(TIMEOUT).get(format!("{endpoint}/languages")).header("X-Goog-Api-Key", key.trim()).call())?;
    Ok(())
}

pub const VISION_ENDPOINT: &str = "https://vision.googleapis.com/v1/images:annotate";

/// 応答の JSON をそのまま返す。解釈と API エラーの判定は engine/ocr.js の parseVision が行う。
pub fn vision_annotate(endpoint: &str, key: &str, image: &[u8], hint: Option<&str>) -> Result<Value, String> {
    let mut req = json!({
        "image": { "content": base64::engine::general_purpose::STANDARD.encode(image) },
        "features": [{ "type": "DOCUMENT_TEXT_DETECTION" }],
    });
    if let Some(h) = hint {
        req["imageContext"] = json!({ "languageHints": [h] });
    }
    let mut res = agent(TIMEOUT)
        .post(endpoint)
        .header("X-Goog-Api-Key", key.trim())
        .content_type("application/json")
        .send(json!({ "requests": [req] }).to_string())
        .map_err(|e| tf!("Google Cloud Vision に接続できません: {e}", "Could not connect to Google Cloud Vision: {e}"))?;
    res.body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_json()
        .map_err(|e| tf!("Google Cloud Vision の応答が不正です: {e}", "Google Cloud Vision sent an invalid reply: {e}"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    /// 要求を順に受けて、決めた応答を返すだけのサーバー
    pub(crate) fn serve(replies: Vec<(u16, String)>) -> (String, thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        let h = thread::spawn(move || {
            let mut seen = vec![];
            for (code, body) in replies {
                let (mut s, _) = l.accept().unwrap();
                let (mut buf, mut tmp) = (Vec::new(), [0u8; 4096]);
                loop {
                    let n = s.read(&mut tmp).unwrap();
                    buf.extend_from_slice(&tmp[..n]);
                    let t = String::from_utf8_lossy(&buf).to_string();
                    if let Some((head, rest)) = t.split_once("\r\n\r\n") {
                        let len = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|v| v.parse::<usize>().ok()));
                        if n == 0 || rest.len() >= len.unwrap_or(0) {
                            seen.push(t);
                            break;
                        }
                    }
                }
                write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            seen
        });
        (url, h)
    }

    #[test]
    fn deepl_splits_into_batches_and_keeps_order() {
        let reply = |r: std::ops::Range<usize>| json!({"translations": r.map(|i| json!({"text": format!("訳{i}")})).collect::<Vec<_>>()}).to_string();
        let (url, h) = serve(vec![(200, reply(0..50)), (200, reply(50..60))]);
        let texts: Vec<String> = (0..60).map(|i| format!("t{i}")).collect();
        let out = deepl_translate(&url, " k:fx ", &texts, "EN", "JA").unwrap();
        assert_eq!((out.len(), out[59].as_str()), (60, "訳59"));
        let seen = h.join().unwrap();
        assert!(seen[0].contains("DeepL-Auth-Key k:fx\r\n") && seen[0].contains(r#""source_lang":"EN""#), "{}", seen[0]);
    }

    #[test]
    fn deepl_errors_are_readable() {
        let (url, h) = serve(vec![(456, "{}".into())]);
        assert!(deepl_translate(&url, "k", &["a".into()], "AUTO", "JA").unwrap_err().contains("文字数上限"));
        assert!(!h.join().unwrap()[0].contains("source_lang"));
    }

    #[test]
    fn google_request_and_batches() {
        let reply = |n: usize| json!({"data": {"translations": vec![json!({"translatedText": "訳 & 文"}); n]}}).to_string();
        let (url, h) = serve(vec![(200, reply(128)), (200, reply(2))]);
        let texts: Vec<String> = (0..130).map(|i| format!("t{i}")).collect();
        let out = google_translate(&url, " key ", &texts, "ZH", "EN-US").unwrap();
        assert_eq!((out.len(), out[129].as_str()), (130, "訳 & 文"));
        let seen = h.join().unwrap();
        assert!(seen[0].to_lowercase().contains("x-goog-api-key: key\r\n"), "{}", seen[0]);
        assert!(seen[0].contains(r#""source":"zh-CN""#) && seen[0].contains(r#""target":"en""#) && seen[0].contains(r#""format":"text""#));
        // 長い文は文字数で分かれる。1 件で上限を超えても捨てない
        let long = vec!["あ".repeat(6000), "い".repeat(3000), "う".repeat(2000), "え".into()];
        assert_eq!(google_chunks(&long).iter().map(|c| c.len()).collect::<Vec<_>>(), [1, 2, 1]);
        assert!(google_chunks(&[]).is_empty());
    }

    #[test]
    fn google_errors_are_readable() {
        let bad = r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","details":[{"reason":"API_KEY_INVALID"}]}}"#;
        let off = r#"{"error":{"code":403,"message":"Cloud Translation API has not been used","details":[{"reason":"SERVICE_DISABLED"}]}}"#;
        let (url, h) = serve(vec![(400, bad.into()), (403, off.into()), (500, "oops".into())]);
        let e = || google_translate(&url, "k", &["a".into()], "AUTO", "JA").unwrap_err();
        assert!(e().contains("キーが無効"));
        assert!(e().contains("有効になっていません"));
        assert!(e().contains("HTTP 500"));
        assert!(!h.join().unwrap()[0].contains("\"source\""));
    }

    #[test]
    fn vision_passes_error_body_through() {
        let (url, h) = serve(vec![(400, r#"{"error":{"message":"bad key"}}"#.into())]);
        assert_eq!(vision_annotate(&url, "k", b"img", Some("ja")).unwrap()["error"]["message"], "bad key");
        assert!(h.join().unwrap()[0].contains(r#""languageHints":["ja"]"#));
    }

    #[test]
    fn languages() {
        assert_eq!(tess_lang("JA", true), "jpn+jpn_vert");
        assert_eq!(tess_lang("JA", false), "jpn");
        assert_eq!(tess_lang("??", false), "eng+jpn");
        assert!(deepl_endpoint("a:fx ").contains("api-free"));
    }
}
