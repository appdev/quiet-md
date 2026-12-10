//! 拼写和语法检查: the system's checker behind one interface, the language a
//! paragraph is checked in, and the words the user taught.
//!
//! Each platform's own service, no bundled dictionaries: NSSpellChecker on
//! macOS (spelling and grammar, the checker TextEdit and Pages use, with the
//! system's languages and its automatic language detection), ISpellChecker on
//! Windows 8 and later, Enchant (else Hunspell) on Linux, loaded when first
//! needed so a system without either still runs (Settings then says so);
//! UITextChecker on iOS and the system's spell checker service on Android.
//! The web build draws text on a canvas, which browsers do not spell check,
//! and has none.
//!
//! What is prose, language detection, the dictionary file's format and how
//! results follow an edit live in `fdl_core::proofing`; the editor's side
//! (what is checked when, the wavy lines, the menu) in `editor/proof.rs`.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "windows")]
mod win;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "android")]
mod android;
pub mod settings_ui;

pub use fdl_core::proofing::{Issue, Kind, Words};
use fdl_core::proofing;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

/// A system spell checker. Calls come from background threads, one at a time
/// (`check` holds `LOCK`).
pub trait Backend: Send + Sync {
    /// The languages it has dictionaries for, as it names them (`en_US`, `en-GB`, `fr`…).
    fn languages(&self) -> Vec<String>;
    /// The issues in `masked` (a paragraph, no prose blanked to spaces) in
    /// language `lang` (one of `languages`, or None: the backend's own pick).
    fn check(&self, masked: &str, lang: Option<&str>, grammar: bool) -> Vec<Issue>;
    /// Corrections for the word at `range` of `text`, best first.
    fn guesses(&self, text: &str, range: Range<usize>, lang: Option<&str>) -> Vec<String>;
    /// It checks grammar too (macOS).
    fn grammar(&self) -> bool { false }
    /// It tells a paragraph's language itself (macOS: 自动 by the system's
    /// detection), so `lang` None is the automatic choice.
    fn detects(&self) -> bool { false }
}

static BACKEND: OnceLock<Option<Box<dyn Backend>>> = OnceLock::new();
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The system's checker, set up on first use (call it first on the main
/// thread: AppKit's shared checker is made there).
pub fn backend() -> Option<&'static dyn Backend> {
    BACKEND.get_or_init(|| {
        #[cfg(target_os = "macos")]
        { mac::Mac::new().map(|b| Box::new(b) as Box<dyn Backend>) }
        #[cfg(target_os = "windows")]
        { win::Win::new().map(|b| Box::new(b) as Box<dyn Backend>) }
        #[cfg(target_os = "linux")]
        { linux::new() }
        #[cfg(target_os = "ios")]
        { ios::Ios::new().map(|b| Box::new(b) as Box<dyn Backend>) }
        #[cfg(target_os = "android")]
        { android::Android::new().map(|b| Box::new(b) as Box<dyn Backend>) }
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux", target_os = "ios", target_os = "android")))]
        { None }
    }).as_deref()
}

/// The system has a checker this build can use.
pub fn available() -> bool { backend().is_some() }
/// It checks grammar as well.
pub fn grammar_available() -> bool { backend().is_some_and(|b| b.grammar()) }

/// Bumped when what a check returns changes (language, grammar, on / off):
/// every paragraph is checked again.
static EPOCH: AtomicU64 = AtomicU64::new(1);
pub fn epoch() -> u64 { EPOCH.load(Ordering::Relaxed) }
pub fn bump() { EPOCH.fetch_add(1, Ordering::Relaxed); }

/// 输入时检查拼写 (Settings › 编辑 › 拼写和语法).
pub fn enabled() -> bool { crate::settings::spell_check() && available() }
/// 检查语法.
pub fn grammar_on() -> bool { crate::settings::grammar_check() && grammar_available() }

/// The system's preferred languages, best first, for picking a region.
fn preferred() -> Vec<String> {
    static P: OnceLock<Vec<String>> = OnceLock::new();
    P.get_or_init(|| {
        let mut v: Vec<String> = sys_locale::get_locales().collect();
        if v.is_empty() { v.push("en-US".into()) }
        v
    }).clone()
}

fn languages() -> &'static [String] {
    static L: OnceLock<Vec<String>> = OnceLock::new();
    L.get_or_init(|| backend().map(|b| b.languages()).unwrap_or_default())
}

