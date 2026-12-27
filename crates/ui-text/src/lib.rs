//! 画面の文言の切り替え（日本語・英語）。
//!
//! 文言は使う場所に 2 つの言語を並べて書く。片方だけ直し忘れるのを防ぐため。
//! - そのままの文: `t("日本語", "English")`
//! - 値を差し込む文: `tf!("{n} 枚", "{n} images")`
//! - 定数の表に入れる文: `Text("日本語", "English")` を置き、出すときに `get()`

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// 英語にするか。以後に作る文言すべてに効く。
pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn t(ja: &'static str, en: &'static str) -> &'static str {
    Text(ja, en).get()
}

/// (日本語, 英語)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text(pub &'static str, pub &'static str);

impl Text {
    pub fn get(self) -> &'static str {
        if english() { self.1 } else { self.0 }
    }
}

/// `format!` の 2 言語版。
#[macro_export]
macro_rules! tf {
    ($ja:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::english() { format!($en $(, $arg)*) } else { format!($ja $(, $arg)*) }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches() {
        let n = 2;
        let all = || (t("保存", "Save"), tf!("{n} 枚（{}）", "{n} images ({})", "x"), Text("訳", "T").get());
        assert_eq!(all(), ("保存", "2 枚（x）".to_string(), "訳"));
        set_english(true);
        assert_eq!(all(), ("Save", "2 images (x)".to_string(), "T"));
    }
}
