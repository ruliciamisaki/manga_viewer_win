//! 1 ページ / 見開き表示のページの組と、開き方向による左右・クリックの割り当て。
use serde::{Deserialize, Serialize};
use ui_text::t;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PageMode {
    #[default]
    /// 1ページ表示
    Single,
    /// 2ページ表示(先頭ページから2ページ表示)
    Double,
    /// 2ページ表示(先頭ページは単独表示)
    DoubleWithCover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Binding {
    /// 左開き(左から右へ読む)
    Left,
    /// 右開き(右から左へ読む)
    #[default]
    Right,
}

impl PageMode {
    pub const ALL: [PageMode; 3] = [Self::Single, Self::Double, Self::DoubleWithCover];

    pub fn label(self) -> &'static str {
        match self {
            Self::Single => t("1ページ表示", "Single page"),
            Self::Double => t("2ページ表示(先頭ページから2ページ表示)", "Two pages (from the first page)"),
            Self::DoubleWithCover => t("2ページ表示(先頭ページは単独表示)", "Two pages (first page alone)"),
        }
    }
}

impl Binding {
    pub const ALL: [Binding; 2] = [Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => t("左開き", "Left to right"),
            Self::Right => t("右開き", "Right to left"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Next,
    Prev,
}

/// 表示中のページ。`first` は読む順で先のページ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub first: usize,
    pub second: Option<usize>,
}

impl View {
    /// 読む順のページ
    pub fn pages(self) -> impl Iterator<Item = usize> {
        [Some(self.first), self.second].into_iter().flatten()
    }
}

/// `page` を含む組。ページが無ければ None。
pub fn view_at(page: usize, count: usize, mode: PageMode) -> Option<View> {
    if count == 0 {
        return None;
    }
    let page = page.min(count - 1);
    let first = match mode {
        PageMode::Single => return Some(View { first: page, second: None }),
        PageMode::Double => page - page % 2,
        PageMode::DoubleWithCover if page == 0 => return Some(View { first: 0, second: None }),
        PageMode::DoubleWithCover => page - (page - 1) % 2,
    };
    Some(View { first, second: Some(first + 1).filter(|p| *p < count) })
}

/// めくった先の組の先頭ページ。端なら None。
pub fn turn(page: usize, count: usize, mode: PageMode, to: Turn) -> Option<usize> {
    let v = view_at(page, count, mode)?;
    match to {
        Turn::Next => Some(v.second.unwrap_or(v.first) + 1).filter(|p| *p < count),
        Turn::Prev => v.first.checked_sub(1).and_then(|p| view_at(p, count, mode)).map(|v| v.first),
    }
}

/// 画面の左から順に並べたページ。
pub fn left_to_right(v: View, binding: Binding) -> Vec<usize> {
    match (v.second, binding) {
        (None, _) => vec![v.first],
        (Some(s), Binding::Left) => vec![v.first, s],
        (Some(s), Binding::Right) => vec![s, v.first],
    }
}

/// 右開きは右クリックが次・左クリックが前、左開きはその逆。
pub fn click(button: MouseButton, binding: Binding) -> Turn {
    match (button, binding) {
        (MouseButton::Right, Binding::Right) | (MouseButton::Left, Binding::Left) => Turn::Next,
        _ => Turn::Prev,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(count: usize, mode: PageMode) -> Vec<(usize, Option<usize>)> {
        let mut p = Some(0);
        let mut out = vec![];
        while let Some(i) = p {
            let v = view_at(i, count, mode).unwrap();
            out.push((v.first, v.second));
            p = turn(i, count, mode, Turn::Next);
        }
        out
    }

    #[test]
    fn pairs() {
        assert_eq!(walk(3, PageMode::Single), [(0, None), (1, None), (2, None)]);
        assert_eq!(walk(5, PageMode::Double), [(0, Some(1)), (2, Some(3)), (4, None)]);
        assert_eq!(walk(4, PageMode::DoubleWithCover), [(0, None), (1, Some(2)), (3, None)]);
        assert_eq!(view_at(0, 0, PageMode::Double), None);
    }

    #[test]
    fn prev_reverses_next() {
        for mode in [PageMode::Single, PageMode::Double, PageMode::DoubleWithCover] {
            for count in 1..8 {
                for page in 0..count {
                    let here = view_at(page, count, mode).unwrap().first;
                    if let Some(n) = turn(page, count, mode, Turn::Next) {
                        assert_eq!(turn(n, count, mode, Turn::Prev), Some(here));
                    }
                }
                assert_eq!(turn(0, count, mode, Turn::Prev), None);
            }
        }
    }

    #[test]
    fn binding_rules() {
        let v = View { first: 0, second: Some(1) };
        assert_eq!(left_to_right(v, Binding::Right), [1, 0]);
        assert_eq!(left_to_right(v, Binding::Left), [0, 1]);
        assert_eq!(click(MouseButton::Right, Binding::Right), Turn::Next);
        assert_eq!(click(MouseButton::Left, Binding::Right), Turn::Prev);
        assert_eq!(click(MouseButton::Left, Binding::Left), Turn::Next);
        assert_eq!(click(MouseButton::Right, Binding::Left), Turn::Prev);
    }
}
