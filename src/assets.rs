//! Assets compiled into the binary: Lucide icons (ISC licensed).

use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// One embedded file by its path under `assets/` (on the web, a late one once it is here).
pub fn get(path: &str) -> Option<&'static [u8]> { FILES.iter().find(|(p, _)| *p == path).map(|(_, b)| *b).or_else(|| late().iter().find(|(p, _)| *p == path).map(|(_, b)| *b)) }

/// Every file here, embedded and late, by path.
pub fn all() -> impl Iterator<Item = (&'static str, &'static [u8])> { FILES.iter().copied().chain(late().iter().copied()) }

/// The web build's heavy files, which come after the first screen (build.rs `LATE`, `assets-late.bin`).
static LATE: std::sync::OnceLock<Vec<(&'static str, &'static [u8])>> = std::sync::OnceLock::new();
fn late() -> &'static [(&'static str, &'static [u8])] { LATE.get().map(Vec::as_slice).unwrap_or(&[]) }

/// Takes `assets-late.bin`; false if it is malformed or already here. The guides in it
/// go to core's `guides`.
#[cfg(target_family = "wasm")]
pub fn set_late(bundle: Vec<u8>) -> bool {
    let bytes: &'static [u8] = Box::leak(bundle.into_boxed_slice());
    let (mut out, mut i) = (vec![], 0);
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
    while i < bytes.len() {
        let Some(n) = u32_at(i) else { return false };
        let Some(name) = bytes.get(i + 4..i + 4 + n).and_then(|b| std::str::from_utf8(b).ok()) else { return false };
        i += 4 + n;
        let Some(len) = u32_at(i) else { return false };
        let Some(b) = bytes.get(i + 4..i + 4 + len) else { return false };
        i += 4 + len;
        out.push((name, b));
    }
    let take = |prefix: &str| out.iter().filter_map(|(n, b)| Some((n.strip_prefix(prefix)?, *b))).collect::<Vec<_>>();
    let prefixes = ["guides/", "guides-zh/", "guides-zh-tw/"];
    let guides = prefixes.map(take);
    if !guides[0].is_empty() { fdl_core::guides::set_late(guides) }
    out.retain(|(n, _)| !prefixes.iter().any(|&p| n.starts_with(p)));
    LATE.set(out).is_ok()
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with(crate::board::render::SVG_PREFIX) {
            return Ok(crate::board::render::svg_asset(path).map(Cow::Owned));
        }
        if path.starts_with(crate::editor::math::SVG_PREFIX) {
            return Ok(crate::editor::math::svg_asset(path).map(Cow::Owned));
        }
        Ok(get(path).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(all().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(p.to_string())).collect())
    }
}