/// The dictionary to check `masked` with: the one picked in Settings, or by
/// the paragraph's language; None leaves it to a backend that detects.
pub fn language_for(masked: &str) -> Option<String> {
    let b = backend()?;
    let chosen = crate::settings::spell_lang();
    let avail = languages();
    if !chosen.is_empty() && let Some(l) = proofing::pick(&chosen, avail, &preferred()) { return Some(l.to_string()) }
    if b.detects() { return None }
    let detected = proofing::detect(masked);
    detected.and_then(|d| proofing::pick(d, avail, &preferred()))
        .or_else(|| preferred().iter().find_map(|p| proofing::pick(p, avail, &[])))
        .or_else(|| proofing::pick("en", avail, &[]))
        .or(avail.first().map(String::as_str))
        .map(str::to_string)
}

/// Checks one paragraph's masked text (on a background thread): the system's
/// issues, less words never worth flagging (acronyms, identifiers…). The
/// user's words and 忽略 are left out when shown, so teaching one needs no
/// new check.
pub fn check(masked: &str, grammar: bool) -> Vec<Issue> {
    let Some(b) = backend() else { return vec![] };
    if !proofing::has_words(masked) { return vec![] }
    let lang = language_for(masked);
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = b.check(masked, lang.as_deref(), grammar);
    out.retain(|i| i.range.end <= masked.len() && masked.is_char_boundary(i.range.start) && masked.is_char_boundary(i.range.end)
        && (i.kind == Kind::Grammar || proofing::worth_flagging(&masked[i.range.clone()])));
    out
}

/// Corrections for the word at `range` of `text` (`masked` the same, masked).
pub fn guesses(text: &str, masked: &str, range: Range<usize>) -> Vec<String> {
    let Some(b) = backend() else { return vec![] };
    let lang = language_for(masked);
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut v = b.guesses(text, range, lang.as_deref());
    v.dedup();
    v.truncate(6);
    v
}

/// Settings › 语言's choices: (value, name), automatic first.
pub fn language_choices() -> Vec<(String, String)> {
    let mut v = vec![(String::new(), crate::settings::tr("自动识别", "Automatic").to_string())];
    let mut ls: Vec<(String, String)> = languages().iter().map(|l| (l.clone(), language_name(l))).collect();
    ls.sort_by_key(|a| a.1.to_lowercase());
    ls.dedup_by(|a, b| a.1 == b.1);
    v.extend(ls);
    v
}

/// A dictionary's name in its own language, with its region (`English (GB)`).
pub fn language_name(tag: &str) -> String {
    let t = tag.replace('-', "_");
    let mut it = t.split('_');
    let base = it.next().unwrap_or("").to_lowercase();
    let region: Vec<&str> = it.collect();
    let name = match base.as_str() {
        "en" => "English", "fr" => "Français", "de" => "Deutsch", "es" => "Español", "pt" => "Português", "it" => "Italiano",
        "nl" => "Nederlands", "sv" => "Svenska", "da" => "Dansk", "nb" | "no" => "Norsk bokmål", "nn" => "Norsk nynorsk",
        "fi" => "Suomi", "pl" => "Polski", "cs" => "Čeština", "sk" => "Slovenčina", "hu" => "Magyar", "ro" => "Română",
        "tr" => "Türkçe", "ru" => "Русский", "uk" => "Українська", "bg" => "Български", "el" => "Ελληνικά", "he" => "עברית",
        "ar" => "العربية", "ars" => "العربية النجدية", "fa" => "فارسی", "hi" => "हिन्दी", "ko" => "한국어", "vi" => "Tiếng Việt", "id" => "Bahasa Indonesia",
        "ms" => "Bahasa Melayu", "ca" => "Català", "hr" => "Hrvatski", "sr" => "Српски", "sl" => "Slovenščina", "lt" => "Lietuvių",
        "lv" => "Latviešu", "et" => "Eesti", "is" => "Íslenska", "ga" => "Gaeilge", "cy" => "Cymraeg", "eu" => "Euskara", "gl" => "Galego",
        "af" => "Afrikaans", "sw" => "Kiswahili", "th" => "ไทย", "bn" => "বাংলা", "ta" => "தமிழ்", "te" => "తెలుగు", "mr" => "मराठी",
        "gu" => "ગુજરાતી", "pa" => "ਪੰਜਾਬੀ", "kn" => "ಕನ್ನಡ", "ml" => "മലയാളം", "or" => "ଓଡ଼ିଆ", "ur" => "اردو", "hy" => "Հայերեն", "ka" => "ქართული",
        "kk" => "Қазақ", "be" => "Беларуская", "mk" => "Македонски", "sq" => "Shqip", "eo" => "Esperanto", "la" => "Latina", "fo" => "Føroyskt",
        _ => "",
    };
    if name.is_empty() { return tag.to_string() }
    match region.first().filter(|r| !r.is_empty()) {
        Some(r) => format!("{name} ({})", r.to_uppercase()),
        None => name.to_string(),
    }
}

