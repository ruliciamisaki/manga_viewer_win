//! 読み込み部の一覧づくり（内蔵 + Susie プラグイン）と、優先順位の適用。

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use rgv_core::{Decoder, Registry};
use rgv_susie::{Host, PluginEntry, SusieDecoder};

use crate::settings::Settings;

pub const SUSIE_PREFIX: &str = "susie:";

/// 内蔵の読み込み部だけの一覧。
pub fn builtin_registry() -> Registry {
    let mut r = Registry::new();
    rgv_formats::register(&mut r);
    rgv_retro::register(&mut r);
    r
}

/// Susie プラグインの状態。
pub struct Plugins {
    pub host: Arc<Host>,
    pub entries: Vec<PluginEntry>,
}

impl Plugins {
    pub fn new() -> Self {
        Self { host: Arc::new(Host::new()), entries: Vec::new() }
    }

    /// フォルダを調べ直す。
    pub fn rescan(&mut self, dir: Option<&Path>) {
        self.entries = match dir {
            Some(d) => self.host.scan(d),
            None => Vec::new(),
        };
    }

    /// 内蔵 + ON のプラグインで一覧を作る。
    pub fn registry(&self, settings: &Settings) -> Registry {
        let mut r = builtin_registry();
        for e in &self.entries {
            if settings.disabled_plugins.iter().any(|d| d.eq_ignore_ascii_case(&e.file_name)) {
                continue;
            }
            if let Some(d) = SusieDecoder::new(self.host.clone(), e.clone()) {
                r.register(Box::new(d));
            }
        }
        r
    }
}

/// 内蔵の読み込み部より Susie プラグインを先に試すように並べ替える。
/// `plugin_first` に入っている内蔵の読み込み部が候補にあれば、
/// Susie の候補をすべてその前に移す（読めなければ内蔵に戻る）。
pub fn apply_priority(cands: &mut Vec<&dyn Decoder>, plugin_first: &HashSet<String>) {
    let Some(pos) = cands.iter().position(|d| plugin_first.contains(d.id())) else { return };
    let is_susie = |d: &&dyn Decoder| d.id().starts_with(SUSIE_PREFIX);
    // 優先指定の候補より前にある内蔵の候補の数
    let keep = cands[..pos].iter().filter(|d| !is_susie(d)).count();
    let (susie, rest): (Vec<_>, Vec<_>) = cands.drain(..).partition(is_susie);
    let mut rest = rest.into_iter();
    cands.extend(rest.by_ref().take(keep));
    cands.extend(susie);
    cands.extend(rest);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgv_core::{DecodeError, Decoded, Sniff, Source};

    struct D(&'static str);
    impl Decoder for D {
        fn id(&self) -> &'static str {
            self.0
        }
        fn name(&self) -> &'static str {
            self.0
        }
        fn extensions(&self) -> &'static [&'static str] {
            &[]
        }
        fn sniff(&self, _: &[u8]) -> Sniff {
            Sniff::Unknown
        }
        fn decode(&self, _: &Source<'_>) -> Result<Decoded, DecodeError> {
            Err(DecodeError::NotThisFormat)
        }
    }

    fn ids(v: &[&dyn Decoder]) -> Vec<&'static str> {
        v.iter().map(|d| d.id()).collect()
    }

    #[test]
    fn plugin_first_moves_susie_before_builtin() {
        let (a, mag, s1, s2) = (D("png"), D("mag"), D("susie:a.spi"), D("susie:b.sph"));
        let mut v: Vec<&dyn Decoder> = vec![&a, &mag, &s1, &s2];
        apply_priority(&mut v, &HashSet::new());
        assert_eq!(ids(&v), ["png", "mag", "susie:a.spi", "susie:b.sph"]);
        apply_priority(&mut v, &["mag".to_string()].into_iter().collect());
        assert_eq!(ids(&v), ["png", "susie:a.spi", "susie:b.sph", "mag"]);
    }
}
