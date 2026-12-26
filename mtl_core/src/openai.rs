//! OpenAI（ChatGPT の API）での話者識別翻訳。Responses API を使う。
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::Duration;

use crate::api::{ApiError, agent, busy, receive};
use crate::speaker::Model;

pub const ENDPOINT: &str = "https://api.openai.com/v1";

/// 選べるモデル (id, 表示名)
pub const MODELS: [(&str, &str); 4] = [
    ("gpt-6.2-sol", "GPT-6.2 Sol（標準）"),
    ("gpt-6.3-astra", "GPT-6.3 Astra（最も高性能・高い）"),
    ("gpt-6.1-terra", "GPT-6.1 Terra（安い）"),
    ("gpt-6-luna", "GPT-6 Luna（最も安い）"),
];

const SERVICE: &str = "OpenAI";

pub struct OpenAi<'a> {
    pub endpoint: &'a str,
    pub key: &'a str,
    pub model: &'a str,
    pub timeout: Duration,
}

impl Model for OpenAi<'_> {
    fn name(&self) -> &str {
        SERVICE
    }

    fn ask(&self, instructions: &str, jpeg: &[u8], material: &str) -> Result<String, ApiError> {
        let image = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let body = json!({
            "model": self.model,
            "instructions": instructions,
            "input": [{ "role": "user", "content": [
                { "type": "input_image", "image_url": format!("data:image/jpeg;base64,{image}"), "detail": "high" },
                { "type": "input_text", "text": material },
            ]}],
            "reasoning": { "effort": "low" },
            // 送った内容を OpenAI 側の履歴に残さない
            "store": false,
        });
        let v = read(
            agent(self.timeout)
                .post(format!("{}/responses", self.endpoint))
                .header("Authorization", format!("Bearer {}", self.key.trim()))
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
    let e = &v["error"];
    let code = e["code"].as_str().unwrap_or_default();
    let why = match status {
        401 => "APIキーが無効です",
        403 => "このキーでは使えません（地域や権限の制限）",
        404 if code == "model_not_found" => "このモデルは、このキーでは使えません。別のモデルをお試しください",
        429 if code == "credit_balance_exhausted" || e["type"] == "insufficient_quota" => {
            "残高が足りないか、利用の上限に達しました。OpenAI の Billing の画面を確かめてください"
        }
        429 if code.ends_with("_limit_exceeded") && code != "rate_limit_exceeded" => "設定された利用額の上限に達しました",
        429 => "短い間に使いすぎました。少し待ってください",
        500.. => return Err(busy(SERVICE, status)),
        _ => {
            let m: String = e["message"].as_str().unwrap_or(&text).chars().take(120).collect();
            return Err(format!("{SERVICE}: HTTP {status} {m}").into());
        }
    };
    Err(format!("{SERVICE}: {why}").into())
}

fn answer(v: &Value) -> Result<String, String> {
    let parts = || v["output"].as_array().into_iter().flatten().filter(|o| o["type"] == "message").flat_map(|o| o["content"].as_array().into_iter().flatten());
    if parts().any(|p| p["type"] == "refusal") || v["incomplete_details"]["reason"] == "content_filter" {
        return Err("OpenAI: このページは OpenAI の安全基準により断られました".into());
    }
    if v["status"] == "incomplete" {
        return Err("OpenAI: 応答が長すぎて途中で切れました".into());
    }
    if let Some(m) = v["error"]["message"].as_str() {
        return Err(format!("OpenAI: {m}"));
    }
    Ok(parts().filter(|p| p["type"] == "output_text").filter_map(|p| p["text"].as_str()).collect())
}

/// キーとモデルを確かめる。モデルの情報を取るだけなので、料金はかからない。
pub fn check(endpoint: &str, key: &str, model: &str) -> Result<(), String> {
    read(agent(Duration::from_secs(30)).get(format!("{endpoint}/models/{model}")).header("Authorization", format!("Bearer {}", key.trim())).call())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::serve;

    #[test]
    fn request_answer_and_errors() {
        let ok = json!({"status": "completed", "error": null, "output": [{"type": "reasoning", "summary": []},
            {"type": "message", "content": [{"type": "output_text", "text": "答え"}]}]});
        let refused = json!({"status": "completed", "output": [{"type": "message", "content": [{"type": "refusal", "refusal": "no"}]}]});
        let cut = json!({"status": "incomplete", "incomplete_details": {"reason": "max_output_tokens"}, "output": []});
        let error = |kind: &str, code: &str| json!({"error": {"type": kind, "code": code, "message": "m"}}).to_string();
        let (url, h) = serve(vec![
            (200, ok.to_string()),
            (200, refused.to_string()),
            (200, cut.to_string()),
            (401, error("invalid_request_error", "invalid_api_key")),
            (404, error("invalid_request_error", "model_not_found")),
            (429, error("insufficient_quota", "credit_balance_exhausted")),
            (429, error("rate_limit_error", "rate_limit_exceeded")),
            (400, error("invalid_request_error", "x")),
            (503, error("service_unavailable_error", "server_is_overloaded")),
        ]);
        let m = OpenAi { endpoint: url.trim_end_matches('/'), key: " k ", model: "gpt", timeout: Duration::from_secs(5) };
        let ask = || m.ask("指示", b"jpg", "材料");
        assert_eq!(ask().unwrap(), "答え");
        for want in ["断られました", "途中で切れ", "無効", "別のモデル", "残高", "使いすぎ", "HTTP 400 m"] {
            let e = ask().unwrap_err();
            assert!(e.message.contains(want) && !e.unavailable, "{want}: {e:?}");
        }
        assert!(ask().unwrap_err().unavailable);
        let seen = h.join().unwrap();
        assert!(seen[0].starts_with("POST /responses ") && seen[0].contains("Bearer k\r\n") && seen[0].contains(r#""image_url":"data:image/jpeg;base64,anBn""#), "{}", seen[0]);
    }
}