// ---- the user's words

/// The user's words, the file's modified time they were read at, and when that was last looked at.
static WORDS: RwLock<Option<(Words, Option<web_time::SystemTime>, web_time::Instant)>> = RwLock::new(None);

fn words_path() -> std::path::PathBuf { crate::store::Store::settings_dir().join("spelling-words.txt") }

fn modified() -> Option<web_time::SystemTime> { fdl_core::vfs::metadata(words_path()).ok().and_then(|m| m.modified().ok()) }

fn read_words() -> (Words, Option<web_time::SystemTime>, web_time::Instant) {
    let w = fdl_core::vfs::read_to_string(words_path()).map(|t| Words::parse(&t)).unwrap_or_default();
    (w, modified(), web_time::Instant::now())
}

fn with_words<T>(f: impl FnOnce(&Words) -> T) -> T {
    // read on first use, and again when another Quiet (or the user) changed the file
    let (stale, looked) = match &*WORDS.read().unwrap_or_else(|e| e.into_inner()) {
        None => (true, false),
        Some((_, m, at)) if at.elapsed() > std::time::Duration::from_secs(2) => (modified() != *m, true),
        Some(_) => (false, false),
    };
    if stale { *WORDS.write().unwrap_or_else(|e| e.into_inner()) = Some(read_words()) }
    else if looked && let Some((_, _, at)) = WORDS.write().unwrap_or_else(|e| e.into_inner()).as_mut() { *at = web_time::Instant::now() }
    f(WORDS.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(w, _, _)| w).unwrap_or(&Words::default()))
}

/// `word` is one the user taught.
pub fn knows(word: &str) -> bool { with_words(|w| w.knows(word)) }
/// The user's words, sorted (Settings › 自定义词典).
pub fn words() -> Vec<String> { with_words(|w| w.sorted()) }

fn edit_words(f: impl FnOnce(&mut Words) -> bool) -> anyhow::Result<bool> {
    // from the file as it is now, so another Quiet's words are kept
    let (mut w, _, _) = read_words();
    if !f(&mut w) { return Ok(false) }
    let dir = crate::store::Store::settings_dir();
    fdl_core::vfs::create_dir_all(&dir)?;
    let tmp = dir.join("spelling-words.txt.tmp");
    fdl_core::vfs::write(&tmp, w.to_text())?;
    fdl_core::vfs::rename(&tmp, words_path())?;
    *WORDS.write().unwrap_or_else(|e| e.into_inner()) = Some((w, modified(), web_time::Instant::now()));
    Ok(true)
}

/// 学习拼写 / 添加: false when it was there already.
pub fn learn(word: &str) -> anyhow::Result<bool> { edit_words(|w| w.add(word)) }
/// Settings' chip: false when it wasn't there.
pub fn unlearn(word: &str) -> anyhow::Result<bool> { edit_words(|w| w.remove(word)) }

/// Converts a UTF-16 offset into `s` to a byte offset (the backends that speak
/// UTF-16: NSString, Windows' wide strings, Java's; Linux's speak UTF-8).
#[cfg_attr(any(target_os = "linux", target_family = "wasm"), allow(dead_code))]
pub(crate) fn utf16_to_byte(map: &[usize], u: usize) -> usize { map.get(u).copied().unwrap_or_else(|| map.last().copied().unwrap_or(0)) }

/// Byte offset of every UTF-16 unit of `s`, plus one past the end.
#[cfg_attr(any(target_os = "linux", target_family = "wasm"), allow(dead_code))]
pub(crate) fn utf16_map(s: &str) -> Vec<usize> {
    let mut m = Vec::with_capacity(s.len() + 1);
    for (i, c) in s.char_indices() { for _ in 0..c.len_utf16() { m.push(i) } }
    m.push(s.len());
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_map_back_to_bytes() {
        let s = "a中😀b";
        let m = utf16_map(s);
        // a=1 unit, 中=1, 😀=2, b=1, end
        assert_eq!(m, vec![0, 1, 4, 4, 8, 9]);
        assert_eq!(utf16_to_byte(&m, 4), 8);
        assert_eq!(utf16_to_byte(&m, 99), 9);
    }

    #[test]
    fn language_names_carry_the_region() {
        assert_eq!(language_name("en_GB"), "English (GB)");
        assert_eq!(language_name("fr"), "Français");
        assert_eq!(language_name("pt-BR"), "Português (BR)");
        assert_eq!(language_name("xx_YY"), "xx_YY");
    }
}
