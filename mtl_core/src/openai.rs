//! OpenAI（ChatGPT の API）での話者識別翻訳。Responses API を使う。
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::Duration;

use crate::api::{ApiError, agent, busy, receive};
use crate::speaker::Model;
use ui_text::{t, tf, Text};

pub const ENDPOINT: &str = "https://api.openai.com/v1";

/// 選べるモデル (id, 表示名)
pub const MODELS: [(&str, Text); 4] = [
    ("gpt-6.2-sol", Text("GPT-6.2 Sol（標準）", "GPT-6.2 Sol (standard)")),
    ("gpt-6.3-astra", Text("GPT-6.3 Astra（最も高性能・高い）", "GPT-6.3 Astra (most capable, expensive)")),
    ("gpt-6.1-terra", Text("GPT-6.1 Terra（安い）", "GPT-6.1 Terra (low cost)")),
    ("gpt-6-luna", Text("GPT-6 Luna（最も安い）", "GPT-6 Luna (lowest cost)")),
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
        401 => t("APIキーが無効です", "The API key is not valid"),
        403 => t("このキーでは使えません（地域や権限の制限）", "This key cannot be used (region or permission restrictions)"),
        404 if code == "model_not_found" => t("このモデルは、このキーでは使えません。別のモデルをお試しください", "This key cannot use this model. Please try another model"),
        429 => return Err(format!("{SERVICE}: {}", too_many(e)).into()),
        500.. => return Err(busy(SERVICE, status)),
        _ => {
            let m: String = e["message"].as_str().unwrap_or(&text).chars().take(120).collect();
            return Err(format!("{SERVICE}: HTTP {status} {m}").into());
        }
    };
    Err(format!("{SERVICE}: {why}").into())
}

/// 429 は、残高不足・上限額・回数の制限のどれでも返る。待って直るものと直らないものを分けて伝える。
/// 見分けを誤っても原因を追えるように、OpenAI の説明も添える。
fn too_many(e: &Value) -> String {
    let (code, message) = (e["code"].as_str().unwrap_or_default(), e["message"].as_str().unwrap_or_default());
    let is = |s: &str| code == s || e["type"] == s;
    let why = if is("credit_balance_exhausted") || is("insufficient_quota") {
        t("残高が足りません。待っても直りません。OpenAI の Billing の画面で残高を足してください", "Your balance is too low. Waiting will not help. Add credit on OpenAI's Billing page")
    } else if is("billing_not_active") {
        t("支払いの設定が有効になっていません。待っても直りません。OpenAI の Billing の画面を確かめてください", "Billing is not active. Waiting will not help. Check OpenAI's Billing page")
    } else if code.ends_with("_spend_limit_exceeded") || code.ends_with("_usage_limit_exceeded") {
        t("利用額の上限に達しました。OpenAI の Limits の画面を確かめてください", "Your spending limit has been reached. Check OpenAI's Limits page")
    } else if message.contains("too large") || message.contains("Limit 0,") {
        t("このキーの枠に、1ページ分の要求が収まりません。待っても直りません。別のモデルを試すか、OpenAI の Limits の画面を確かめてください", "One page is too large for this key's limits. Waiting will not help. Try another model, or check OpenAI's Limits page")
    } else if is("rate_limit_exceeded") || is("slow_down") || is("rate_limit_error") {
        t("短い間に使いすぎました。少し待ってください", "Too many requests in a short time. Please wait a moment")
    } else {
        t("利用が制限されています。OpenAI の Billing と Limits の画面を確かめてください", "Your usage is restricted. Check OpenAI's Billing and Limits pages")
    };
    // 組織やプロジェクトの番号は、画面に出さない
    let shown: Vec<&str> = message.split_whitespace().map(|w| if w.starts_with("org-") || w.starts_with("proj_") { "***" } else { w }).collect();
    let shown: String = shown.join(" ").chars().take(200).collect();
    tf!("{why}（{code}: {shown}）", "{why} ({code}: {shown})")
}

fn answer(v: &Value) -> Result<String, String> {
    let parts = || v["output"].as_array().into_iter().flatten().filter(|o| o["type"] == "message").flat_map(|o| o["content"].as_array().into_iter().flatten());
    if parts().any(|p| p["type"] == "refusal") || v["incomplete_details"]["reason"] == "content_filter" {
        return Err(t("OpenAI: このページは OpenAI の安全基準により断られました", "OpenAI: this page was declined under OpenAI's safety policy").into());
    }
    if v["status"] == "incomplete" {
        return Err(t("OpenAI: 応答が長すぎて途中で切れました", "OpenAI: the reply was too long and was cut off").into());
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
    fn tells_the_kinds_of_429_apart() {
        let limit = "Rate limit reached for gpt in organization org-abc on tokens per min (TPM): Limit 10000, Used 9000. Please try again in 20s.";
        for (kind, code, message, want) in [
            ("insufficient_quota", "insufficient_quota", "m", "残高が足りません"),
            ("x", "credit_balance_exhausted", "m", "残高が足りません"),
            ("billing_not_active", "billing_not_active", "m", "支払いの設定"),
            ("x", "project_spend_limit_exceeded", "m", "利用額の上限"),
            ("x", "organization_usage_limit_exceeded", "m", "利用額の上限"),
            ("tokens", "rate_limit_exceeded", "Request too large for gpt", "収まりません"),
            ("tokens", "rate_limit_exceeded", limit, "少し待って"),
            ("rate_limit_error", "slow_down", "m", "少し待って"),
            ("x", "new_code", "m", "Billing と Limits"),
        ] {
            let got = too_many(&json!({"type": kind, "code": code, "message": message}));
            assert!(got.contains(want) && got.contains(code), "{code}: {got}");
            assert!(!got.contains("org-abc"), "{got}");
        }
        assert!(too_many(&json!({"type": "tokens", "code": "rate_limit_exceeded", "message": limit})).contains("in 20s"));
        assert!(too_many(&Value::Null).contains("制限されています"));
    }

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
