//! Gemini での話者識別翻訳。
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::Duration;

use crate::api::{ApiError, agent, google_json};
use crate::speaker::Model;
use ui_text::{t, tf, Text};

pub const ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models";

/// 無料枠で使えるモデル (id, 表示名)
pub const MODELS: [(&str, Text); 3] = [
    ("gemini-3.8-flash", Text("Gemini 3.8 Flash（標準）", "Gemini 3.8 Flash (standard)")),
    ("gemini-3.6-flash", Text("Gemini 3.6 Flash", "Gemini 3.6 Flash")),
    ("gemini-3.5-flash-lite", Text("Gemini 3.5 Flash-Lite（軽い・速い）", "Gemini 3.5 Flash-Lite (light and fast)")),
];

const SERVICE: &str = "Gemini";

pub struct Gemini<'a> {
    pub endpoint: &'a str,
    pub key: &'a str,
    pub model: &'a str,
    pub timeout: Duration,
}

impl Model for Gemini<'_> {
    fn name(&self) -> &str {
        SERVICE
    }

    fn ask(&self, instructions: &str, jpeg: &[u8], material: &str) -> Result<String, ApiError> {
        let body = json!({
            "systemInstruction": { "parts": [{ "text": instructions }] },
            "contents": [{ "role": "user", "parts": [
                { "inlineData": { "mimeType": "image/jpeg", "data": base64::engine::general_purpose::STANDARD.encode(jpeg) } },
                { "text": material },
            ]}],
            "generationConfig": {
                "responseMimeType": "application/json",
                // 型（responseJsonSchema）は渡さない。3.8 Flash の応答が数十秒遅くなった実例が多いため、形は指示文で伝える
                "thinkingConfig": { "thinkingLevel": "low" },
            },
            // 送った内容を Google 側の記録に残さない
            "store": false,
        });
        let v = google_json(
            SERVICE,
            agent(self.timeout)
                .post(format!("{}/{}:generateContent", self.endpoint, self.model))
                .header("X-Goog-Api-Key", self.key.trim())
                .content_type("application/json")
                .send(body.to_string()),
        )?;
        Ok(answer(&v)?)
    }
}

fn answer(v: &Value) -> Result<String, String> {
    if let Some(r) = v["promptFeedback"]["blockReason"].as_str() {
        return Err(tf!("Gemini: このページは Google の安全基準により断られました（{r}）", "Gemini: this page was declined under Google's safety policy ({r})"));
    }
    let c = &v["candidates"][0];
    let text: String =
        c["content"]["parts"].as_array().into_iter().flatten().filter(|p| p["thought"] != true).filter_map(|p| p["text"].as_str()).collect();
    match c["finishReason"].as_str() {
        None | Some("STOP") => Ok(text),
        Some("MAX_TOKENS") => Err(t("Gemini: 応答が長すぎて途中で切れました", "Gemini: the reply was too long and was cut off").into()),
        Some(r @ ("SAFETY" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "SPII")) => {
            Err(tf!("Gemini: このページは Google の安全基準により断られました（{r}）", "Gemini: this page was declined under Google's safety policy ({r})"))
        }
        Some(r) => Err(tf!("Gemini: 翻訳が途中で終わりました（{r}）", "Gemini: the translation stopped partway ({r})")),
    }
}

/// キーとモデルを確かめる。モデルの情報を取るだけなので、翻訳の回数は使わない。
pub fn check(endpoint: &str, key: &str, model: &str) -> Result<(), String> {
    google_json(SERVICE, agent(Duration::from_secs(30)).get(format!("{endpoint}/{model}")).header("X-Goog-Api-Key", key.trim()).call())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::serve;

    const T: Duration = Duration::from_secs(5);

    fn ask(url: &str, timeout: Duration) -> Result<String, ApiError> {
        Gemini { endpoint: url.trim_end_matches('/'), key: " key ", model: "m", timeout }.ask("指示", b"jpg", "材料")
    }

    #[test]
    fn sends_image_and_skips_thoughts() {
        let reply = json!({"candidates": [{"finishReason": "STOP", "content": {"parts": [{"thought": true, "text": "考え中"}, {"text": "答え"}]}}]});
        let (url, h) = serve(vec![(200, reply.to_string())]);
        assert_eq!(ask(&url, T).unwrap(), "答え");
        let seen = h.join().unwrap();
        assert!(seen[0].starts_with("POST /m:generateContent ") && seen[0].contains("材料") && seen[0].contains("image/jpeg"), "{}", seen[0]);
    }

    #[test]
    fn refusals_and_limits_are_readable() {
        let day = r#"{"error":{"code":429,"message":"You exceeded your current quota","details":[{"violations":[{"quotaId":"GenerateRequestsPerDayPerProjectPerModel-FreeTier"}]}]}}"#;
        let minute = r#"{"error":{"code":429,"message":"You exceeded your current quota","details":[{"violations":[{"quotaId":"GenerateRequestsPerMinutePerProjectPerModel-FreeTier"}]},{"retryDelay":"34.2s"}]}}"#;
        let (url, h) = serve(vec![
            (200, r#"{"promptFeedback":{"blockReason":"PROHIBITED_CONTENT"}}"#.into()),
            (200, r#"{"candidates":[{"finishReason":"SAFETY"}]}"#.into()),
            (429, day.into()),
            (429, minute.into()),
            (503, r#"{"error":{"message":"overloaded"}}"#.into()),
        ]);
        for want in ["PROHIBITED_CONTENT", "安全基準", "1日", "35 秒"] {
            let e = ask(&url, T).unwrap_err();
            assert!(e.message.contains(want) && !e.unavailable, "{e:?}");
        }
        assert!(ask(&url, T).unwrap_err().unavailable);
        h.join().unwrap();
    }

    #[test]
    fn no_answer_in_time_counts_as_unavailable() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let e = ask(&url, Duration::from_millis(200)).unwrap_err();
        assert!(e.unavailable && e.message.contains("時間内"), "{e:?}");
    }
}
