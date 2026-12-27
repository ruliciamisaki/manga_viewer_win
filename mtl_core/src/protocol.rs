//! 翻訳エンジン(engine/engine.js、非表示の WebView2 で動く)とやり取りする JSON。
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum Command {
    #[serde(rename_all = "camelCase")]
    Ocr {
        id: u64,
        /// 画像の URL(data: URL でもよい)
        image: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        tess_lang: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        vision_response: Option<Value>,
        cjk: bool,
        /// エラーの文を英語にするか
        english: bool,
    },
    /// ReplyBody::again の画像を Vision に送った応答。失敗したら None
    #[serde(rename_all = "camelCase")]
    More { id: u64, vision_response: Option<Value> },
    Render { id: u64, translations: Vec<String>, style: Style },
    Drop { id: u64 },
    Abort,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Style {
    pub target_lang: String,
    pub font_family: String,
    pub fill_opacity: f32,
    /// 画面に表示している幅(px)。文字の最小サイズや縁取りの太さの基準
    pub display_width: u32,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Reply {
    Event { event: String },
    Result(ReplyBody),
}

#[derive(Debug, Deserialize)]
pub struct ReplyBody {
    pub id: u64,
    pub ok: bool,
    pub error: Option<String>,
    /// ocr の結果
    pub texts: Option<Vec<String>>,
    /// ocr の結果。texts と同じ順の位置。画像の幅と高さを 1000 とした [上, 左, 下, 右]
    pub areas: Option<Vec<[u32; 4]>>,
    /// ocr の途中。Vision が行を読み落としたので、もう一度送ってほしい画像(JPEG の data URL)
    pub again: Option<String>,
    /// render の結果(透明 PNG の data URL)
    pub png: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_matches_engine_js() {
        let c = Command::Ocr { id: 1, image: "u".into(), tess_lang: Some("eng".into()), vision_response: None, cjk: false, english: true };
        assert_eq!(serde_json::to_value(c).unwrap(), serde_json::json!({"cmd":"ocr","id":1,"image":"u","tessLang":"eng","cjk":false,"english":true}));
        let c = Command::More { id: 1, vision_response: None };
        assert_eq!(serde_json::to_value(c).unwrap(), serde_json::json!({"cmd":"more","id":1,"visionResponse":null}));
        assert_eq!(serde_json::to_value(Command::Abort).unwrap(), serde_json::json!({"cmd":"abort"}));
        assert!(matches!(serde_json::from_str(r#"{"event":"ready"}"#).unwrap(), Reply::Event { .. }));
        assert!(matches!(serde_json::from_str(r#"{"id":3,"ok":true,"texts":["a"],"width":1}"#).unwrap(), Reply::Result(b) if b.id == 3));
    }
}
