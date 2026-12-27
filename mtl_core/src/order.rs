//! ページの並び替え。
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::time::SystemTime;
use ui_text::Text;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortKey {
    #[default]
    Name,
    Created,
    Modified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SortOrder {
    pub key: SortKey,
    pub descending: bool,
}

impl SortOrder {
    /// プルダウンに並べる順
    pub const ALL: [(SortOrder, Text); 6] = [
        (SortOrder { key: SortKey::Name, descending: false }, Text("ファイル名昇順", "Name, ascending")),
        (SortOrder { key: SortKey::Name, descending: true }, Text("ファイル名降順", "Name, descending")),
        (SortOrder { key: SortKey::Created, descending: false }, Text("作成日時昇順", "Created, oldest first")),
        (SortOrder { key: SortKey::Created, descending: true }, Text("作成日時降順", "Created, newest first")),
        (SortOrder { key: SortKey::Modified, descending: false }, Text("更新日時昇順", "Modified, oldest first")),
        (SortOrder { key: SortKey::Modified, descending: true }, Text("更新日時降順", "Modified, newest first")),
    ];

    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(o, _)| *o == self).map_or("", |(_, l)| l.get())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// フォルダや圧縮ファイルの中での相対パス
    pub name: String,
    /// 圧縮ファイルの中など、日時が分からないものは None(日時順では末尾に置く)
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
}

pub fn compare(a: &Entry, b: &Entry, order: SortOrder) -> Ordering {
    let dir = |o: Ordering| if order.descending { o.reverse() } else { o };
    let by_time = |x: Option<SystemTime>, y: Option<SystemTime>| match (x, y) {
        (Some(x), Some(y)) => dir(x.cmp(&y)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    };
    match order.key {
        SortKey::Name => dir(natural_cmp(&a.name, &b.name)),
        SortKey::Created => by_time(a.created, b.created).then_with(|| natural_cmp(&a.name, &b.name)),
        SortKey::Modified => by_time(a.modified, b.modified).then_with(|| natural_cmp(&a.name, &b.name)),
    }
}

/// エクスプローラーと同じく、数字の並びを数値として比べる(2.png < 10.png)。
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (x, y): (Vec<char>, Vec<char>) = (fold(a), fold(b));
    let (mut i, mut j) = (0, 0);
    while i < x.len() && j < y.len() {
        if x[i].is_ascii_digit() && y[j].is_ascii_digit() {
            let (p, q) = (digits(&x, &mut i), digits(&y, &mut j));
            // 桁数、同じ桁数なら文字列として比べれば数値の大小になる
            let o = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
            if o != Ordering::Equal {
                return o;
            }
        } else {
            // フォルダの区切りはどの文字よりも前
            let rank = |c: char| if c == '/' { '\0' } else { c };
            let o = rank(x[i]).cmp(&rank(y[j]));
            if o != Ordering::Equal {
                return o;
            }
            i += 1;
            j += 1;
        }
    }
    (x.len() - i).cmp(&(y.len() - j)).then_with(|| a.cmp(b))
}

fn fold(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            '\\' => '/',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// 先頭の 0 を除いた数字の並びを返し、位置を進める
fn digits<'a>(s: &'a [char], pos: &mut usize) -> &'a [char] {
    let start = *pos;
    while *pos < s.len() && s[*pos].is_ascii_digit() {
        *pos += 1;
    }
    let run = &s[start..*pos];
    let zeros = run.iter().take_while(|c| **c == '0').count();
    &run[zeros..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sort(v: &mut [Entry], order: SortOrder) {
        v.sort_by(|a, b| compare(a, b, order));
    }

    fn e(name: &str, t: Option<u64>) -> Entry {
        let t = t.map(|s| SystemTime::UNIX_EPOCH + Duration::from_secs(s));
        Entry { name: name.into(), created: t, modified: t }
    }
    fn names(v: &[Entry]) -> Vec<&str> {
        v.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn name_is_natural() {
        let mut v = vec![e("p10.png", None), e("P2.png", None), e("p１.png", None), e("p002b.png", None)];
        sort(&mut v, SortOrder::ALL[0].0);
        assert_eq!(names(&v), ["p１.png", "P2.png", "p002b.png", "p10.png"]);
        sort(&mut v, SortOrder::ALL[1].0);
        assert_eq!(names(&v), ["p10.png", "p002b.png", "P2.png", "p１.png"]);
    }

    #[test]
    fn folders_stay_together() {
        let mut v = vec![e("a b/1.png", None), e("a/2.png", None), e("a/1.png", None)];
        sort(&mut v, SortOrder::ALL[0].0);
        assert_eq!(names(&v), ["a/1.png", "a/2.png", "a b/1.png"]);
    }

    #[test]
    fn unknown_times_go_last_both_ways() {
        let mut v = vec![e("x", None), e("b", Some(2)), e("a", Some(1))];
        sort(&mut v, SortOrder::ALL[2].0);
        assert_eq!(names(&v), ["a", "b", "x"]);
        sort(&mut v, SortOrder::ALL[5].0);
        assert_eq!(names(&v), ["b", "a", "x"]);
    }
}
