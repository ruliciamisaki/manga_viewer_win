//! Claude（Anthropic の API）での話者識別翻訳。Messages API を使う。
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::Duration;

use crate::api::{ApiError, agent, busy, receive};
use crate::speaker::Model;
use ui_text::{t, Text};

pub const ENDPOINT: &str = "https://api.anthropic.com/v1";
const VERSION: &str = "2026-10-21";

/// 選べるモデル (id, 表示名)
pub const MODELS: [(&str, Text); 3] = [
    ("claude-opus-5-6", Text("Claude Opus 5.6（標準）", "Claude Opus 5.6 (standard)")),
    ("claude-sonnet-5-6", Text("Claude Sonnet 5.6（安い）", "Claude Sonnet 5.6 (low cost)")),
    ("claude-haiku-5-5", Text("Claude Haiku 5.5（最も安い）", "Claude Haiku 5.5 (lowest cost)")),
];

const SERVICE: &str = "Claude";

/// 考える分も含めた、答えの長さの上限
const MAX_TOKENS: u32 = 16000;

pub struct Claude<'a> {
    pub endpoint: &'a str,
    pub key: &'a str,
    pub model: &'a str,
    pub timeout: Duration,
}

impl Model for Claude<'_> {
    fn name(&self) -> &str {
        SERVICE
    }

    fn ask(&self, instructions: &str, jpeg: &[u8], material: &str) -> Result<String, ApiError> {
        let body = json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "output_config": { "effort": "low" },
            "system": instructions,
            "messages": [{ "role": "user", "content": [
                { "type": "image", "source": {
                    "type": "base64",
                    "media_type": "image/jpeg",
                    "data": base64::engine::general_purpose::STANDARD.encode(jpeg),
                }},
                { "type": "text", "text": material },
            ]}],
        });
        let v = read(
            agent(self.timeout)
                .post(format!("{}/messages", self.endpoint))
                .header("x-api-key", self.key.trim())
                .header("anthropic-version", VERSION)
                .content_type("application/json")
                .send(body.to_string()),
        )?;
        Ok(answer(&v)?)
    }
}

fn read(res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, ApiError> {
    let (status, text, v) = receive(SERVICE, res)?;
    if status == 200 {
        return Ok(v);
    }
    let why = match status {
        401 => t("APIキーが無効です", "The API key is not valid"),
        402 => t("残高か支払い方法に問題があります。Claude Console の Billing の画面を確かめてください", "There is a problem with your balance or payment method. Check the Billing page in Claude Console"),
        403 => t("このキーでは使えません（地域や権限の制限）", "This key cannot be used (region or permission restrictions)"),
        404 => t("このモデルは、このキーでは使えません。別のモデルをお試しください", "This key cannot use this model. Please try another model"),
        429 => t("短い間に使いすぎたか、利用額の上限に達しました。少し待っても直らなければ、Claude Console で上限を確かめてください", "Too many requests in a short time, or your spending limit has been reached. If waiting does not help, check your limits in Claude Console"),
        500.. => return Err(busy(SERVICE, status)),
        _ => {
            let m: String = v["error"]["message"].as_str().unwrap_or(&text).chars().take(120).collect();
            return Err(format!("{SERVICE}: HTTP {status} {m}").into());
        }
    };
    Err(format!("{SERVICE}: {why}").into())
}

fn answer(v: &Value) -> Result<String, String> {
    match v["stop_reason"].as_str() {
        Some("refusal") => return Err(t("Claude: このページは Anthropic の安全基準により断られました", "Claude: this page was declined under Anthropic's safety policy").into()),
        Some("max_tokens") => return Err(t("Claude: 応答が長すぎて途中で切れました", "Claude: the reply was too long and was cut off").into()),
        _ => {}
    }
    Ok(v["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect())
}

/// キーとモデルを確かめる。モデルの情報を取るだけなので、料金はかからない。
pub fn check(endpoint: &str, key: &str, model: &str) -> Result<(), String> {
    read(
        agent(Duration::from_secs(30))
            .get(format!("{endpoint}/models/{model}"))
            .header("x-api-key", key.trim())
            .header("anthropic-version", VERSION)
            .call(),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::serve;

    #[test]
    fn request_answer_and_errors() {
        let ok = json!({"stop_reason": "end_turn", "content": [{"type": "thinking", "thinking": ""}, {"type": "text", "text": "答え"}]});
        let error = json!({"type": "error", "error": {"type": "x", "message": "m"}}).to_string();
        let (url, h) = serve(vec![
            (200, ok.to_string()),
            (200, json!({"stop_reason": "refusal", "content": []}).to_string()),
            (200, json!({"stop_reason": "max_tokens", "content": []}).to_string()),
            (401, error.clone()),
            (402, error.clone()),
            (404, error.clone()),
            (429, error.clone()),
            (400, error.clone()),
            (529, error),
        ]);
        let m = Claude { endpoint: url.trim_end_matches('/'), key: " k ", model: "claude", timeout: Duration::from_secs(5) };
        let ask = || m.ask("指示", b"jpg", "材料");
        assert_eq!(ask().unwrap(), "答え");
        for want in ["断られました", "途中で切れ", "無効", "残高", "別のモデル", "使いすぎ", "HTTP 400 m"] {
            let e = ask().unwrap_err();
            assert!(e.message.contains(want) && !e.unavailable, "{want}: {e:?}");
        }
        assert!(ask().unwrap_err().unavailable);
        let seen = h.join().unwrap();
        assert!(seen[0].starts_with("POST /messages ") && seen[0].contains("x-api-key: k\r\n") && seen[0].contains("anthropic-version: 2026-10-21\r\n"), "{}", seen[0]);
    }
}
