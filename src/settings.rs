//! 设置: preferences (`.quiet/preferences.json` in the library) and the
//! settings view — a category list in the sidebar, one page per category,
//! each page a column of grouped rows. Only what a
//! user really needs to change lives here.

use fdl_core::vfs::PathExt as _;
use crate::{app::{View, Workspace}, theme::{self, Theme}, themes, ui};
use crate::design::{Button, ButtonSize, Card, Field, FieldSize, MenuItem, MenuLabel, Popover, Segment, Segmented, Separator, Switch, menu};
use crate::ui::{TitleBarExt, TipExt};
use crate::design::Pointer;
use crate::input::{TextField, TextFieldEvent};
use crate::sidebar as sb;
use gpui::{prelude::FluentBuilder, *};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

// ---- preferences

static FEISHU: AtomicBool = AtomicBool::new(false);
static LANG: AtomicU8 = AtomicU8::new(Lang::En as u8);
static MOTION_HIGH: AtomicBool = AtomicBool::new(false);
static TYPEWRITER: AtomicBool = AtomicBool::new(false);
static DOC_INFO: AtomicBool = AtomicBool::new(true);
static PARAGRAPH_FOCUS: AtomicBool = AtomicBool::new(false);
static TITLE_MODE: AtomicU8 = AtomicU8::new(0);
static PAGE_WIDTH: AtomicU8 = AtomicU8::new(0);
static PREFS: RwLock<Option<Preferences>> = RwLock::new(None);

/// The active document theme draws blocks the 飞书 way (else Craft's).
pub fn feishu() -> bool {
    #[cfg(test)]
    if let Some(f) = crate::themes::test_base() { return f }
    FEISHU.load(Ordering::Relaxed)
}
pub(crate) fn set_base(feishu: bool) { FEISHU.store(feishu, Ordering::Relaxed); }
/// 界面语言, in the order Settings lists them (English first, then the two Chinese).
/// `ALL` keeps the variants' order: `LANG` holds a variant's index in it. Chinese strings are the keys:
/// other languages look them up in `l10n` and fall back to English.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang { En, Zh, ZhTw, Ja, Ko, Fr, Es, Ar, Tr, Vi }

impl Lang {
    pub const ALL: [Lang; 10] = [Lang::En, Lang::Zh, Lang::ZhTw, Lang::Ja, Lang::Ko, Lang::Fr, Lang::Es, Lang::Ar, Lang::Tr, Lang::Vi];
    /// The `language` preference value.
    pub fn code(self) -> &'static str { match self { Lang::Zh => "zh", Lang::ZhTw => "zh-TW", Lang::En => "en", Lang::Ja => "ja", Lang::Ko => "ko", Lang::Fr => "fr", Lang::Es => "es", Lang::Ar => "ar", Lang::Tr => "tr", Lang::Vi => "vi" } }
    /// The language's own name, as Settings lists it.
    pub fn name(self) -> &'static str { match self { Lang::Zh => "简体中文", Lang::ZhTw => "繁體中文", Lang::En => "English", Lang::Ja => "日本語", Lang::Ko => "한국어", Lang::Fr => "Français", Lang::Es => "Español", Lang::Ar => "العربية", Lang::Tr => "Türkçe", Lang::Vi => "Tiếng Việt" } }
}

pub fn lang() -> Lang { Lang::ALL.get(LANG.load(Ordering::Relaxed) as usize).copied().unwrap_or(Lang::En) }
/// Not Chinese: English, or a language that shows English where it has no string yet.
pub fn english() -> bool { lang() != Lang::Zh }
/// 外观 › 动画 is 丰富: folding, the selection and hover animate too (else they answer at once).
pub fn motion_high() -> bool { MOTION_HIGH.load(Ordering::Relaxed) }
/// 打字机模式 is on (typewriter.rs).
pub fn typewriter() -> bool { TYPEWRITER.load(Ordering::Relaxed) }
/// 外观 › 标题 (#558): 0 the theme's size, 1 small, 2 hidden (`Preferences::title_size`).
pub fn title_mode() -> u8 { TITLE_MODE.load(Ordering::Relaxed) }
fn title_mode_of(pref: &str) -> u8 { match pref { "small" => 1, "hidden" => 2, _ => 0 } }
/// 外观 › 默认页宽 (#585, #604): the width of a document that hasn't picked its own in 「…」.
pub fn page_width() -> crate::store::PageWidth { [crate::store::PageWidth::Standard, crate::store::PageWidth::Wide, crate::store::PageWidth::Full][PAGE_WIDTH.load(Ordering::Relaxed) as usize % 3] }
fn page_width_of(pref: &str) -> u8 { match pref { "wide" => 1, "full" => 2, _ => 0 } }
/// 外观 › 文档信息: the row under a title with when it was made and last changed (`editor/reading.rs`).
pub fn doc_info() -> bool { DOC_INFO.load(Ordering::Relaxed) }
/// 段落聚焦 is on (typewriter.rs).
pub fn paragraph_focus() -> bool { PARAGRAPH_FOCUS.load(Ordering::Relaxed) }
pub fn tr(zh: &'static str, en: &'static str) -> &'static str { match lang() { Lang::Zh => zh, Lang::En => en, l => crate::l10n::get(l, zh).unwrap_or(en) } }
pub(crate) fn app_name() -> &'static str { tr("轻羽", "QingYu") }
/// `localized_format!` for a given language: `zh` / `en` build the two
/// originals; other languages refill their translation of `template`.
pub fn localized(lang: Lang, template: &str, zh: impl FnOnce() -> String, en: impl FnOnce() -> String) -> String {
    match lang { Lang::Zh => zh(), Lang::En => en(), l => crate::l10n::refill(l, template, &zh()).unwrap_or_else(en) }
}

/// Browsers 打开链接 can offer, by the name `open -a` takes. Only the ones
/// this Mac actually has are listed; anything else is the system default.
const BROWSERS: [&str; 8] = ["Safari", "Google Chrome", "Microsoft Edge", "Firefox", "Arc", "Brave Browser", "Vivaldi", "Opera"];

/// At most this many besides 系统默认, so the row stays one line.
const BROWSERS_SHOWN: usize = 3;

/// The browsers installed here, in [`BROWSERS`] order (empty off macOS).
pub fn browsers() -> Vec<&'static str> {
    if !cfg!(target_os = "macos") {
        return vec![];
    }
    let user = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications"));
    BROWSERS
        .into_iter()
        .filter(|name| {
            let app = format!("{name}.app");
            Path::new("/Applications").join(&app).fs_exists() || user.as_ref().is_some_and(|u| u.join(&app).fs_exists())
        })
        .take(BROWSERS_SHOWN)
        .collect()
}

/// The browser a 打开链接 segment stands for (`0`: the system default, "").
pub fn browser_at(i: usize) -> String {
    i.checked_sub(1).and_then(|i| browsers().get(i).copied()).unwrap_or_default().to_string()
}
/// Whether ⌘N should make a Markdown file: the preferred 快捷新建 type; when
/// none is fixed, Markdown in a folder where it is at home (an Obsidian vault,
/// mostly `.md` files), else the last type created from the 新建 menu.
pub fn quick_new_markdown_in(markdown_folder: bool) -> bool { quick_new_markdown(&prefs(), markdown_folder) }

fn quick_new_markdown(p: &Preferences, markdown_folder: bool) -> bool {
    match p.new_default.as_str() { "markdown" => true, "doc" => false, _ => markdown_folder || p.last_new == "markdown" }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// Document theme id (themes.rs); empty in files from before themes, see `feishu`.
    pub theme: String,
    /// The old two-way switch, still written so older builds keep the base style.
    pub feishu: bool,
    /// Still written (true unless Chinese) so older builds show English for a language they lack.
    pub english: bool,
    /// `Lang::code`; empty in files from before it, where `english` decides.
    #[serde(default)]
    pub language: String,
    pub share_picture_background: String,
    pub share_picture_dark: Option<bool>,
    pub share_picture_mark: bool,
    /// Fetch `http(s)` images referenced by documents.
    pub remote_images: bool,
    /// Older builds' 快速新建笔记 switch. Read once: off clears that shortcut's key instead
    /// (`shortcuts::init`), and it is written back on; a cleared key is off now.
    pub quick_hotkey: bool,
    /// Look for a new version now and then (update.rs).
    pub auto_update: bool,
    /// 匿名使用统计: the `quiet` command line tool's daily counts of which
    /// commands ran (crates/cli/src/usage.rs reads it). None until the switch
    /// is touched: it then follows 自动检查更新, as before there was a switch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_stats: Option<bool>,
    /// Light or dark look: "light", "dark", or empty to follow the system.
    pub appearance: String,
    /// The last version that opened this library (changelog.rs).
    pub seen_version: String,
    /// 动画: "high" animates folding, the selection and hover; empty keeps them instant.
    pub motion: String,
    /// 快捷新建 (⌘N) 的默认类型: "doc", "markdown", or empty to repeat the last one.
    pub new_default: String,
    /// The type last created from the 新建 menu: "doc" or "markdown" (empty before any).
    pub last_new: String,
    /// 网页搜索 engine: "baidu", "bing", "duckduckgo"; empty is Google.
    pub search_engine: String,
    /// 启动时打开: true shows the default folder's page; false returns to the
    /// document read last (#234). Named `start_home` in older files.
    #[serde(alias = "start_home")]
    pub start_folder: bool,
    #[serde(default)]
    pub welcomed: bool,
    /// 打开链接: the browser a link opens in ("Safari", "Microsoft Edge"…),
    /// empty for the system default.
    pub browser: String,
    /// 外观 › 窗口背景: paint the window opaque instead of letting the desktop
    /// show through the sidebar material.
    pub opaque_window: bool,
    /// 外观 › 文档大纲 off: no heading outline (nor its button) beside the page.
    #[serde(default)]
    pub hide_outline: bool,
    /// 外观 › 文档大纲 右侧 (#518): the outline in the right margin instead of the left.
    #[serde(default)]
    pub outline_right: bool,
    /// 评论署名: the name comments from this computer carry; empty: the account's.
    #[serde(default)]
    pub comment_author: String,
    /// The sidebar hidden by hand (⌘\\ or its button): new main windows open with it hidden (#510).
    #[serde(default)]
    pub sidebar_closed: bool,
    /// 外观 › 界面字号: "small" or "large"; empty is the 13pt standard.
    pub ui_font: String,
    /// 外观 › 界面字体: the family the sidebar, menus and settings are drawn in
    /// (a system family name); empty is the platform's own sans.
    pub ui_family: String,
    /// 外观 › 文档字体: the family the note's body text and headings are drawn
    /// in (a system family name); empty follows the document theme.
    pub doc_family: String,
    /// 外观 › 代码字体 (#495): the family inline code and code blocks are drawn in
    /// (a system family name); empty follows the document theme's monospace face.
    #[serde(default)]
    pub code_family: String,
    /// 外观 › 正文字号: "small", "large" or "xlarge"; empty follows the
    /// document theme. Headings, tables and code keep the theme's ratio (themes::doc_len).
    #[serde(default)]
    pub doc_size: String,
    /// 外观 › 标题 (#558): the page title above the note, "small" (a first heading's size) or
    /// "hidden" (drawn only while the caret is in it or it is empty); empty is the theme's size.
    #[serde(default)]
    pub title_size: String,
    /// 外观 › 默认页宽: "wide" or "full"; empty is 标准. A document's own width wins.
    #[serde(default)]
    pub page_width: String,
    /// When 稍后 put off moving the library to real folders (Unix seconds; 0 never).
    pub migrate_later: u64,
    /// 查找 › `.*`: the find box takes regular expressions.
    pub find_regex: bool,
    /// 退格键回到标题: Backspace at the start of the body merges the first
    /// paragraph into the title (the default); off keeps the caret in the body.
    pub backspace_to_title: bool,
    /// 中英文之间自动加空格 (#293): typing puts a space between 汉字 and Latin
    /// letters or digits. Off by default.
    #[serde(default)]
    pub cjk_spacing: bool,
    /// 外观's font lists: 收藏 (both lists share it) and the last families
    /// picked for each, newest first.
    #[serde(default)]
    pub font_favorites: Vec<String>,
    #[serde(default)]
    pub recent_doc_fonts: Vec<String>,
    #[serde(default)]
    pub recent_ui_fonts: Vec<String>,
    #[serde(default)]
    pub recent_code_fonts: Vec<String>,
    /// 文档库 › 快速笔记保存到: the folder key quick notes go to; empty,
    /// or a top-level folder that is gone, is the first open top-level folder (2.8).
    #[serde(default, alias = "quick_note_root")]
    pub quick_note_folder: String,
    /// 文档库 › 快速笔记 › 子文件夹: folders inside that one, `/`-separated, made when missing; empty: its top.
    #[serde(default)]
    pub quick_note_path: String,
    /// 快速笔记 › 名称格式: the title a new quick note gets (`time::expand_date`); empty: untitled.
    #[serde(default)]
    pub quick_note_name: String,
    /// 网络与隐私 › 网络代理: the proxy sync, its sign-in and downloads go through (`127.0.0.1:7890`,
    /// `socks5://…`); empty follows the system's (`remote::proxy`).
    #[serde(default)]
    pub sync_proxy: String,
    /// 快速笔记 › 关闭时删除空白笔记: a quick note closed as it was made goes to the 回收站.
    #[serde(default)]
    pub quick_note_drop_empty: bool,
    /// 打字机模式 (typewriter.rs): the caret's line stays in the middle of the page.
    pub typewriter: bool,
    /// 段落聚焦 (typewriter.rs): the paragraph being written stays clear, the others fade.
    pub paragraph_focus: bool,
    /// Vim 编辑模式 (src/editor/vim.rs, from #286): the editor takes Vim's keys. Off by default.
    pub vim: bool,
    /// Vim 编辑模式 › 自动切换输入法: outside Insert the system input method steps aside
    /// (macOS, Windows). On by default (the struct's `serde(default)`).
    pub vim_ime: bool,
    /// 拼写和语法 › 输入时检查拼写 (src/spelling/): misspelled words get a red wavy line. On by
    /// default, as in TextEdit, Notes and Pages.
    pub spell_check: bool,
    /// 拼写和语法 › 检查语法 (macOS): grammar issues get a green one. Off by default, as TextEdit's
    /// 同时检查语法 is.
    pub grammar_check: bool,
    /// 拼写和语法 › 语言: a dictionary as the system names it (`en_GB`), or empty: each paragraph's own.
    pub spell_lang: String,
    /// 外观 › 文档信息: the row under the title (创建时间, 最近修改), on as in Feishu; each document
    /// picks its items or hides it (`store::InfoRow`).
    pub doc_info: bool,
    /// 编辑 › 插入图片的默认宽度: "" a new picture keeps its own size (no wider than the page),
    /// "fit" the page's width, "half" half of it.
    pub image_width: String,
}

/// A week between asks to move the library to real folders.
const MIGRATE_ASK_EVERY: u64 = 7 * 24 * 3600;
fn unix_now() -> u64 { web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// 稍后 on the move to real folders: remember when.
pub fn migrate_later() {
    let mut p = prefs();
    p.migrate_later = unix_now();
    let _ = save(&p);
}

/// Whether to ask about the move now: never put off, or a week since.
pub fn migrate_ask_due() -> bool { unix_now().saturating_sub(prefs().migrate_later) >= MIGRATE_ASK_EVERY }

/// Map a BCP 47 / POSIX locale tag to a supported interface language.
fn lang_for_locale(locale: &str) -> Option<Lang> {
    let mut parts = locale.split(['.', '@']).next().unwrap_or("").split(['-', '_']);
    let base = parts.next()?.to_ascii_lowercase();
    if base.is_empty() { return None; }
    if base == "zh" {
        // A script subtag decides (zh-Hans-HK is Simplified); otherwise the region does.
        let rest: Vec<String> = parts.map(str::to_ascii_lowercase).collect();
        let trad = rest.iter().find(|p| *p == "hans" || *p == "hant").map_or_else(|| rest.iter().any(|p| matches!(p.as_str(), "tw" | "hk" | "mo")), |s| s == "hant");
        return Some(if trad { Lang::ZhTw } else { Lang::Zh });
    }
    Lang::ALL.into_iter().find(|l| l.code() == base)
}

/// Pick the first supported system language; saved preferences still win.
fn system_lang() -> Lang {
    sys_locale::get_locales().find_map(|l| lang_for_locale(&l)).unwrap_or(Lang::En)
}

impl Default for Preferences {
    fn default() -> Self {
        let lang = system_lang();
        Preferences { theme: String::new(), feishu: true, english: lang != Lang::Zh, language: lang.code().into(), share_picture_background: String::new(), share_picture_dark: None, share_picture_mark: true, remote_images: true, quick_hotkey: true, auto_update: true, usage_stats: None, appearance: String::new(), seen_version: String::new(), motion: String::new(), new_default: String::new(), last_new: String::new(), search_engine: String::new(), start_folder: false, welcomed: false, browser: String::new(), opaque_window: false, hide_outline: false, outline_right: false, comment_author: String::new(), sidebar_closed: false, ui_font: String::new(), ui_family: String::new(), doc_family: String::new(), code_family: String::new(), doc_size: String::new(), title_size: String::new(), page_width: String::new(), migrate_later: 0, find_regex: false, backspace_to_title: true, cjk_spacing: false, font_favorites: vec![], recent_doc_fonts: vec![], recent_ui_fonts: vec![], recent_code_fonts: vec![], quick_note_folder: String::new(), quick_note_path: String::new(), quick_note_name: String::new(), quick_note_drop_empty: false, sync_proxy: String::new(), typewriter: false, paragraph_focus: false, vim: false, vim_ime: true, spell_check: true, grammar_check: false, spell_lang: String::new(), doc_info: true, image_width: String::new() }
    }
}

impl Preferences {
    pub fn theme_id(&self) -> String {
        if !self.theme.is_empty() { self.theme.clone() } else if self.feishu { "feishu".into() } else { "craft".into() }
    }
    pub fn lang(&self) -> Lang {
        if matches!(self.language.as_str(), "zh-TW" | "zh-Hant") { return Lang::ZhTw; }
        Lang::ALL.into_iter().find(|l| l.code() == self.language).unwrap_or(if self.english { Lang::En } else { Lang::Zh })
    }
    pub fn set_lang(&mut self, lang: Lang) {
        self.language = lang.code().into();
        self.english = lang != Lang::Zh;
    }
}

fn path() -> std::path::PathBuf { crate::store::Store::settings_dir().join("preferences.json") }

/// Show the interface in `lang` without saving it (first launch, before the library exists).
pub(crate) fn show_lang(lang: Lang) {
    let mut p = prefs();
    p.set_lang(lang);
    apply(p);
}

/// The preferences: this computer's (应用级), the document theme, font and
/// 正文字号 the top-level folder in front's own (W21: they go with its folder).
pub fn load() {
    let mut p = fdl_core::vfs::read(path()).ok().and_then(|b| serde_json::from_slice::<Preferences>(&b).ok()).unwrap_or_default();
    if let Some(root) = look_dir() {
        let look = crate::store::Store::look_at(&root);
        let d = Preferences::default();
        p.theme = look.theme.unwrap_or(d.theme);
        p.feishu = look.feishu.unwrap_or(d.feishu);
        p.doc_family = look.doc_family.unwrap_or(d.doc_family);
        p.doc_size = look.doc_size.unwrap_or(d.doc_size);
    }
    // Tests read the interface in English, whatever the machine's language or
    // the preferences a `QUIET_MD_HOME` holds; one that needs another language says so.
    #[cfg(test)]
    p.set_lang(Lang::En);
    apply(p);
}

/// The top-level folder whose look is in use: the one in front, when a top-level folder is open.
fn look_dir() -> Option<std::path::PathBuf> {
    let root = crate::store::Store::active_dir();
    (has_folders() && root.join(crate::store::INTERNAL).exists()).then_some(root)
}

/// Whether any top-level folder is open (none before first launch picks one).
fn has_folders() -> bool { HAS_FOLDERS.load(Ordering::Relaxed) }
static HAS_FOLDERS: AtomicBool = AtomicBool::new(false);
pub(crate) fn set_has_folders(on: bool) { HAS_FOLDERS.store(on, Ordering::Relaxed); }

/// Another top-level folder came to the front: its own look (theme, document font,
/// themes folder) takes over in every window. Changing look between top-level folders is
/// meant (W21).
pub(crate) fn top_switched(cx: &mut App) {
    let before = prefs();
    load();
    let now = prefs();
    if (now.theme_id(), &now.doc_family) == (before.theme_id(), &before.doc_family) && themes::dir() == *THEMES_DIR.lock().unwrap() { return }
    *THEMES_DIR.lock().unwrap() = themes::dir();
    crate::disk_watch::look_again();
    themes::load(&now.theme_id(), themes::all_loaded(), || cx.text_system().all_font_names());
    check_fonts(cx);
    for w in cx.windows() {
        if let Some(h) = w.downcast::<Workspace>() { let _ = h.update(cx, |ws, _, cx| { ws.history_limit = ws.store.history_limit(); refresh_all(ws, cx) }); }
    }
}
static THEMES_DIR: std::sync::Mutex<std::path::PathBuf> = std::sync::Mutex::new(std::path::PathBuf::new());

fn apply(p: Preferences) {
    FEISHU.store(p.feishu, Ordering::Relaxed);
    LANG.store(p.lang() as u8, Ordering::Relaxed);
    #[cfg(target_family = "wasm")]
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) { doc.set_title(app_name()); }
    crate::model::set_untitled(translate(crate::model::UNTITLED, p.lang()));
    MOTION_HIGH.store(p.motion == "high", Ordering::Relaxed);
    TYPEWRITER.store(p.typewriter, Ordering::Relaxed);
    DOC_INFO.store(p.doc_info, Ordering::Relaxed);
    PARAGRAPH_FOCUS.store(p.paragraph_focus, Ordering::Relaxed);
    TITLE_MODE.store(title_mode_of(&p.title_size), Ordering::Relaxed);
    PAGE_WIDTH.store(page_width_of(&p.page_width), Ordering::Relaxed);
    VIM.store(p.vim, Ordering::Relaxed);
    VIM_IME.store(p.vim_ime, Ordering::Relaxed);
    SPELL_CHECK.store(p.spell_check, Ordering::Relaxed);
    GRAMMAR_CHECK.store(p.grammar_check, Ordering::Relaxed);
    *SPELL_LANG.write().unwrap_or_else(|e| e.into_inner()) = p.spell_lang.clone();
    // Before the themes are read (startup) the base comes from `feishu`.
    themes::select(&p.theme_id());
    themes::set_doc_font(&p.doc_family);
    themes::set_doc_size(&p.doc_size);
    themes::set_code_font(&p.code_family);
    theme::set_ui_family(&p.ui_family);
    *PREFS.write().unwrap() = Some(p);
}

/// Startup and each new window: with a font chosen, read the installed
/// families once so one that has been uninstalled since falls back to the
/// default face (`fonts::store`) instead of GPUI's last resort, and note which
/// punctuation it draws itself (`fonts::probe`). Without one, fonts stay
/// unenumerated; only whether the Chinese punctuation face is here is
/// looked up (`fonts::check_cjk_punct`).
pub fn check_fonts(cx: &App) {
    crate::fonts::check_cjk_punct(cx);
    let p = prefs();
    if p.ui_family.trim().is_empty() && p.doc_family.trim().is_empty() && p.code_family.trim().is_empty() { return }
    crate::fonts::families(cx);
    load_downloaded(&p.doc_family, cx);
    crate::fonts::probe(&p.doc_family, cx);
    crate::fonts::probe(&p.ui_family, cx);
    themes::set_doc_font(&p.doc_family);
    themes::set_code_font(&p.code_family);
    theme::set_ui_family(&p.ui_family);
}

/// A document font from 设置's download list: registered if this run has
/// it, else read from the cache (`Mode::Cache`: a deleted or damaged copy is
/// not fetched behind the reader's back; the font row offers it again and
/// the default face stands in, as for an uninstalled font).
fn load_downloaded(family: &str, cx: &App) {
    use crate::font_downloads as fd;
    let Some(e) = fd::by_family(family) else { return };
    if fd::register(&e.id, cx.text_system()) { crate::fonts::added(&e.family); return }
    if fd::on_disk(&e.id) { fd::want(&e.id, fd::Mode::Cache); }
}

/// The download list's font picked while it was still on its way (its id):
/// it becomes the document font when it arrives.
static PENDING_DOC: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// A downloadable font arrived or failed (`font_downloads::Changed`, every
/// window): a pending pick takes effect or is dropped with a toast (the font
/// in use stays); the document font in use starts drawing in it.
pub fn font_changed(cx: &mut App) {
    use crate::font_downloads as fd;
    let c = cx.global::<fd::Changed>().clone();
    let Some(e) = fd::entry(&c.id) else { return };
    let pending = { let mut p = PENDING_DOC.lock().unwrap(); if p.as_deref() == Some(c.id.as_str()) { p.take() } else { None } };
    let uses = prefs().doc_family.eq_ignore_ascii_case(&e.family);
    let ws = cx.active_window().or_else(|| cx.windows().first().copied()).and_then(|w| w.downcast::<Workspace>());
    // Picked from a cache that turned out damaged: download it after all.
    if !c.ok && c.error.is_none() && pending.is_some() {
        *PENDING_DOC.lock().unwrap() = pending;
        fd::want(&c.id, fd::Mode::Now);
        return;
    }
    if !c.ok {
        if pending.is_some() && let Some(w) = ws {
            let msg = crate::localized_format!("{} 下载失败，继续使用原来的字体：{}", "Downloading {} failed; the current font stays: {}", e.name(), c.error.clone().unwrap_or_default());
            let _ = w.update(cx, |ws, _, cx| ws.show_toast_kind(ui::ToastKind::Error, &msg, cx));
        }
        return;
    }
    if !(uses || pending.is_some()) { return }
    // Xiaolai registers when a board first needs it; as a document font, now.
    fd::register(&e.id, cx.text_system());
    crate::fonts::added(&e.family);
    let family = e.family.clone();
    match (pending, ws) {
        (Some(_), Some(w)) => { let _ = w.update(cx, |ws, _, cx| ws.set_pref(|p| p.doc_family = family, cx)); }
        _ => {
            crate::fonts::probe(&family, cx);
            themes::set_doc_font(&family);
            for w in cx.windows() {
                if let Some(h) = w.downcast::<Workspace>() { let _ = h.update(cx, |ws, _, cx| refresh_all(ws, cx)); }
            }
        }
    }
}

/// Tell the OS which look the app wants (macOS: the window material, menus
/// and dialogs follow it); empty follows the system.
pub fn apply_appearance(pref: &str) {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc::{class, msg_send, sel, sel_impl};
        use objc::runtime::Object;
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let name = match pref { "light" => Some(c"NSAppearanceNameAqua"), "dark" => Some(c"NSAppearanceNameDarkAqua"), _ => None };
        let look: *mut Object = match name {
            Some(n) => { let s: *mut Object = msg_send![class!(NSString), stringWithUTF8String: n.as_ptr()]; msg_send![class!(NSAppearance), appearanceNamed: s] }
            None => std::ptr::null_mut(),
        };
        let _: () = msg_send![app, setAppearance: look];
    }
    #[cfg(not(target_os = "macos"))]
    let _ = pref;
}

/// Draw light or dark as the preference and the system say; true when the look changed.
pub fn sync_dark(cx: &App) -> bool {
    let on = match prefs().appearance.as_str() {
        "light" => false,
        "dark" => true,
        _ => matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    };
    let changed = theme::set_dark(on);
    if changed { themes::touch(); }
    changed
}

/// The current preferences (loaded on first use).
static VIM: AtomicBool = AtomicBool::new(false);
static VIM_IME: AtomicBool = AtomicBool::new(true);
/// Vim 编辑模式 is on (read on every key and frame, so not through `prefs()`).
pub fn vim() -> bool { VIM.load(Ordering::Relaxed) }
/// Vim 编辑模式 › 自动切换输入法.
pub fn vim_ime() -> bool { VIM_IME.load(Ordering::Relaxed) }
static SPELL_CHECK: AtomicBool = AtomicBool::new(true);
static GRAMMAR_CHECK: AtomicBool = AtomicBool::new(false);
static SPELL_LANG: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());
/// 输入时检查拼写 (read on every frame and from the checking thread, so not through `prefs()`).
pub fn spell_check() -> bool { SPELL_CHECK.load(Ordering::Relaxed) }
/// 检查语法.
pub fn grammar_check() -> bool { GRAMMAR_CHECK.load(Ordering::Relaxed) }
/// 拼写和语法 › 语言: empty for each paragraph's own.
pub fn spell_lang() -> String { SPELL_LANG.read().unwrap_or_else(|e| e.into_inner()).clone() }

pub fn prefs() -> Preferences {
    if PREFS.read().unwrap().is_none() { load(); }
    PREFS.read().unwrap().clone().unwrap_or_default()
}

pub(crate) fn save(p: &Preferences) -> anyhow::Result<()> {
    use std::io::Write;
    let root = crate::store::Store::settings_dir();
    fdl_core::vfs::create_dir_all(&root)?;
    let tmp = root.join("preferences.json.tmp");
    let mut f = fdl_core::vfs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(p)?)?;
    f.sync_all()?;
    fdl_core::vfs::rename(tmp, path())?;
    // The document theme, font and 正文字号 are the top-level folder in front's (W21).
    if let Some(root) = look_dir() {
        let look = crate::store::FolderLook { theme: Some(p.theme.clone()), feishu: Some(p.feishu), doc_family: Some(p.doc_family.clone()), doc_size: Some(p.doc_size.clone()) };
        if crate::store::Store::look_at(&root) != look { crate::store::Store::save_look_at(&root, &look)?; }
    }
    apply(p.clone());
    Ok(())
}

/// Redraw every window's document after the theme or language changed.
pub(crate) fn refresh_all(this: &mut Workspace, cx: &mut Context<Workspace>) {
    fn refresh(ws: &mut Workspace, cx: &mut Context<Workspace>) {
        ws.settings_filter.update(cx, |f, cx| { f.placeholder_color = Theme::text_disabled(); f.set_placeholder(tr("搜索快捷键", "Search shortcuts"), cx) });
        ws.search.update(cx, |f, _| f.placeholder_color = Theme::text_disabled());
        if let Some(editor) = &ws.editor {
            editor.update(cx, |e, cx| { e.cache.borrow_mut().clear(); e.refresh_theme(); cx.notify(); });
        }
        cx.notify();
    }
    refresh(this, cx);
    // The other windows. Skip this workspace, and never read a window that is
    // mid-update (the one a click came from): GPUI panics on that, so ask
    // `is_active` first, which is None for a window on the update stack.
    let me = cx.entity_id();
    for w in cx.windows() {
        if let Some(h) = w.downcast::<Workspace>()
            && h.is_active(cx).is_some()
            && h.entity(cx).is_ok_and(|e| e.entity_id() != me)
        {
            let _ = h.update(cx, |ws, _, cx| refresh(ws, cx));
        }
    }
    crate::app::set_menus(cx);
    cx.refresh_windows();
}

/// A theme file in the user's editor; scripted runs only log it (they must
/// not start other apps).
fn open_in_editor(p: &std::path::Path, cx: &mut App) {
    if crate::devtools::scripted() { eprintln!("devtools: open {}", p.display()); return }
    cx.open_url(&format!("file://{}", p.display()));
}

/// Theme files are watched: saving one in an editor redraws at once. One watch for the app, every
/// window redrawn (#497: through `disk_watch`; where the system can't report changes, a look every
/// 0.8 s as before).
pub(crate) fn watch_themes(cx: &mut Context<Workspace>) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) { return }
    let mut last = themes::stamp();
    let mut watch = crate::disk_watch::Watch::default();
    cx.spawn(async move |_, cx| loop {
        // The folder may not be there yet (no theme of the user's): its parent says when it is.
        // It moves with the top-level folder in front, which wakes the loop (`disk_watch::look_again`).
        let dir = themes::dir();
        let target = if dir.exists() { Some(dir) } else { dir.parent().map(|p| p.to_path_buf()) };
        watch.follow(target.map(|path| crate::disk_watch::Target { path, deep: false }).into_iter().collect());
        watch.wait((!watch.covers()).then_some(std::time::Duration::from_millis(800)), cx.background_executor()).await;
        let now = cx.background_executor().spawn(async { themes::stamp() }).await;
        if now == last { continue }
        last = now;
        cx.update(|cx| for w in cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()) { let _ = w.update(cx, |w, _, cx| w.reload_themes(cx)); });
    }).detach();
}

// ---- the view

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page { #[default] General, Appearance, Editing, Shortcuts, Sync, Privacy, Agents, Changes, About }

impl Page {
    fn title(self) -> &'static str {
        match self {
            Page::General => tr("通用", "General"),
            Page::Appearance => tr("外观", "Appearance"),
            Page::Editing => tr("编辑", "Editing"),
            Page::Shortcuts => tr("快捷键", "Shortcuts"),
            Page::Sync => tr("存储与同步", "Storage & Sync"),
            Page::Privacy => tr("网络与隐私", "Network & Privacy"),
            Page::Agents => tr("Agent", "Agent"),
            Page::Changes => tr("改动记录", "Changes"),
            Page::About => tr("关于", "About"),
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Page::General => "view-settings",
            Page::Appearance => "palette",
            Page::Editing => "pen-line",
            Page::Shortcuts => "keyboard",
            Page::Sync => "cloud",
            Page::Privacy => "lock",
            Page::Agents => "code",
            Page::Changes => "restore",
            Page::About => "info",
        }
    }
}

/// The sidebar list, one evenly spaced run (ten rows need no unlabelled
/// groups); `None` is 回收站 (its own view, shown with this sidebar). 改动记录 only
/// once some folder has a history (docs/design/agent-safety-net.md).
const NAV: [Option<Page>; 10] = [Some(Page::General), Some(Page::Appearance), Some(Page::Editing), Some(Page::Agents), Some(Page::Shortcuts), Some(Page::Sync), Some(Page::Privacy), Some(Page::Changes), None, Some(Page::About)];

// ---- controls (switch on the accent, 30pt buttons, grouped rows)

const COLUMN_W: f32 = 640.;

/// A titled group: the caption above, then the rows in one card, split by
/// `Separator`s.
pub(crate) fn group(id: impl Into<ElementId>, title: Option<&'static str>, rows: Vec<AnyElement>) -> Div {
    let n = rows.len();
    let mut card = Card::new(id).w_full().overflow_hidden();
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(div().w_full().flex().flex_col().child(r));
        if i + 1 < n { card = card.child(Separator::new()); }
    }
    // the caption hangs over its own card (`label_gap`), sections stand `section_gap` apart
    div().w_full().flex().flex_col().gap(px(crate::design::geo().label_gap)).children(title.map(caption)).child(card)
}

pub(crate) fn caption(t: &'static str) -> Div {
    if crate::design::touch() {
        return crate::design::mobile::section_header(t).pl(px(crate::design::mobile::ROW_PX)).pr(px(0.)).pt(px(4.)).pb(px(4.));
    }
    div().px(px(4.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 5.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::sidebar_section()).child(t)
}

/// Mobile settings group: `mobile::section_header` + `ListGroup` (auto-applying `ends` and text-aligned `rule`s) + optional `mobile::section_footer`.
pub(crate) fn phone_group(id: impl Into<ElementId>, title: Option<&'static str>, footer: Option<&'static str>, rows: Vec<crate::design::mobile::ListRow>) -> Div {
    use crate::design::mobile::{self, ListGroup};
    let n = rows.len();
    let mut card = ListGroup::new(id).mx(px(0.));
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(r.rule(i + 1 < n).ends(i == 0, i + 1 == n));
    }
    div().w_full().flex().flex_col()
        .when_some(title, |d, t| d.child(mobile::section_header(t).pl(px(mobile::ROW_PX)).pr(px(0.)).pt(px(4.)).pb(px(8.))))
        .child(card)
        .when_some(footer, |d, f| d.child(mobile::section_footer(f).px(px(mobile::ROW_PX))))
}

/// Mobile settings group that mixes `ListRow`s with custom full-width rows (fields, previews, storage bars).
pub(crate) fn phone_group_mixed(id: impl Into<ElementId>, title: Option<&'static str>, footer: Option<&'static str>, rows: Vec<AnyElement>) -> Div {
    use crate::design::mobile::{self, ListGroup};
    let n = rows.len();
    let mut card = ListGroup::new(id).mx(px(0.));
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(div().relative().w_full().child(r)
            .when(i + 1 < n, |d| d.child(div().absolute().bottom_0().left(px(mobile::ROW_PX)).right(px(mobile::ROW_PX)).h(px(0.5)).bg(mobile::tone::hairline()))));
    }
    div().w_full().flex().flex_col()
        .when_some(title, |d, t| d.child(mobile::section_header(t).pl(px(mobile::ROW_PX)).pr(px(0.)).pt(px(4.)).pb(px(8.))))
        .child(card)
        .when_some(footer, |d, f| d.child(mobile::section_footer(f).px(px(mobile::ROW_PX))))
}

/// A full-width text field row inside `phone_group_mixed`, aligned with `ListRow` padding.
pub(crate) fn phone_field_row(title: &'static str, field: impl IntoElement) -> AnyElement {
    use crate::design::mobile::{self, tone};
    let t17 = crate::phone::text(17.);
    div().w_full().px(px(mobile::ROW_PX)).py(px(12.)).flex().flex_col().gap(px(8.))
        .child(div().text_size(px(t17)).line_height(px(t17 + 5.)).text_color(tone::title()).child(title))
        .child(field)
        .into_any_element()
}

fn settings_heading(title: &'static str, phone: bool) -> Div {
    // a phone's page heads as large as 设置's list it came from
    let d = div().flex_1().min_w_0().px(px(4.)).child(title);
    if phone { d.text_size(px(28.)).line_height(px(34.)).font_weight(FontWeight::BOLD) } else { d.text_size(px(22.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD) }
}

/// One setting: `design::Item`, its control on the right.
pub(crate) fn row(title: impl Into<SharedString>, desc: Option<SharedString>, control: impl IntoElement) -> Div {
    div().w_full().child(crate::design::Item::new(title).description(desc).child(control))
}

/// `row` whose control is too wide to share a phone's line with the title: there it goes
/// under the description, across the row.
pub(crate) fn wide_row(title: impl Into<SharedString>, desc: Option<SharedString>, control: impl IntoElement) -> Div {
    div().w_full().child(crate::design::Item::new(title).description(desc).wide(true).child(control))
}

fn desc(s: &'static str) -> Option<SharedString> { Some(s.into()) }

/// A `Switch` that takes the click (the switch itself only draws).
pub(crate) fn switch(id: impl Into<ElementId>, on: bool) -> crate::design::focus::Focusable {
    let id = id.into();
    let control = if crate::design::touch() { crate::design::mobile::Switch::new(on).into_any_element() } else { Switch::new(on).keyed(id.clone()).into_any_element() };
    crate::design::focus::focusable(div().id(id).flex_none().flex().items_center().cursor_control().child(control), 10.)
}

/// 外观 › 主题 CSS (duplicate, edit, restore a theme's stylesheet): hidden in
/// this release while editing themes by hand settles.
const THEME_CSS: bool = false;

/// An open dropdown on 通用 (see `Workspace::select`): its choices, which one
/// is picked and which is highlighted, and what picking one does.
pub struct PrefMenu {
    id: SharedString,
    labels: Vec<SharedString>,
    selected: usize,
    focused: usize,
    on: std::rc::Rc<dyn Fn(&mut Workspace, usize, &mut Context<Workspace>)>,
}

/// Which family a font list picks: the note's text, its code (#495) or the interface's.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FontTarget { Doc, Code, Ui }

impl FontTarget {
    fn key(self) -> &'static str { match self { FontTarget::Doc => "doc", FontTarget::Code => "code", FontTarget::Ui => "ui" } }
    /// The family in use ("" follows the theme / the platform).
    fn current(self) -> String { let p = prefs(); match self { FontTarget::Doc => p.doc_family, FontTarget::Code => p.code_family, FontTarget::Ui => p.ui_family } }
    /// Its 最近使用.
    fn recent(self, p: &Preferences) -> &Vec<String> { match self { FontTarget::Doc => &p.recent_doc_fonts, FontTarget::Code => &p.recent_code_fonts, FontTarget::Ui => &p.recent_ui_fonts } }
    /// The first row of the list: put the setting back to the default.
    fn reset_label(self) -> &'static str {
        match self { FontTarget::Doc | FontTarget::Code => tr("跟随主题", "Theme default"), FontTarget::Ui => tr("跟随系统字体", "System font") }
    }
    /// The family `family` is shown in for now (`Workspace::show_font`), or for good.
    fn show(self, family: &str) {
        match self { FontTarget::Doc => themes::set_doc_font(family), FontTarget::Code => themes::set_code_font(family), FontTarget::Ui => theme::set_ui_family(family) }
    }
}

/// 外观 › 文档字体 / 界面字体: the open font list. Its search field filters the
/// system's families (`crate::fonts`, read once per run); ↑ / ↓ walk the
/// list, ↩ picks.
pub struct FontMenu {
    pub field: Entity<TextField>,
    target: FontTarget,
    /// The row the arrow keys or the pointer are on (a font can be listed
    /// twice: in 收藏 and in its section). Reset when the rows change.
    focused: Option<usize>,
    /// 其他语言和符号 is open.
    others: bool,
    /// The family the page shows for now (hover / arrows), until the list
    /// closes: picked, it stays; else the saved one comes back.
    previewing: Option<String>,
    preview_task: Option<Task<()>>,
    /// The list is virtual (hundreds of families, each shaped in its own
    /// face) and follows the arrow keys.
    scroll: UniformListScrollHandle,
    _sub: Subscription,
}

/// A row of a font list.
#[derive(Clone, Debug, PartialEq)]
enum Choice {
    /// 跟随主题 / 跟随系统字体.
    Reset,
    /// A section's caption (收藏, 最近使用, a class).
    Header(SharedString),
    /// An installed family, or (`dl`) one of `font_downloads`'s fonts.
    /// `flat`: outside its class's section (收藏, 最近使用, a search), so it
    /// says what it is.
    Font { family: String, dl: Option<&'static str>, flat: bool },
    /// 其他语言和符号 (how many), open or not.
    Others(usize, bool),
}

impl Choice {
    /// What focus and picking go by: "" for the reset, the family, or
    /// `DOWNLOAD` and the font's id.
    fn key(&self) -> Option<String> {
        match self {
            Choice::Reset => Some(String::new()),
            Choice::Font { dl: Some(id), .. } => Some(format!("{DOWNLOAD}{id}")),
            Choice::Font { family, .. } => Some(family.clone()),
            _ => None,
        }
    }
}

/// What marks a download row's key.
const DOWNLOAD: char = '\u{1}';

/// The family a key draws in, if it can be shown now ("" for the reset; a
/// download that isn't here yet: None).
fn key_family(key: &str, cx: &App) -> Option<String> {
    let Some(id) = key.strip_prefix(DOWNLOAD) else { return Some(key.to_string()) };
    let e = crate::font_downloads::entry(id)?;
    (crate::font_downloads::fonts(id).is_some() || crate::fonts::installed(&e.family, cx)).then(|| e.family.clone())
}

/// The sections in the interface language's order: the CJK classes first
/// for Chinese, Japanese and Korean, the Latin ones first otherwise.
fn class_order(lang: Lang) -> [crate::font_classes::Class; 8] {
    use crate::font_classes::Class::*;
    if matches!(lang, Lang::Zh | Lang::ZhTw | Lang::Ja | Lang::Ko) { [Hei, Song, Kai, Yuan, Mono, LatinSans, LatinSerif, Other] } else { [LatinSans, LatinSerif, Mono, Hei, Song, Kai, Yuan, Other] }
}

/// What a row's font is (a download's from the catalog).
fn font_info(family: &str, dl: Option<&crate::font_downloads::Entry>) -> crate::font_classes::Info {
    use crate::font_classes::{guess, info, Class, Info};
    if let Some(e) = dl {
        let cjk = e.group == crate::font_downloads::Group::Cjk || e.id == "maple-mono-cn";
        // a Chinese font in the catalog covers simplified Chinese (tools/fonts/stage.py checks)
        let han = if cjk { 1. } else { 0. };
        return Info { class: e.class(), latin: true, han, trad: cjk, kana: false, hangul: false, arabic: false, symbol: false, other_lang: false };
    }
    let mut i = info(family).unwrap_or_else(|| guess(family));
    if let Some(c) = crate::font_classes::known(family) { i.class = c; }
    if i.class == Class::Other && i.latin && !i.symbol { i.class = Class::LatinSans; }
    i
}

/// Folded under 其他语言和符号: symbol faces, and faces for another script
/// than the interface's (Arabic faces stay out for the Arabic interface).
fn folded(i: &crate::font_classes::Info, lang: Lang) -> bool {
    let own = match lang { Lang::Ar => i.arabic, Lang::Ko => i.hangul, Lang::Ja => i.kana, _ => false };
    i.symbol || i.other_lang && !own
}

/// Within a section, what suits the interface language first.
fn rank(i: &crate::font_classes::Info, lang: Lang) -> u8 {
    match lang {
        Lang::Zh => if i.simplified() { 0 } else if i.han > 0.2 { 1 } else { 2 },
        Lang::ZhTw => if i.trad { 0 } else { 1 },
        Lang::Ja => if i.kana { 0 } else { 1 },
        Lang::Ko => if i.hangul { 0 } else { 1 },
        _ => if i.latin { 0 } else { 1 },
    }
}

/// 外观's font list. Without a search: the reset, 收藏, 最近使用 (5 at most),
/// then a section per class (`font_classes`) in the interface language's
/// order, the installed families and (文档字体) the downloadable fonts, then
/// 其他语言和符号 folded. A search lists every match, flat.
fn font_choices(term: &str, target: FontTarget, others: bool, cx: &App) -> Vec<Choice> {
    let downloads: Vec<&'static crate::font_downloads::Entry> = if target == FontTarget::Doc { crate::font_downloads::listed().collect() } else { vec![] };
    let p = prefs();
    arrange(term, others, &crate::fonts::families(cx), &downloads, &p.font_favorites, target.recent(&p), lang(), target == FontTarget::Code)
}

/// `font_choices` from its inputs.
/// `mono_first`: 代码字体's list leads with the monospace faces.
#[allow(clippy::too_many_arguments)]
fn arrange(term: &str, others: bool, families: &[String], downloads: &[&'static crate::font_downloads::Entry], favorites: &[String], recent: &[String], lang: Lang, mono_first: bool) -> Vec<Choice> {
    use crate::font_downloads as fd;
    // installed families, minus those the download list holds
    let mut all: Vec<(String, Option<&'static fd::Entry>)> = families.iter().filter(|f| !downloads.iter().any(|d| d.family.eq_ignore_ascii_case(f))).map(|f| (f.clone(), None)).collect();
    all.extend(downloads.iter().map(|d| (d.family.clone(), Some(*d))));
    let name = |f: &str, d: Option<&fd::Entry>| d.map_or_else(|| f.to_string(), |d| d.name().to_string());
    let font = |f: &str, d: Option<&'static fd::Entry>, flat: bool| Choice::Font { family: f.to_string(), dl: d.map(|d| d.id.as_str()), flat };
    let mut order = class_order(lang);
    if mono_first && let Some(i) = order.iter().position(|c| *c == crate::font_classes::Class::Mono) { order[..=i].rotate_right(1); }
    let sort_key = |(f, d): &(String, Option<&'static fd::Entry>)| { let i = font_info(f, *d); (order.iter().position(|c| *c == i.class), rank(&i, lang), d.is_some(), crate::font_classes::known_rank(f), name(f, *d).to_lowercase()) };
    let term = term.trim().to_lowercase();
    if !term.is_empty() {
        let mut hits: Vec<_> = all.into_iter().filter(|(f, d)| f.to_lowercase().contains(&term) || fdl_core::spell::matches(f, &term) || d.is_some_and(|d| d.zh.to_lowercase().contains(&term) || fdl_core::spell::matches(&d.zh, &term) || d.en.to_lowercase().contains(&term))).collect();
        hits.sort_by_cached_key(sort_key);
        return hits.iter().map(|(f, d)| font(f, *d, true)).collect();
    }
    let find = |f: &String| all.iter().find(|(a, _)| a.eq_ignore_ascii_case(f)).cloned();
    let mut list = vec![Choice::Reset];
    for (label, picks) in [(tr("收藏", "Favorites"), favorites), (tr("最近使用", "Recent"), recent)] {
        let rows: Vec<_> = picks.iter().filter_map(find).take(5).collect();
        if rows.is_empty() { continue }
        list.push(Choice::Header(label.into()));
        list.extend(rows.iter().map(|(f, d)| font(f, *d, true)));
    }
    let (mut shown, mut hidden): (Vec<_>, Vec<_>) = all.into_iter().partition(|(f, d)| !folded(&font_info(f, *d), lang));
    shown.sort_by_cached_key(sort_key);
    hidden.sort_by_cached_key(|(f, _)| f.to_lowercase());
    let mut class = None;
    for (f, d) in &shown {
        let c = font_info(f, *d).class;
        if class != Some(c) { list.push(Choice::Header(c.label().into())); class = Some(c); }
        list.push(font(f, *d, false));
    }
    if !hidden.is_empty() {
        list.push(Choice::Others(hidden.len(), others));
        if others { list.extend(hidden.iter().map(|(f, d)| font(f, *d, true))); }
    }
    list
}

/// A row's sample, in the interface language.
fn font_sample() -> &'static str {
    match lang() {
        Lang::Zh | Lang::ZhTw => "永和九年 The quick brown fox",
        Lang::Ja => "いろはにほへと The quick brown fox",
        Lang::Ko => "다람쥐 헌 쳇바퀴 The quick brown fox",
        Lang::Ar => "أبجد هوز The quick brown fox",
        _ => "The quick brown fox jumps",
    }
}

/// A font row: its name (the interface's face), a sample in its own face
/// (下载后可预览 for a download not here yet), what it is (西文, 繁体为主 …,
/// 试用), then a check when in use, a download's size or progress, its
/// delete button, and the star that keeps it in 收藏.
/// `key` / `row` / `target`: what hovering previews and a click picks.
#[allow(clippy::too_many_arguments)]
fn font_row(family: &str, dl: Option<&'static str>, flat: bool, g: SharedString, focused: bool, current: &str, (key, row, target): (String, usize, FontTarget), cx: &mut Context<Workspace>) -> Div {
    use crate::font_downloads as fd;
    let e = dl.and_then(fd::entry);
    let zh = matches!(lang(), Lang::Zh | Lang::ZhTw);
    let info = font_info(family, e);
    let small = |t: String| div().flex_none().text_size(px(crate::design::geo().text_xs)).text_color(crate::design::color::muted_foreground()).child(t);
    let tag = |t: &str| crate::design::Badge::new(t.to_string());
    let here = e.is_none_or(|e| fd::on_disk(&e.id) || crate::fonts::installed(&e.family, cx) && !fd::registered(&e.id));
    let drawable = e.is_none_or(|e| crate::fonts::installed(&e.family, cx) || fd::fonts(&e.id).is_some() && fd::register(&e.id, cx.text_system()));
    let mut tags: Vec<&str> = vec![];
    if zh && !info.class.cjk() && info.han < 0.2 && !folded(&info, lang()) && (flat || info.class == crate::font_classes::Class::Mono) { tags.push(tr("西文", "Latin")); }
    if lang() == Lang::Zh && info.partial_han() { tags.push(if info.trad { tr("繁体为主", "Traditional") } else { tr("部分中文", "Partial Chinese") }); }
    if e.is_some_and(|e| e.trial) { tags.push(tr("试用", "Trial")); }
    let picked = family.eq_ignore_ascii_case(current);
    let status = match e {
        Some(e) if fd::pending(&e.id) => small(format!("{:.0}%", fd::progress(&e.id) * 100.)).into_any_element(),
        Some(e) if !here => {
            let mb = e.size() as f64 / 1e6;
            div().flex_none().flex().items_center().gap(px(4.)).child(small(if mb < 10. { format!("{mb:.1} MB") } else { format!("{mb:.0} MB") }))
                .child(crate::design::icon("download", 14., crate::design::color::muted_foreground())).into_any_element()
        }
        _ => div().flex_none().w(px(16.)).flex().justify_center().when(picked, |d| d.child(crate::design::icon("check", 14., crate::design::color::foreground()))).into_any_element(),
    };
    let fav = prefs().font_favorites.iter().any(|f| f.eq_ignore_ascii_case(family));
    let label: SharedString = e.map_or_else(|| family.to_string(), |e| e.name().to_string()).into();
    let sample = if drawable { div().font_family(SharedString::from(family.to_string())).text_color(crate::design::color::muted_foreground()).child(font_sample()) }
        else { div().text_color(crate::design::color::disabled()).child(tr("下载后可预览", "Preview after download")) };
    let (del, star) = (dl.map(str::to_string), family.to_string());
    let hover_key = key.clone();
    div().w_full().flex().flex_col().relative().children(crate::devtools::row_probe(label.clone())).child(MenuItem::new(g.clone()).selected(focused)
        // Touch: a tap's pointer would preview the font under it; a tap picks.
        .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && !crate::design::touch() { w.preview_font(hover_key.clone(), row, cx) }))
        .on_click(cx.listener(move |w, _, window, cx| w.pick_font(key.clone(), target, window, cx)))
        .child(div().flex_none().w(px(if crate::design::touch() { 120. } else { 150. })).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ui::ui_text(label)))
        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_size(px(theme::ui_font())).child(sample))
        .children(tags.into_iter().map(tag))
        .child(status)
        .when(e.is_some_and(|e| fd::on_disk(&e.id) && !fd::pending(&e.id)), |d| d.child(div().relative().children(crate::devtools::anchor_probe(format!("font-del-{}", del.clone().unwrap_or_default())))
            .child(Button::ghost(SharedString::from(format!("font-del-{}", del.clone().unwrap_or_default()))).sized(ButtonSize::Xs).icon("bin")
            .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); if let Some(id) = &del { w.delete_download(id, cx) } })))))
        .child(Button::ghost(SharedString::from(format!("{g}-star"))).sized(ButtonSize::Xs)
            .child(crate::design::icon("star", 14., if fav { crate::design::color::primary() } else { crate::design::color::disabled() }))
            .on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.toggle_favorite(&star, cx) }))))
}

thread_local! {
    /// 正文字号's 自定义 was picked this session: its stepper shows though the size may be a preset's.
    static DOC_CUSTOM: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Bumped at each step of 正文字号's stepper, so only the last of a burst is written.
    static DOC_SIZE_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A segmented control, each segment `(id, i)`.
fn segmented(id: &'static str, labels: &[&'static str], selected: usize, on: impl Fn(&mut Workspace, usize, &mut Context<Workspace>) + Clone + 'static, cx: &mut Context<Workspace>) -> Segmented {
    Segmented::new().named(id).children(labels.iter().enumerate().map(|(i, label)| {
        let on = on.clone();
        Segment::new((id, i), *label).selected(i == selected).on_click(cx.listener(move |w, _, _, cx| on(w, i, cx)))
    }))
}

/// A keyboard shortcut: its keys as `Kbd`s in a field, which a click puts in
/// recording (`recording`: focused, waiting for keys).
pub(crate) fn keycap(id: impl Into<ElementId>, key: &str, recording: bool) -> Field { keys_field(id, key, recording, tr("按下新的组合键…", "Press keys…")) }

/// `keycap` with its own words while waiting for keys.
pub(crate) fn keys_field(id: impl Into<ElementId>, key: &str, recording: bool, waiting: &'static str) -> Field {
    let muted = |t: &str| div().text_color(crate::design::color::muted_foreground()).child(t.to_string()).into_any_element();
    let body = if key.is_empty() { muted(if recording { waiting } else { tr("未设置", "Not set") }) } else { crate::design::KbdGroup::new(crate::shortcuts::strokes(key)).into_any_element() };
    Field::new(id).sized(FieldSize::Sm).focused(recording).min_w(px(144.)).justify_center().cursor_control().child(body)
}

/// A small text button (恢复默认 …): a ghost button.
pub(crate) fn link_button(id: impl Into<ElementId>, label: &'static str) -> Button {
    Button::ghost(id).label(label)
}

/// A row's button: an outline one at the panel size.
pub(crate) fn button(id: impl Into<ElementId>, label: &'static str) -> Button {
    Button::outline(id).sized(ButtonSize::Sm).label(label)
}

// ---- theme preview

/// Preview scale against the real document. GPUI clips to rectangles (its
/// masks have no radius), so the page rounds its own bottom corners to the
/// group's (`SAMPLE_RADIUS`) instead of being clipped.
const PAGE_S: f32 = 0.9;
/// The settings group's radius (the card's).
const SAMPLE_RADIUS: f32 = crate::design::G.card_r;

/// 外观's sample page: a document with most of what a theme styles (headings,
/// long paragraphs with bold and italics, mixed Chinese and Latin text, lists,
/// a task, quote, callout, table, divider, highlighted code), at scale `s`.
fn sample_page(t: &themes::Theme, s: f32) -> Div {
    let st = t.style;
    let sc = |v: f32| px((v * s).max(0.5));
    let text = st.color("page.color").unwrap_or_else(|| st.token("text"));
    // 正文字号 too, by the same ratio as the note (themes::doc_len).
    let dl = |n: f32| themes::doc_len_in(st, n);
    let (body, line) = (dl(st.num("page.size")), dl(st.num("page.line")));
    // 文档字体 follows into the sample: what the page shows is what the note looks like.
    let (font, mono): (SharedString, SharedString) = (themes::doc_font_in(st, "page.font").into(), themes::doc_font_in(st, "pre.font").into());
    let gap = sc(st.num("p.gap")).clamp(px(4.), px(9.));
    let p = |c: Div| c.text_size(sc(body)).line_height(sc(line));
    let heading = |l: u8, s: &'static str| {
        let h = format!("h{l}");
        div().text_size(sc(dl(st.num(&format!("{h}.size"))))).line_height(sc(dl(st.num(&format!("{h}.line"))))).font_weight(FontWeight(st.num(&format!("{h}.weight"))))
            .text_color(st.color(&format!("{h}.color")).unwrap_or(text)).child(s)
    };
    let link = st.color("a.color").unwrap_or(text);
    let chip = |s: &'static str| div().px(sc(st.num("code.pad")).max(px(2.))).rounded(sc(st.num("code.radius"))).bg(st.color("code.bg").unwrap_or_else(|| st.token("code_chip")))
        .border_1().border_color(st.color("code.border").unwrap_or_else(|| st.token("code_chip_border"))).font_family(mono.clone()).text_color(st.color("code.color").unwrap_or(text)).child(s);
    let para = p(div().flex().flex_wrap().items_center())
        .child(tr("轻羽是一款", "QingYu is a "))
        .child(div().font_weight(FontWeight(st.num("strong.weight"))).text_color(st.color("strong.color").unwrap_or(text)).child(tr("安静的本地笔记应用", "quiet, local notes app")))
        .child(tr("，", ", "))
        .child(tr("文档就是电脑上的文件。", "your notes are files. "))
        .child(tr("输入 ", "Type "))
        .child(chip("/"))
        .child(tr(" 插入内容，", " to insert, "))
        .child(tr("详见", "see "))
        // The full stop rides with the link, so it never wraps alone.
        .child(div().flex().child(div().text_color(link).when(st.flag("a.underline"), |d| d.underline()).child(tr("写作基础", "Writing basics"))).child(tr("。", ".")));
    // Long paragraphs wrap as one text (pieces in a flex row would break only
    // between pieces); `strong` and `em` are spans of it.
    let strong_c = st.color("strong.color").unwrap_or(text);
    let prose = |t: &'static str, strong: &'static str, em: &'static str| {
        let mut marks = vec![];
        if let Some(i) = t.find(strong).filter(|_| !strong.is_empty()) { marks.push((i..i + strong.len(), HighlightStyle { font_weight: Some(FontWeight(st.num("strong.weight"))), color: Some(strong_c), ..Default::default() })); }
        if let Some(i) = t.find(em).filter(|_| !em.is_empty()) { marks.push((i..i + em.len(), HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() })); }
        marks.sort_by_key(|m| m.0.start);
        p(div()).child(StyledText::new(t).with_highlights(marks))
    };
    let long = prose(tr("好的阅读字体让长文不累眼：字距匀称，标点端正，笔画在小字号下依然清楚。正文用文档字体排版，标题跟着一起变；代码块仍然用主题的等宽字体，不受影响。写得久了你会发现，安静的页面最适合思考，也最适合把一件事慢慢想清楚。",
        "A good reading face keeps long text easy on the eyes: even spacing, upright punctuation, strokes that stay clear at small sizes. Body text uses the document font and headings follow; code blocks keep the theme's monospace face. Write for a while and you'll find a quiet page is the best place to think a thing through."),
        tr("文档字体", "document font"), tr("代码块仍然用主题的等宽字体", "code blocks keep the theme's monospace face"));
    let mixed = prose(tr("笔记存成 Markdown（.md）和 DocxXML 文件，同步交给 iCloud、Git 或 Syncthing。中文与 English 混排时，引号写作“这样”，书名写作《瓦尔登湖》（Walden, 1854），数字 0123456789 也排得整齐。",
        "Notes are stored as Markdown (.md) and DocxXML files; syncing is left to iCloud, Git or Syncthing. Mixed text keeps its own punctuation — “quotes”, (parentheses), Walden (1854) — and the figures 0123456789 line up."),
        "", tr("Walden, 1854", "Walden"));
    let indent = sc(st.num("list.indent")).max(px(10.));
    let marker = |m: Div| div().flex_none().w(indent).flex().justify_center().child(m);
    let bullet_c = st.color("bullet.color").unwrap_or(text);
    let bullet = |s: &'static str| div().flex().items_center().child(marker(div().size(sc(6.).max(px(3.))).rounded_full().bg(bullet_c))).child(p(div()).child(s));
    let num_c = st.color("number.color").unwrap_or(text);
    let number = |n: &'static str, s: &'static str| div().flex().items_center().child(marker(p(div()).text_color(num_c).child(n))).child(p(div()).child(s));
    let task_size = st.num("task.size");
    let task = |done: bool, label: SharedString| div().flex().items_center().child(marker(
            div().size(sc(task_size)).rounded(sc(st.num("task.radius"))).flex().items_center().justify_center()
                .when(done, |d| d.bg(st.color("task.checked").unwrap_or_else(|| st.token("primary")))
                    .child(ui::icon("todo-check", (task_size * s * 0.75).round(), st.color("task.check").unwrap_or_else(gpui::white))))
                .when(!done, |d| d.border_1().border_color(st.color("task.border").unwrap_or_else(|| st.token("todo_box"))))))
        .child(p(div()).child(label).when(done, |d| d.text_color(st.color("done.color").unwrap_or_else(|| st.token("todo_done"))).when(st.flag("done.strike"), |d| d.line_through())));
    let quote = div().flex().gap(sc((st.num("quote.indent") - st.num("quote.bar")).max(4.)))
        .child(div().flex_none().w(sc(st.num("quote.bar")).max(px(1.))).rounded(px(1.)).bg(st.color("quote.bar-color").unwrap_or_else(|| st.token("quote_bar"))))
        .child(p(div()).text_color(st.color("quote.color").unwrap_or(text)).when(st.flag("quote.italic"), |d| d.italic()).child(tr("每一篇指南都是用轻羽写成的，放心修改。", "Every guide is written in QingYu. Edit them freely.")));
    let callout = div().px(sc(st.num("callout.pad-x"))).py(sc(st.num("callout.pad-y"))).rounded(sc(st.num("callout.radius")))
        .bg(st.named("callout", "light-yellow").unwrap_or_else(|| st.token("code_chip")))
        .when(st.num("callout.border") > 0., |d| d.border(sc(st.num("callout.border")).max(px(1.))).border_color(st.named("border", "yellow").unwrap_or_else(|| st.token("code_chip_border"))))
        .child(p(div().flex().gap(px(6.))).child("💡").child(tr("一边读一边动手试，记得最快。", "Try things as you read; it sticks faster.")));
    let line_c = st.color("table.line").unwrap_or_else(|| st.token("table_line"));
    let cell = |s: &'static str, head: bool| div().flex_1().px(px(6.)).py(px(3.)).when(head, |d| d.bg(st.color("th.bg").unwrap_or_else(|| st.token("table_header"))).font_weight(FontWeight::SEMIBOLD)).child(s);
    let row = |a: &'static str, b: &'static str, head: bool, last: bool| div().flex().when(!last, |d| d.border_b_1().border_color(line_c))
        .child(cell(a, head).border_r_1().border_color(line_c)).child(cell(b, head));
    let table = div().w_full().rounded(sc(st.num("table.radius"))).border_1().border_color(line_c).overflow_hidden()
        .text_size(sc(dl(st.num("table.size")))).line_height(sc(dl(st.num("table.line-height"))))
        .child(row(tr("按键", "Keys"), tr("作用", "Does"), true, false)).child(row(crate::shortcuts::hint("workspace::NewDoc", "⌘ N"), tr("新建文档", "New document"), false, false)).child(row(crate::shortcuts::keys("⌘ J"), tr("搜索所有文档", "Search documents"), false, true));
    let (hr_c, hr_w) = (st.color("hr.color").unwrap_or_else(|| st.token("separator_dots")), (st.num("hr.width") * s).max(0.6));
    // Painted to the column's width: a row of fixed-size dots would set the
    // column's minimum width and squeeze its neighbour.
    let hr_style = st.line("hr.style");
    let hr = canvas(|_, _, _| {}, move |b, _, window, _| {
        let (step, dash) = match hr_style { themes::LineStyle::Solid => return window.paint_quad(fill(Bounds::new(b.origin, size(b.size.width, px(hr_w))), hr_c)), themes::LineStyle::Dashed => (8., 4.), themes::LineStyle::Dotted => (hr_w + 2.5, hr_w) };
        let mut x = 0.;
        while x + dash <= f32::from(b.size.width) {
            window.paint_quad(fill(Bounds::new(point(b.origin.x + px(x), b.origin.y), size(px(dash), px(hr_w))), hr_c).corner_radii(px(if hr_style == themes::LineStyle::Dotted { hr_w / 2. } else { 0. })));
            x += step;
        }
    }).w_full().h(px(hr_w));
    let syn = |k: &str| st.color(&format!("syntax.{k}")).unwrap_or(text);
    let tok = |s: &'static str, c: Hsla| div().text_color(c).child(s);
    let code_line = |n: &'static str, parts: Vec<Div>| div().flex()
        .when(st.flag("pre.numbers"), |d| d.child(div().flex_none().w(px(16.)).mr(px(8.)).text_color(st.color("pre.number-color").unwrap_or_else(|| st.token("code_line_number"))).child(n)))
        .children(parts);
    let code = div().w_full().overflow_hidden().px(px(10.)).py(px(7.)).rounded(sc(st.num("pre.radius"))).bg(st.color("pre.bg").unwrap_or_else(|| st.token("code_bg")))
        .border_1().border_color(st.color("pre.border").unwrap_or_else(|| st.token("code_border")))
        .font_family(mono.clone()).text_size(sc(dl(st.num("pre.size")))).line_height(sc(dl(st.num("pre.line")))).text_color(st.color("pre.color").unwrap_or_else(|| st.token("code_text")))
        .child(code_line("1", vec![tok("# ", syn("comment")), tok(tr("备份文档库", "back up your documents"), syn("comment"))]))
        .child(code_line("2", vec![tok("cd ", syn("function")), tok("~/Documents ", text), tok("&& ", syn("keyword")), tok("tar ", syn("function")), tok("-czf ", syn("attr")), div().text_color(syn("string")).child(format!("\"{}.tar.gz\" ", app_name())), tok("\"Quiet Notes\"", syn("string"))]))
        .child(code_line("3", vec![tok("echo ", syn("function")), tok("\"done\"", syn("string"))]));
    // One column, like a page: a centred text column (the theme's width, scaled,
    // up to 880 so a wide frame isn't mostly margin) whose bottom fades into
    // the paper. Blocks come in the order the 开始指南 itself uses.
    let paper = st.color("page.bg").unwrap_or_else(|| st.token("bg_body"));
    // Its own bottom corners too: nothing clips it to the page's radius.
    let fade = div().absolute().left_0().right_0().bottom_0().h(px(56.)).rounded_b(px(SAMPLE_RADIUS)).bg(linear_gradient(180., linear_color_stop(paper.opacity(0.), 0.), linear_color_stop(paper, 1.)));
    // items_start: a column stretched to the frame would shrink its blocks to fit.
    div().relative().size_full().flex().justify_center().items_start().bg(paper).rounded_b(px(SAMPLE_RADIUS)).font_family(font).text_color(text).overflow_hidden()
        // min_w_0: the column follows the frame, not its widest unbreakable line.
        .child(div().w_full().min_w_0().overflow_hidden().max_w((sc(st.num("page.width")) * 1.5).min(px(880.))).px(px(40.)).pt(px(28.)).flex().flex_col().gap(gap)
            .child(div().text_size(sc(dl(st.num("title.size")))).line_height(sc(dl(st.num("title.size")) * 1.25)).font_weight(FontWeight(st.num("title.weight")))
                .font_family(SharedString::from(themes::doc_font_in(st, "title.font"))).text_color(st.color("title.color").unwrap_or(text)).child(tr("开始指南", "Getting started")))
            .child(para)
            .child(long)
            .child(callout)
            .child(heading(1, tr("五分钟上手", "Five minutes")))
            .child(div().flex().flex_col().child(task(true, tr("打开这份指南", "Open this guide").into())).child(task(false, crate::shortcuts::keys(tr("按 ⌘ N 新建一篇文档", "Press ⌘ N for a new document")).replace(crate::shortcuts::keys("⌘ N"), crate::shortcuts::hint("workspace::NewDoc", "⌘ N")).into())))
            .child(heading(2, tr("三种输入方式", "Three ways to write")))
            .child(div().flex().flex_col().child(bullet(tr("斜杠菜单：输入 / 插入任意内容块", "Slash menu: type / to insert any block"))).child(bullet(tr("Markdown：# 加空格变标题", "Markdown: # and a space make a heading"))))
            .child(div().flex().flex_col().child(number("1.", tr("先读「写作基础」", "Read Writing basics first"))).child(number("2.", tr("再看「内容块」", "Then Content blocks"))))
            .child(quote)
            .child(heading(2, tr("中英混排", "Mixed scripts")))
            .child(mixed)
            .child(heading(3, tr("最常用的快捷键", "Shortcuts to know")))
            .child(table)
            .child(div().w_full().py(px(2.)).child(hr))
            .child(code))
        .child(fade)
}

fn badge(t: &themes::Theme) -> Option<&'static str> {
    if t.customized() { Some(tr("已修改", "Edited")) } else if t.bundled.is_none() { Some(tr("自定义", "Custom")) } else { None }
}

/// A pop-up button: a select showing the current choice, open while its menu is.
fn popup_button(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Field {
    Field::select(id).sized(FieldSize::Sm).max_w(px(220.)).open(open).child(div().min_w_0().truncate().child(ui::ui_text(label.into())))
}

/// A phone's picker, as iOS presents one: a sheet up from the bottom edge
/// over a scrim, its title centred and 完成 at the right; tapping the scrim
/// or 完成 closes it. `tall` sheets reach near the top (a long, searched
/// list), the rest are as tall as their rows.
pub(crate) fn phone_sheet(id: &'static str, title: SharedString, tall: bool, body: AnyElement, close: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + Clone + 'static, window: &Window, cx: &mut Context<Workspace>) -> AnyElement {
    let vp = window.viewport_size();
    let insets = window.insets();
    let (top, bottom, ime) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom), f32::from(insets.ime.bottom));
    let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
    let r = crate::design::mobile::GROUP_R;
    let done = close.clone();
    // As iOS keeps a sheet: a tall one rests at half the screen or all of it, its grabber
    // drags it between the two, and pulled down a sheet goes away (`phone.rs`).
    let f = crate::phone::sheet_frame(id, ime > 0., window);
    let half = if tall { ((vh - top - 12.) * 0.42).round() } else { 0. };
    let rest = if tall && !f.full { half } else { 0. };
    let height = vh - top - 12. - rest;
    if f.gone { let gone = close.clone(); cx.defer_in(window, move |w, window, cx| gone(w, window, cx)); }
    let grab = { let ws = cx.entity(); canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, hitbox, window, _| {
        window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || (ev.touch_phase == TouchPhase::Started && !hitbox.is_hovered(window)) { return }
            if crate::phone::sheet_pan(id, ev, tall, half, height) { cx.stop_propagation(); ws.update(cx, |_, cx| cx.notify()); }
        });
    }).absolute().inset_0() };
    // To the window's bottom edge, behind the keyboard too: its round top
    // corners show the sheet, not the scrim.
    let panel = div().id(SharedString::from(format!("{id}-sheet"))).absolute().left_0().right_0().bottom(px(-f.pull.max(0.)))
        .when(tall, |d| d.top(px(top + 12. + rest + f.pull))).max_h(px(vh - top - 12.))
        .pb(px(if ime > 0. { ime } else { bottom })).flex().flex_col()
        .bg(crate::design::color::popover()).rounded_t(px(r)).shadow(crate::design::shadow::dialog()).occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(div().flex_none().h(px(56.)).relative().flex().items_center().justify_center()
            .child(grab)
            .child(div().absolute().top(px(6.)).left(px(vw / 2. - 18.)).w(px(36.)).h(px(5.)).rounded_full().bg(crate::design::color::border()))
            .child(div().max_w(px(vw - 160.)).truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::foreground()).child(title))
            .child(div().absolute().right(px(8.)).top_0().h_full().flex().items_center()
                .child(Button::ghost(SharedString::from(format!("{id}-done"))).label(tr("完成", "Done"))
                    .on_click(cx.listener(move |w, _, window, cx| { crate::phone::sheet_closed(id); done(w, window, cx) })))))
        .child(div().when(tall, |d| d.flex_1()).min_h_0().flex().flex_col().child(body));
    // The scrim clears as the sheet leaves.
    let dim = (1. - f.pull.max(0.) / 360.).clamp(0., 1.);
    deferred(anchored().position(point(px(0.), px(0.))).child(
        div().id(id).relative().w(px(vw)).h(px(vh))
            .child(div().id(SharedString::from(format!("{id}-scrim"))).absolute().inset_0().bg(crate::design::color::overlay()).opacity(dim).occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, window, cx| { cx.stop_propagation(); crate::phone::sheet_closed(id); close(w, window, cx) })))
            .child(panel))).with_priority(2).into_any_element()
}

/// Mobile picker sheet rows with iOS-style `tone::accent()` checkmarks and text-aligned rules.
fn phone_sheet_list(id: &'static str, rows: Vec<crate::design::mobile::ListRow>) -> AnyElement {
    let n = rows.len();
    let mut list = div().id(id).min_h_0().overflow_y_scroll().pb(px(8.)).flex().flex_col();
    for (i, r) in rows.into_iter().enumerate() {
        list = list.child(r.rule(i + 1 < n));
    }
    list.into_any_element()
}

/// The row a dropdown on 通用 / 文档库 belongs to, as its phone sheet's title.
fn pref_title(id: &str) -> &'static str {
    match id {
        "browser" => tr("打开链接", "Open links"),
        "quick-new" => tr("快捷新建默认类型", "Quick new"),
        "search-engine" => tr("网页搜索", "Web search"),
        "quick-note-folder" => tr("快速笔记保存到", "Quick notes go to"),
        "qy-account-domain" => tr("邮箱后缀", "Email domain"),
        "spell-lang" => tr("语言", "Language"),
        "pref-start" => tr("启动时打开", "On launch"),
        "appearance" => tr("外观", "Appearance"),
        "motion" => tr("动画", "Animation"),
        "ui-font" => tr("界面字号", "Interface size"),
        "doc-size" => tr("正文字号", "Text size"),
        "title-size" => tr("标题", "Title"),
        _ => "",
    }
}

fn phone(window: &Window) -> bool { theme::compact(f32::from(window.viewport_size().width)) }

fn apply_theme(w: &mut Workspace, id: String, cx: &mut Context<Workspace>) {
    let feishu = themes::themes().iter().find(|t| t.id == id).is_some_and(|t| t.style.feishu);
    w.theme_menu = None;
    w.set_pref(move |p| { p.theme = id; p.feishu = feishu; }, cx)
}

impl Workspace {
    /// A compact theme list; applying a choice updates the page preview below.
    pub(crate) fn render_theme_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focused = self.theme_menu.as_ref()?;
        if self.view != View::Settings || self.settings_page != Page::Appearance { return None }
        let current = prefs().theme_id();
        let list = themes::themes();
        let rows: Vec<AnyElement> = list.iter().map(|t| {
            let g = SharedString::from(format!("theme-opt-{}", t.id));
            let (id, hover_id) = (t.id.clone(), t.id.clone());
            MenuItem::new(g).label(t.name().to_string()).selected(&t.id == focused)
                .children(badge(t).map(|b| crate::design::Badge::new(label(b))))
                .checked(t.id == current)
                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && w.theme_menu.as_ref() != Some(&hover_id) { w.theme_menu = Some(hover_id.clone()); cx.notify(); }))
                .on_click(cx.listener(move |w, _, _, cx| apply_theme(w, id.clone(), cx)))
                .into_any_element()
        }).collect();
        drop(list);
        if phone(window) {
            let list = themes::themes();
            let sheet: Vec<crate::design::mobile::ListRow> = list.iter().map(|t| {
                let g = SharedString::from(format!("theme-opt-{}", t.id));
                let id = t.id.clone();
                crate::design::mobile::ListRow::new(g).title(t.name().to_string())
                    .when_some(badge(t), |r, b| r.child(crate::design::Badge::new(label(b))))
                    .when(t.id == current, |r| r.child(crate::design::icon("check", 18., crate::design::mobile::tone::accent())))
                    .on_click(cx.listener(move |w, _, _, cx| apply_theme(w, id.clone(), cx)))
            }).collect();
            drop(list);
            return Some(phone_sheet("theme-menu", tr("文档主题", "Document theme").into(), false, phone_sheet_list("theme-menu-list", sheet), |w, _, cx| { w.theme_menu = None; cx.notify(); }, window, cx))
        }
        let b = self.theme_anchor.get()?;
        let anchor = self.theme_anchor.clone();
        let menu = Popover::new("theme-menu")
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                // A press on the button itself: its click closes the menu.
                if anchor.get().is_some_and(|b| b.contains(&ev.position)) { return }
                w.theme_menu = None;
                cx.notify();
            }))
            .child({ let h = crate::design::scroll::handle("theme-menu-list"); crate::design::scroll::make_room(div().id("theme-menu-list").w(px(220.)).max_h(px(302.)).overflow_y_scroll().track_scroll(&h).py(px(menu::PAD)).flex().flex_col(), "theme-menu-list", menu::PAD).children(rows).child(crate::design::scroll::bar("theme-menu-list", &h, crate::design::geo().menu_r)) });
        Some(deferred({ let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None); anchored().anchor(corner).position(pos) }.snap_to_window_with_margin(px(8.)).child(menu)).with_priority(2).into_any_element())
    }

    /// A choice as a dropdown button, like 界面语言's: the picked label, a menu of the rest.
    /// On a phone, renders as a clean muted value + chevron opening `phone_sheet`.
    pub(crate) fn select<L: Into<SharedString>>(&self, id: &'static str, labels: Vec<L>, selected: usize, on: impl Fn(&mut Workspace, usize, &mut Context<Workspace>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let labels: Vec<SharedString> = labels.into_iter().map(Into::into).collect();
        let open = self.pref_menu.as_ref().is_some_and(|m| m.id == id);
        let on: std::rc::Rc<dyn Fn(&mut Workspace, usize, &mut Context<Workspace>)> = std::rc::Rc::new(on);
        let current = labels.get(selected).cloned().unwrap_or_default();
        if self.settings_phone.get() || cfg!(mobile) {
            use crate::design::mobile::tone;
            return div().id(id).flex_none().flex().items_center().gap(px(4.)).cursor_control().active(|s| s.opacity(0.5))
                .text_size(px(crate::phone::text(17.))).text_color(tone::caption())
                .child(div().min_w_0().truncate().child(ui::ui_text(current)))
                .child(crate::design::icon("chevron-right", 16., tone::chevron()).flex_none())
                .on_click(cx.listener(move |w, _, _, cx| {
                    w.lang_menu = None;
                    w.pref_menu = (!open).then(|| PrefMenu { id: id.into(), labels: labels.clone(), selected, focused: selected, on: on.clone() });
                    cx.notify();
                }))
                .into_any_element();
        }
        let anchors = self.pref_anchors.clone();
        popup_button(id, current, open)
            .child(canvas(move |b, _, _| { anchors.borrow_mut().insert(id.into(), b); }, |_, _, _, _| {}).absolute().inset_0())
            .relative()
            .on_click(cx.listener(move |w, _, _, cx| {
                w.lang_menu = None;
                w.pref_menu = (!open).then(|| PrefMenu { id: id.into(), labels: labels.clone(), selected, focused: selected, on: on.clone() });
                cx.notify();
            }))
            .into_any_element()
    }

    pub(crate) fn render_pref_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.pref_menu.as_ref()?;
        let welcome = cfg!(mobile) && !prefs().welcomed;
        if !welcome && (self.view != View::Settings || !matches!(self.settings_page, Page::General | Page::Appearance | Page::Editing | Page::Sync)) { return None }
        let rows = m.labels.iter().enumerate().map(|(i, label)| {
            let g = SharedString::from(format!("{}-opt-{i}", m.id));
            let item = MenuItem::new(g).label(self::label(label)).selected(i == m.focused);
            item.checked(i == m.selected)
                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && let Some(m) = &mut w.pref_menu && m.focused != i { m.focused = i; cx.notify(); }))
                .on_click(cx.listener(move |w, _, _, cx| w.pick_pref(i, cx)))
        }).collect::<Vec<_>>();
        if phone(window) {
            let sheet: Vec<crate::design::mobile::ListRow> = m.labels.iter().enumerate().map(|(i, lbl)| {
                let g = SharedString::from(format!("{}-opt-{i}", m.id));
                crate::design::mobile::ListRow::new(g).title(self::label(lbl))
                    .when(i == m.selected, |r| r.child(crate::design::icon("check", 18., crate::design::mobile::tone::accent())))
                    .on_click(cx.listener(move |w, _, _, cx| w.pick_pref(i, cx)))
            }).collect();
            // a folder's ⋯ is titled with the folder's name
            let title: SharedString = match m.id.strip_prefix("folder-more-") {
                Some(key) => self.store.top_folders().into_iter().find(|f| f.0 == key).map(|f| f.1.into()).unwrap_or_else(|| tr("更多", "More").into()),
                None => pref_title(&m.id).into(),
            };
            return Some(phone_sheet("pref-menu", title, false, phone_sheet_list("pref-menu-list", sheet), |w, _, cx| { w.pref_menu = None; cx.notify(); }, window, cx))
        }
        let b = *self.pref_anchors.borrow().get(&m.id)?;
        let anchors = self.pref_anchors.clone();
        let id = m.id.clone();
        let menu = Popover::new("pref-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                if anchors.borrow().get(&id).is_some_and(|b| b.contains(&ev.position)) { return }
                w.pref_menu = None;
                cx.notify();
            }))
            .children(rows);
        { let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None); Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu.fit(crate::design::room(pos, corner)))).with_priority(2).into_any_element()) }
    }

    fn pick_pref(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(m) = self.pref_menu.take() else { return };
        (m.on)(self, i, cx);
        cx.notify();
    }

    /// 外观 › 文档字体 / 界面字体: open (or close) the font list, its search
    /// field focused.
    pub(crate) fn toggle_font_menu(&mut self, target: FontTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.font_menu.is_some() {
            self.close_font_menu(cx);
            window.focus(&self.focus, cx);
            return;
        }
        crate::font_classes::scan(cx);
        // downloaded fonts this run hasn't loaded: their samples need them
        if target == FontTarget::Doc {
            for e in crate::font_downloads::listed() {
                if crate::font_downloads::on_disk(&e.id) && crate::font_downloads::fonts(&e.id).is_none() { crate::font_downloads::want(&e.id, crate::font_downloads::Mode::Cache); }
            }
        }
        let field = cx.new(|cx| {
            let mut f = TextField::new(tr("搜索字体", "Search fonts"), cx);
            f.placeholder_color = Theme::text_disabled();
            f
        });
        // Typing re-filters the list; the keys walk it (the field stops the
        // window's own key handling, so the events come from here).
        let sub = cx.subscribe_in(&field, window, |w, _, ev: &TextFieldEvent, window, cx| {
            match ev {
                TextFieldEvent::Changed => if let Some(m) = &mut w.font_menu { m.focused = None; m.scroll.scroll_to_item(0, ScrollStrategy::Top); },
                TextFieldEvent::Down | TextFieldEvent::Up => w.move_font_focus(*ev == TextFieldEvent::Down, cx),
                TextFieldEvent::Submit => w.pick_focused_font(window, cx),
                TextFieldEvent::Cancel => { w.close_font_menu(cx); window.focus(&w.focus, cx); }
                _ => {}
            }
            cx.notify();
        });
        let focus = field.focus_handle(cx);
        // Open on the family in use.
        let scroll = UniformListScrollHandle::new();
        let current = target.current();
        if let Some(i) = font_choices("", target, false, cx).iter().position(|c| matches!(c, Choice::Font { family, flat: false, .. } if family.eq_ignore_ascii_case(&current))) { scroll.scroll_to_item(i, ScrollStrategy::Center); }
        self.font_menu = Some(FontMenu { field, target, focused: None, others: false, previewing: None, preview_task: None, scroll, _sub: sub });
        // A phone's sheet keeps the keyboard down until the search box is tapped.
        if phone(window) { window.blur(cx) } else { window.focus(&focus, cx) }
        cx.notify();
    }

    /// Closes the font list without picking: a font shown for the moment
    /// gives way to the saved one again.
    pub(crate) fn close_font_menu(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.font_menu.take() else { return };
        if m.previewing.is_some() { self.show_font(m.target, None, cx); }
        cx.notify();
    }

    /// The page in `family` for now (None: the saved choice again), without
    /// saving it.
    fn show_font(&mut self, target: FontTarget, family: Option<&str>, cx: &mut Context<Self>) {
        let saved = target.current();
        let family = family.unwrap_or(&saved);
        crate::fonts::probe(family, cx);
        target.show(family);
        refresh_all(self, cx);
    }

    /// The pointer or the arrows on a row: the page takes that font after a
    /// short pause (walking the list doesn't relayout the note at every row);
    /// a download not here yet isn't previewed.
    fn preview_font(&mut self, key: String, row: usize, cx: &mut Context<Self>) {
        let Some(m) = &mut self.font_menu else { return };
        if m.focused == Some(row) && m.preview_task.is_some() { return }
        m.focused = Some(row);
        let target = m.target;
        m.preview_task = Some(cx.spawn(async move |w, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(140)).await;
            let _ = w.update(cx, |w, cx| {
                let Some(family) = key_family(&key, cx) else { return };
                let Some(m) = &mut w.font_menu else { return };
                if m.previewing.as_deref() == Some(family.as_str()) { return }
                m.previewing = Some(family.clone());
                w.show_font(target, Some(&family), cx);
            });
        }));
        cx.notify();
    }

    /// The font list under its button: a search field, then the rows
    /// (`font_choices`), each font drawing a sample in its own face.
    pub(crate) fn render_font_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.font_menu.as_ref()?;
        if self.view != View::Settings || self.settings_page != Page::Appearance { return None }
        let target = menu.target;
        // A phone's sheet: the list fills what the title and search leave.
        let phone = phone(window);
        let list_h = if phone {
            let insets = window.insets();
            let (top, bottom, ime) = (f32::from(insets.safe_area.top), f32::from(insets.safe_area.bottom), f32::from(insets.ime.bottom));
            f32::from(window.viewport_size().height) - top - 12. - ime - 56. - (crate::design::geo().field_sm_h + 2. * menu::PAD) - menu::PAD - if ime > 0. { 0. } else { bottom }
        } else { 420. };
        let current = target.current();
        let choices = std::rc::Rc::new(font_choices(&menu.field.read(cx).query(), target, menu.others, cx));
        let n = choices.len();
        let focused = menu.focused;
        let list = if n == 0 {
            div().px(px(10.)).py(px(6.)).text_size(px(theme::ui_font_small())).line_height(px(theme::ui_font_small() + 5.))
                .text_color(Theme::text_caption()).child(tr("没有匹配的字体", "No matching font")).into_any_element()
        } else {
            // the rows keep the menu's 4 from the side: while the list scrolls, the shared scrollbar's lane beside them
            crate::design::scroll::make_room(uniform_list("font-list", n, cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range.map(|i| {
                    let g = SharedString::from(format!("font-{}-{i}", target.key()));
                    match &choices[i] {
                        // a virtual list's rows are all one height
                        Choice::Header(label) => MenuLabel::new(label.clone()).h(px(menu::ROW_H)).into_any_element(),
                        Choice::Others(count, open) => {
                            let open = *open;
                            div().w_full().flex().flex_col().child(MenuItem::new(g.clone()).icon(if open { "chevron-down" } else { "chevron-right" })
                                .child(div().flex_1().text_color(crate::design::color::muted_foreground()).child(crate::localized_format!("其他语言和符号（{}）", "Other scripts and symbols ({})", count)))
                                .on_click(cx.listener(move |w, _, _, cx| { if let Some(m) = &mut w.font_menu { m.others = !open; m.focused = None; } cx.notify(); }))).into_any_element()
                        }
                        Choice::Reset => {
                            let picked = current.is_empty();
                            // A virtual list's rows don't stretch on their own.
                            div().w_full().flex().flex_col().child(MenuItem::new(g.clone()).selected(focused == Some(i)).label(target.reset_label()).checked(picked)
                                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && !crate::design::touch() { w.preview_font(String::new(), i, cx) }))
                                .on_click(cx.listener(move |w, _, window, cx| w.pick_font(String::new(), target, window, cx)))).into_any_element()
                        }
                        c @ Choice::Font { family, dl, flat } => font_row(family, *dl, *flat, g, focused == Some(i), &current, (c.key().unwrap_or_default(), i, target), cx).into_any_element(),
                    }
                }).collect()
            }))
            .track_scroll(&menu.scroll)
            .h(px(if phone { list_h.max(menu::ROW_H) } else { (n as f32 * menu::ROW_H).min(420.) })), "font-list", menu::PAD)
            .into_any_element()
        };
        let search = div().p(px(menu::PAD))
            .child(Field::new("font-search").sized(FieldSize::Sm).focused(menu.field.read(cx).is_focused(window))
                .child(crate::design::icon("search", 14., crate::design::color::muted_foreground()))
                .child(div().flex_1().min_w_0().child(menu.field.clone())));
        if phone {
            let title = match target { FontTarget::Doc => tr("文档字体", "Document font"), FontTarget::Code => tr("代码字体", "Code font"), FontTarget::Ui => tr("界面字体", "Interface font") };
            let body = div().flex().flex_col().child(search).child(div().px(px(menu::PAD)).pb(px(menu::PAD)).child(list)).into_any_element();
            return Some(phone_sheet("font-menu", title.into(), true, body, |w, window, cx| { w.close_font_menu(cx); window.focus(&w.focus, cx); }, window, cx))
        }
        let b = *self.font_anchors.borrow().get(target.key())?;
        let bar_handle = menu.scroll.0.borrow().base_handle.clone();
        let anchors = self.font_anchors.clone();
        let key = target.key();
        let popup = Popover::new("font-menu").flex()
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, window, cx| {
                // A press on the button itself: its click closes the list.
                if anchors.borrow().get(key).is_some_and(|b| b.contains(&ev.position)) { return }
                w.close_font_menu(cx);
                window.focus(&w.focus, cx);
            }))
            .child(div().w(px(460.)).flex().flex_col()
                .child(search)
                .child(div().relative().pb(px(menu::PAD)).child(list)
                    // its bottom end clear of the popover's corner, which is the menu's padding below it
                    .when(n > 0, |d| d.child(crate::design::scroll::bar_corners("font-list", &bar_handle, 0., (crate::design::geo().menu_r - menu::PAD).max(0.))))));
        Some(deferred({ let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None); anchored().anchor(corner).position(pos) }.snap_to_window_with_margin(px(8.)).child(popup)).with_priority(2).into_any_element())
    }

    /// A row picked (its key): saved, and kept in 最近使用.
    fn pick_font(&mut self, family: String, target: FontTarget, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = family.strip_prefix(DOWNLOAD) { return self.pick_download(id, window, cx) }
        let previewed = self.font_menu.take().is_some_and(|m| m.previewing.is_some());
        window.focus(&self.focus, cx);
        let recent = family.clone();
        self.set_pref(move |p| {
            let list = match target { FontTarget::Doc => &mut p.recent_doc_fonts, FontTarget::Code => &mut p.recent_code_fonts, FontTarget::Ui => &mut p.recent_ui_fonts };
            if !recent.is_empty() {
                list.retain(|f| !f.eq_ignore_ascii_case(&recent));
                list.insert(0, recent.clone());
                list.truncate(5);
            }
            match target {
                FontTarget::Doc => p.doc_family = family,
                FontTarget::Code => p.code_family = family,
                FontTarget::Ui => p.ui_family = family,
            }
        }, cx);
        // a preview of another family than the one saved now
        if previewed { self.show_font(target, None, cx); }
    }

    /// A row's star: in or out of 收藏 (both lists share it).
    fn toggle_favorite(&mut self, family: &str, cx: &mut Context<Self>) {
        let family = family.to_string();
        self.set_pref(move |p| {
            if p.font_favorites.iter().any(|f| f.eq_ignore_ascii_case(&family)) { p.font_favorites.retain(|f| !f.eq_ignore_ascii_case(&family)); }
            else { p.font_favorites.insert(0, family); }
        }, cx);
    }

    /// ↑ / ↓ in the font list: from the row in focus (first press: the
    /// family in use) to the next row that is a choice; the page previews it.
    fn move_font_focus(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(menu) = &self.font_menu else { return };
        let choices = font_choices(&menu.field.read(cx).query(), menu.target, menu.others, cx);
        let rows: Vec<(usize, String)> = choices.iter().enumerate().filter_map(|(i, c)| c.key().map(|k| (i, k))).collect();
        if rows.is_empty() { return }
        let current = menu.target.current();
        let at = match menu.focused {
            Some(r) => rows.iter().position(|(i, _)| *i == r),
            None => rows.iter().position(|(i, k)| !k.is_empty() && k.eq_ignore_ascii_case(&current) && matches!(choices[*i], Choice::Font { flat: false, .. })),
        };
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => rows.len() - 1,
            (Some(i), true) => (i + 1).min(rows.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        let (row, key) = rows[next].clone();
        if let Some(m) = &mut self.font_menu { m.scroll.scroll_to_item(row, ScrollStrategy::Nearest); }
        self.preview_font(key, row, cx);
    }

    /// ↩ in the font list: the row in focus, else the first choice.
    fn pick_focused_font(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.font_menu.as_ref().and_then(|m| {
            let choices = font_choices(&m.field.read(cx).query(), m.target, m.others, cx);
            let key = match m.focused { Some(r) => choices.get(r).and_then(Choice::key), None => choices.iter().find_map(Choice::key) };
            key.map(|k| (k, m.target))
        });
        if let Some((key, target)) = picked { self.pick_font(key, target, window, cx); }
    }

    /// A download row picked: a font this run has (or the system's own copy)
    /// becomes the document font at once; else it is read from the cache or
    /// downloaded, the list staying open on its progress, and becomes the
    /// document font when it arrives (`font_changed`).
    fn pick_download(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        use crate::font_downloads as fd;
        let Some(e) = fd::entry(id) else { return };
        if fd::fonts(id).is_some() && fd::register(id, cx.text_system()) || crate::fonts::installed(&e.family, cx) && !fd::registered(id) {
            crate::fonts::added(&e.family);
            let family = e.family.clone();
            return self.pick_font(family, FontTarget::Doc, window, cx);
        }
        *PENDING_DOC.lock().unwrap() = Some(id.to_string());
        fd::want(id, if fd::on_disk(id) { fd::Mode::Cache } else { fd::Mode::Now });
        cx.notify();
    }

    /// The trash button of a downloaded font: its files go; the document
    /// font goes back to 跟随主题 if it was this one. Xiaolai stays loaded
    /// for the boards open now and is fetched again when a board next needs it.
    fn delete_download(&mut self, id: &str, cx: &mut Context<Self>) {
        use crate::font_downloads as fd;
        let Some(e) = fd::entry(id) else { return };
        if let Err(err) = fd::delete(id) {
            return self.show_toast_kind(ui::ToastKind::Error, &format!("{}: {err}", tr("删除失败", "Deleting failed")), cx);
        }
        if prefs().doc_family.eq_ignore_ascii_case(&e.family) { self.set_pref(|p| p.doc_family.clear(), cx); }
        let t = if id == fd::XIAOLAI { crate::design::Toast::new(ui::ToastKind::Success, tr("已删除", "Deleted")).description(tr("画板需要中文手写字体时会重新下载", "Boards download the handwriting font again when they need it")) }
            else { crate::design::Toast::new(ui::ToastKind::Success, crate::localized_format!("已删除 {}", "Deleted {}", e.name())) };
        self.show_toast_with(t, cx);
    }

    /// Keys while a 通用 dropdown is open; true when used.
    pub(crate) fn pref_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(m) = &mut self.pref_menu else { return false };
        match key {
            "escape" => self.pref_menu = None,
            "up" => m.focused = m.focused.saturating_sub(1),
            "down" => m.focused = (m.focused + 1).min(m.labels.len().saturating_sub(1)),
            "enter" | "space" => { let i = m.focused; self.pick_pref(i, cx); return true }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// 界面语言's dropdown, each language in its own name.
    pub(crate) fn render_lang_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let focused = self.lang_menu?;
        if self.view != View::Settings || self.settings_page != Page::General { return None }
        let current = prefs().lang();
        let rows = Lang::ALL.map(|l| {
            let g = SharedString::from(format!("lang-opt-{}", l.code()));
            MenuItem::new(g).label(l.name()).selected(l == focused).checked(l == current)
                .on_hover(cx.listener(move |w, hovered: &bool, _, cx| if *hovered && w.lang_menu != Some(l) { w.lang_menu = Some(l); cx.notify(); }))
                .on_click(cx.listener(move |w, _, _, cx| { w.lang_menu = None; w.set_pref(|p| p.set_lang(l), cx) }))
        });
        if phone(window) {
            let sheet: Vec<crate::design::mobile::ListRow> = Lang::ALL.into_iter().map(|l| {
                let g = SharedString::from(format!("lang-opt-{}", l.code()));
                crate::design::mobile::ListRow::new(g).title(l.name())
                    .when(l == current, |r| r.child(crate::design::icon("check", 18., crate::design::mobile::tone::accent())))
                    .on_click(cx.listener(move |w, _, _, cx| { w.lang_menu = None; w.set_pref(|p| p.set_lang(l), cx) }))
            }).collect();
            return Some(phone_sheet("lang-menu", tr("界面语言", "Interface language").into(), false, phone_sheet_list("lang-menu-list", sheet), |w, _, cx| { w.lang_menu = None; cx.notify(); }, window, cx))
        }
        let b = self.lang_anchor.get()?;
        let anchor = self.lang_anchor.clone();
        let menu = Popover::new("lang-menu").menu().w(px(crate::design::menu_w::SM))
            .on_mouse_down_out(cx.listener(move |w, ev: &MouseDownEvent, _, cx| {
                if anchor.get().is_some_and(|b| b.contains(&ev.position)) { return }
                w.lang_menu = None;
                cx.notify();
            }))
            .children(rows);
        { let (pos, corner) = crate::design::hang(b, crate::design::Align::End, None); Some(deferred(anchored().anchor(corner).position(pos).snap_to_window_with_margin(px(8.)).child(menu.fit(crate::design::room(pos, corner)))).with_priority(2).into_any_element()) }
    }

    /// Keys while the language dropdown is open; true when used.
    pub(crate) fn lang_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let at = self.lang_menu.map_or(0, |l| l as usize);
        match key {
            "escape" => self.lang_menu = None,
            "up" => self.lang_menu = Some(Lang::ALL[at.saturating_sub(1)]),
            "down" => self.lang_menu = Some(Lang::ALL[(at + 1).min(Lang::ALL.len() - 1)]),
            "enter" | "space" => { self.lang_menu = None; self.set_pref(|p| p.set_lang(Lang::ALL[at]), cx); return true }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Keys while the theme dropdown is open; true when used.
    pub(crate) fn theme_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let ids: Vec<String> = themes::themes().iter().map(|t| t.id.clone()).collect();
        let at = self.theme_menu.as_ref().and_then(|p| ids.iter().position(|id| id == p)).unwrap_or(0);
        match key {
            "escape" => self.theme_menu = None,
            "up" => self.theme_menu = Some(ids[at.saturating_sub(1)].clone()),
            "down" => self.theme_menu = Some(ids[(at + 1).min(ids.len().saturating_sub(1))].clone()),
            "enter" | "space" => { apply_theme(self, ids[at].clone(), cx); return true }
            _ => return false,
        }
        cx.notify();
        true
    }
}

impl Workspace {
    /// Change preferences and refresh what depends on them.
    /// 正文字号's stepper moved to `pref`: the note and the sample redraw at once; the preferences and
    /// the folder's look are written when the steps stop for half a second, not at every step.
    pub(crate) fn set_doc_size_soon(&mut self, pref: String, cx: &mut Context<Self>) {
        let mut p = prefs();
        p.doc_size = pref.clone();
        apply(p);
        refresh_all(self, cx);
        cx.notify();
        let turn = DOC_SIZE_GEN.with(|g| { g.set(g.get() + 1); g.get() });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            let _ = this.update(cx, |w, cx| if DOC_SIZE_GEN.with(|g| g.get()) == turn { w.set_pref(|p| p.doc_size = pref, cx) });
        }).detach();
    }

    pub(crate) fn set_pref(&mut self, f: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        let old = prefs();
        let mut p = old.clone();
        f(&mut p);
        if let Err(e) = save(&p) {
            self.show_toast_kind(ui::ToastKind::Error, &format!("{}: {e}", tr("设置保存失败", "Saving settings failed")), cx);
            return;
        }
        // 匿名使用统计 off: forget the app's id and waiting days.
        if old.usage_stats.unwrap_or(old.auto_update) && !p.usage_stats.unwrap_or(p.auto_update) { crate::usage::forget(); }
        if p.appearance != old.appearance { apply_appearance(&p.appearance); }
        if p.doc_family != old.doc_family { crate::fonts::probe(&p.doc_family, cx); }
        if p.ui_family != old.ui_family { crate::fonts::probe(&p.ui_family, cx); }
        if p.code_family != old.code_family { crate::fonts::probe(&p.code_family, cx); }
        if (p.vim, p.vim_ime) != (old.vim, old.vim_ime) && let Some(ed) = &self.editor { ed.update(cx, |e, cx| e.vim_pref_changed(cx)); }
        let spelling_changed = (p.spell_check, p.grammar_check, &p.spell_lang) != (old.spell_check, old.grammar_check, &old.spell_lang);
        if spelling_changed { crate::spelling::bump(); }
        if p.theme_id() != old.theme_id() || p.lang() != old.lang() || p.doc_family != old.doc_family || p.doc_size != old.doc_size || p.title_size != old.title_size || p.page_width != old.page_width || p.code_family != old.code_family || p.ui_family != old.ui_family || spelling_changed || sync_dark(cx) {
            refresh_all(self, cx);
        }
        cx.notify();
    }

    pub(crate) fn reload_themes(&mut self, cx: &mut Context<Self>) {
        themes::load(&prefs().theme_id(), themes::all_loaded(), || cx.text_system().all_font_names());
        refresh_all(self, cx);
    }

    /// Open the theme's stylesheet in the user's editor; a built-in theme is
    /// first copied in full into the themes folder (the copy replaces it).
    fn edit_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        match themes::editable_file(id) {
            Ok(p) => {
                self.reload_themes(cx);
                open_in_editor(&p, cx);
            }
            Err(e) => self.show_toast_kind(ui::ToastKind::Error, &e.to_string(), cx),
        }
    }

    fn duplicate_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        match themes::duplicate(id) {
            Ok((new_id, p)) => {
                themes::load(&new_id, themes::all_loaded(), || cx.text_system().all_font_names());
                let feishu = themes::themes().iter().find(|t| t.id == new_id).is_some_and(|t| t.style.feishu);
                self.set_pref(move |pr| { pr.theme = new_id; pr.feishu = feishu; }, cx);
                open_in_editor(&p, cx);
            }
            Err(e) => self.show_toast_kind(ui::ToastKind::Error, &e.to_string(), cx),
        }
    }

    fn remove_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(e) = themes::remove(id) { return self.show_toast_kind(ui::ToastKind::Error, &e.to_string(), cx) }
        self.reload_themes(cx);
        // A deleted theme of the user's own: back to Craft.
        if !themes::themes().iter().any(|t| t.id == id) { self.set_pref(|p| { p.theme = "craft".into(); p.feishu = false; }, cx); }
    }

    pub(crate) fn open_settings(&mut self, page: Page, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        // Coming into 设置 opens a phone's on its list (`show_view`); a page asked for opens on that page.
        if self.view != View::Settings { self.show_view(View::Settings, cx); }
        self.settings_page = page;
        if page == Page::Sync && !cfg!(target_family = "wasm") && (cfg!(mobile) || crate::local_folders::single_workspace()) { self.measure_local_workspace(cx); }
        self.history_look();
        if page == Page::Changes { self.load_changes(cx); }
        self.settings_index = false;
        self.theme_menu = None;
        self.lang_menu = None;
        self.pref_menu = None;
        self.settings_scroll.set_offset(point(px(0.), px(0.)));
        self.shortcut_error = None;
        cx.notify();
    }

    pub(crate) fn render_settings_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        crate::devtools::rows_begin(window);
        let current = (self.view == View::Settings).then_some(self.settings_page);
        let in_trash = self.view == View::Trash;
        let nav_row = |page: Option<Page>, cx: &mut Context<Self>| {
            let on = if page.is_some() { page == current } else { in_trash };
            let (title, icon) = page.map_or((tr("回收站", "Trash"), "bin"), |p| (p.title(), p.icon()));
            // one tab stop for the pages, ↑ ↓ moving through them (Radix's vertical Tabs, `focus::Roving`)
            crate::design::focus::focusable(div().id(SharedString::from(format!("settings-nav-{page:?}"))).h(px(sb::ROW_H)).flex().items_center().pl(px(6.)).pr(px(4.)).rounded(px(sb::ROW_R))
                .relative().children(crate::devtools::row_probe(title))
                .text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).cursor_default()
                .when(on, |d| d.bg(Theme::sidebar_selected()).text_color(Theme::text()))
                .when(!on, |d| d.text_color(Theme::sidebar_text()).hover(|s| s.bg(Theme::sidebar_hover())))
                .child(div().size(px(20.)).flex_none().flex().items_center().justify_center().mr(px(9.)).child(ui::icon(icon, sb::ROW_ICON, Theme::icon())))
                .child(title), sb::ROW_R).picked(on)
                .on_click(cx.listener(move |w, _, _, cx| match page { Some(p) => w.open_settings(p, cx), None => w.show_view(View::Trash, cx) }))
        };
        div().w(px(self.sidebar_w(window))).h_full().flex_none().flex().flex_col().text_color(Theme::text()).font_family(theme::ui_family())
            // The document sidebar's header, 返回 where 添加文件夹 is: the toggle doesn't move.
            .child(self.sidebar_header(Some(crate::ui::header_icon("settings-back", "arrow-left").relative().child(self.folder_page.track("settings-back")).tip(tr("返回", "Back"), Some("Esc"))
                .on_click(cx.listener(|w, _, _, cx| w.close_settings(cx)))), cx))
            // The document sidebar's rhythm: 设置 sits where the first folder's heading does, a
            // row right under the bar, and the rows follow `ROW_GAP` apart.
            .child(div().px(px(sb::SB_X)).flex().flex_col().gap(px(sb::ROW_GAP))
                .child(div().h(px(sb::ROW_H)).flex().items_center().pl(px(4.))
                    .child(div().px(px(4.)).text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).font_weight(FontWeight::SEMIBOLD).text_color(Theme::sidebar_section()).child(tr("设置", "Settings"))))
                .child(crate::design::focus::Roving::new("settings-nav", div().flex().flex_col().gap(px(sb::ROW_GAP)).children(self.settings_nav().map(|p| nav_row(p, cx)).collect::<Vec<_>>())).picks()))
            .into_any_element()
    }

    /// The pages 设置 lists, the sidebar's and a phone's list alike.
    fn settings_nav(&self) -> impl Iterator<Item = Option<Page>> + '_ {
        NAV.iter().copied().filter(|p| match p {
            Some(Page::Changes) => self.timeline.any,
            Some(Page::Agents) => !cfg!(mobile),
            #[cfg(target_family = "wasm")]
            Some(Page::Sync) => crate::web::server_library(),
            _ => true,
        })
    }

    /// With the sidebar hidden: 展开侧栏 where the document page's waits by the traffic lights,
    /// alone, as there.
    pub(crate) fn header_navigation(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.sidebar_open;
        // Touch: the button's glyph on the drawer's icon column, as on the document's bar.
        div().flex().items_center().ml(px(if crate::design::touch() { sb::TOUCH_BUTTON_X - theme::traffic_lights_w() } else { 4. })).gap(px(crate::app::HEADER_ACTIONS_GAP))
            .child(if crate::design::touch() { Button::ghost("settings-collapse").icon(sb::toggle_glyph(open)).no_drag() } else { crate::ui::sidebar_opener("settings-collapse") }
                .tip(if open { tr("收起侧栏", "Hide sidebar") } else { tr("展开侧栏", "Show sidebar") }, Some(crate::shortcuts::hint("workspace::ToggleSidebar", "⌘ + ⌥ + B")))
                .on_click(cx.listener(|w, _, _, cx| { let open = !w.sidebar_open; w.set_sidebar(open, cx); })))
            // no 返回 beside it: it sits where the document sidebar's 添加文件夹 does, and that hides
            // with the sidebar too, so the toggle stays the only thing by the traffic lights (Esc goes back)
            .into_any_element()
    }

    /// Back to where 设置 was opened from: the document, a folder's page or
    /// the default page (that one too when what it was is gone).
    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        // 回收站 opened from a phone's 设置 list: back to that list.
        if self.view == View::Trash && self.trash_from_settings { self.trash_from_settings = false; self.settings_index = true; return self.show_view(View::Settings, cx) }
        // A phone's page: back to 设置's list first.
        if self.view == View::Settings && !self.settings_index && self.settings_phone.get() {
            self.cancel_shortcut_recording(cx);
            self.theme_menu = None; self.lang_menu = None; self.pref_menu = None; self.close_font_menu(cx);
            self.settings_index = true;
            self.settings_scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
            return
        }
        let back = match self.settings_from {
            View::Doc if self.editor.is_some() && self.current.is_some() => View::Doc,
            View::Folder if self.folder_current.is_some() => View::Folder,
            _ => View::Default,
        };
        self.show_view(back, cx);
    }

    /// A phone's 设置, matching 飞记's iOS 26 look: 44pt bar with floating glass back button
    /// and centered title, then one clean grouped white card with blue icons and sync status detail.
    fn render_settings_index(&self, safe_top: f32, cx: &mut Context<Self>) -> AnyElement {
        use crate::design::mobile::{self, GlassButton, ListGroup, ListRow, tone};
        let text_size = if cfg!(mobile) { 16. } else { 17. };
        let pages: Vec<Option<Page>> = self.settings_nav().filter(|p| *p != Some(Page::Shortcuts)).collect();
        let n = pages.len();
        #[cfg(mobile)]
        let sync_detail: String = {
            use crate::qingyu::{QingYu, SyncPhase};
            let v = QingYu::view(cx);
            if let Some(p) = &v.profile {
                match &v.sync {
                    SyncPhase::Syncing => tr("同步中…", "Syncing…").to_string(),
                    SyncPhase::Error(_) => tr("同步出错", "Sync error").to_string(),
                    _ if !v.key_unlocked => tr("需解锁", "Locked").to_string(),
                    _ => if !p.display_name.is_empty() { p.display_name.clone() } else { p.email.clone() },
                }
            } else if let Some((bucket, _)) = &v.bucket {
                if !v.key_unlocked { tr("需解锁", "Locked").to_string() } else { bucket.clone() }
            } else {
                tr("未开启", "Off").to_string()
            }
        };
        #[cfg(not(mobile))]
        let sync_detail = String::new();
        let mut group_card = ListGroup::new("settings-index-all");
        for (i, page) in pages.into_iter().enumerate() {
            let (title, glyph) = page.map_or((tr("回收站", "Trash"), "bin"), |p| (p.title(), p.icon()));
            let mut r = ListRow::new(SharedString::from(format!("settings-index-{page:?}")))
                .icon(glyph, None)
                .title(title)
                .label_size(text_size)
                .chevron()
                .rule(i + 1 < n)
                .ends(i == 0, i + 1 == n)
                .on_click(cx.listener(move |w, _, _, cx| match page {
                    Some(p) => w.open_settings(p, cx),
                    None => { w.show_view(View::Trash, cx); w.trash_from_settings = true; }
                }));
            if page == Some(Page::Sync) && !sync_detail.is_empty() {
                r = r.detail(sync_detail.clone());
            }
            group_card = group_card.child(r);
        }
        let close = GlassButton::new("settings-close", "chevron-left").on_click(cx.listener(|w, _, _, cx| w.close_settings(cx)));
        let column = div().id("settings-index").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_scroll)
            .child(div().w_full().pt(px(mobile::bar_room(safe_top) + 16.)).pb(px(64.)).flex().flex_col().gap(px(20.))
                .child(group_card));
        mobile::page(tone::grouped(), safe_top, mobile::TopBar::new(tr("设置", "Settings")).lead(close), &self.settings_scroll, column)
            .text_color(tone::title()).font_family(theme::ui_family())
            .into_any_element()
    }

    pub(crate) fn render_settings(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let phone = phone(window);
        self.settings_phone.set(phone);
        let safe_top = f32::from(window.insets().safe_area.top);
        if phone && self.settings_index { return self.render_settings_index(safe_top, cx) }
        // The fields keep the colours they were made with: a switch of look since repaints their placeholders.
        for f in [&self.quick_path_field, &self.quick_name_field, &self.sync_proxy_field, &self.comment_author_field] {
            if f.read(cx).placeholder_color != Theme::text_disabled() { f.update(cx, |f, _| f.placeholder_color = Theme::text_disabled()); }
        }
        let page = self.settings_page;
        let body = match page {
            Page::General => self.general_page(cx),
            Page::Appearance => self.appearance_page(cx),
            Page::Editing => self.editing_page(cx),
            Page::Privacy => self.privacy_page(cx),
            Page::Shortcuts => self.shortcut_settings(cx),
            Page::Sync => self.sync_page(window, cx),
            Page::Agents => crate::agent_connect::page(cx),
            Page::Changes => self.changes_page(cx),
            Page::About => self.about_page(cx),
        };
        // a phone's page keeps the name its row in 设置 has (it holds 存储 there too)
        let title = if page == Page::Sync && !phone { tr("同步", "Sync") } else { page.title() };
        // 同步页走登录、解锁这些步骤时，标题换成那一步的名字
        #[cfg(not(target_family = "wasm"))]
        let flow = page == Page::Sync && self.qy_flow_title().is_some();
        #[cfg(target_family = "wasm")]
        let flow = false;
        #[cfg(not(target_family = "wasm"))]
        let title = if flow { self.qy_flow_title().unwrap_or(title) } else { title };
        let keyboard = f32::from(window.insets().ime.bottom);
        if phone {
            use crate::design::mobile::{self, GlassButton, tone};
            let back = GlassButton::new("settings-back", "chevron-left").on_click(cx.listener(|w, _, window, cx| {
                #[cfg(not(target_family = "wasm"))]
                if w.qy_flow_back(window, cx) { return }
                let _ = window;
                w.close_settings(cx)
            }));
            let column = div().id("settings-content").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_scroll)
                .child(div().w_full().flex().flex_col().items_center().px(px(mobile::GROUP_X)).pt(px(mobile::bar_room(safe_top) + 16.)).pb(px(64. + keyboard))
                    .child(div().w_full().max_w(px(COLUMN_W)).flex().flex_col().gap(px(20.)).child(body)));
            return mobile::page(tone::grouped(), safe_top, mobile::TopBar::new(title).lead(back), &self.settings_scroll, column)
                .text_color(tone::title()).font_family(theme::ui_family())
                .into_any_element();
        }
        // The bar only drags the window; the page title heads the centred column.
        let top = div().h(px(crate::app::HEADER_H)).flex_none().flex().items_center().title_bar()
                .when(self.tabs.corner.get(), |d| d.pl(px(theme::traffic_lights_w())).child(self.header_navigation(cx)));
        crate::app::glass_page(top, crate::app::HEADER_H, Some(self.settings_scroll.clone()), div().id("settings-content").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_scroll).child(crate::design::scroll::bar_corners("settings-content", &self.settings_scroll, crate::app::HEADER_H, crate::design::scroll::WINDOW_R))
                .child(div().w_full().flex().flex_col().items_center().px(px(32.)).pt(px(crate::app::HEADER_H)).pb(px(64. + keyboard))
                    .child(div().w_full().max_w(px(COLUMN_W)).flex().flex_col().gap(px(28.))
                        .child(div().flex().items_center().gap(px(16.))
                            // 桌面没有顶栏的返回：退回上一步的按钮放在标题前
                            .when(flow, |d| d.gap(px(8.)).child(Button::ghost("qy-flow-back").icon("arrow-left").tip(tr("返回", "Back"), None)
                                .on_click(cx.listener(|w, _, window, cx| {
                                    #[cfg(not(target_family = "wasm"))]
                                    w.qy_flow_back(window, cx);
                                    let _ = (w, window, cx);
                                }))))
                            .child(settings_heading(title, false))
                            .when(page == Page::Shortcuts, |d| d.child(self.shortcut_actions(cx))))
                        .child(body))))
            .bg(Theme::bg_body()).text_color(Theme::text()).font_family(theme::ui_family())
            .into_any_element()
    }

    /// A phone's value row matching 飞记's iOS 26 Settings: full-row tap, right-side grey value + chevron.
    pub(crate) fn phone_value_row(&self, id: impl Into<ElementId>, title: impl Into<SharedString>, subtitle: Option<SharedString>, value: impl Into<SharedString>, on_click: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> crate::design::mobile::ListRow {
        crate::design::mobile::ListRow::new(id)
            .title(title)
            .subtitle(subtitle)
            .detail(value)
            .chevron()
            .on_click(cx.listener(on_click))
    }

    /// A phone's single-choice setting row: shows the current option with a chevron and opens `phone_sheet`.
    pub(crate) fn phone_choice_row<L: Into<SharedString>>(&self, id: &'static str, title: impl Into<SharedString>, subtitle: Option<SharedString>, labels: Vec<L>, selected: usize, on_pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> crate::design::mobile::ListRow {
        let labels: Vec<SharedString> = labels.into_iter().map(Into::into).collect();
        let current = labels.get(selected).cloned().unwrap_or_default();
        let on = std::rc::Rc::new(on_pick);
        self.phone_value_row(id, title, subtitle, current, move |w, _, _, cx| {
            w.lang_menu = None;
            w.theme_menu = None;
            w.pref_menu = Some(PrefMenu { id: id.into(), labels: labels.clone(), selected, focused: selected, on: on.clone() });
            cx.notify();
        }, cx)
    }

    /// A phone's toggle row: `ListRow` with `mobile::Switch` on the right; tapping anywhere on the row toggles.
    pub(crate) fn phone_switch_row(&self, id: impl Into<ElementId>, title: impl Into<SharedString>, subtitle: Option<SharedString>, on: bool, on_toggle: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> crate::design::mobile::ListRow {
        crate::design::mobile::ListRow::new(id)
            .title(title)
            .subtitle(subtitle)
            .child(crate::design::mobile::Switch::new(on))
            .on_click(cx.listener(on_toggle))
    }

    fn general_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs();
        let phone = self.settings_phone.get();
        let g = crate::design::geo();
        if phone {
            let current = p.lang();
            let mut basics = vec![
                self.phone_value_row("lang-picker", tr("界面语言", "Interface language"), None, current.name(), move |w, _, _, cx| {
                    w.pref_menu = None;
                    w.lang_menu = if w.lang_menu.is_some() { None } else { Some(current) };
                    cx.notify();
                }, cx),
            ];
            if !cfg!(target_family = "wasm") {
                basics.push(self.phone_choice_row("pref-start", tr("启动时打开", "On launch"),
                    desc(tr("上次阅读的文档，或文档文件夹。", "The document read last, or the documents folder.")),
                    vec![tr("上次文档", "Last document"), tr("文档文件夹", "Documents folder")], p.start_folder as usize,
                    |w, i, cx| w.set_pref(|p| p.start_folder = i == 1, cx), cx));
            }
            let search_sel = match p.search_engine.as_str() { "baidu" => 1, "bing" => 2, "duckduckgo" => 3, _ => 0 };
            let links = vec![
                self.phone_choice_row("search-engine", tr("网页搜索", "Web search"), None,
                    vec!["Google", tr("百度", "Baidu"), "Bing", "DuckDuckGo"], search_sel,
                    |w, i, cx| w.set_pref(|p| p.search_engine = ["", "baidu", "bing", "duckduckgo"][i].into(), cx), cx),
            ];
            return div().w_full().flex().flex_col().gap(px(20.))
                .child(phone_group("group-general", Some(tr("基本", "Basics")), None, basics))
                .child(phone_group("group-links", Some(tr("链接与搜索", "Links and search")),
                    Some(tr("选中文字后「网页搜索」用哪个网站。", "Which site “Web search” opens the selected text in.")), links))
                .into_any_element();
        }
        // 打开链接: which browser a clicked link (and 网页搜索) opens in. The
        // list is what this Mac has, so the row is only there when there is a
        // choice to make.
        let browsers = browsers();
        let links = if browsers.is_empty() {
            vec![]
        } else {
            let sel = browsers.iter().position(|b| *b == p.browser).map_or(0, |i| i + 1);
            let labels: Vec<&'static str> = std::iter::once(tr("系统默认", "Default")).chain(browsers.iter().copied()).collect();
            vec![row(tr("打开链接", "Open links"), desc(tr("点击链接时用哪个浏览器打开；网页搜索也用它。", "Which browser a link opens in; “Web search” uses it too.")), {
                self.select("browser", labels, sel, |w, i, cx| {
                    let app = crate::settings::browser_at(i);
                    w.set_pref(|p| p.browser = app.clone(), cx)
                }, cx)
            }).into_any_element()]
        };
        let lang_row = row(tr("界面语言", "Interface language"), None, {
            let anchor = self.lang_anchor.clone();
            let current = p.lang();
            popup_button("lang-picker", current.name(), self.lang_menu.is_some())
                .child(canvas(move |b, _, _| anchor.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
                .relative()
                .on_click(cx.listener(move |w, _, _, cx| { w.pref_menu = None; w.lang_menu = if w.lang_menu.is_some() { None } else { Some(current) }; cx.notify(); }))
        }).into_any_element();
        let start_row = (!cfg!(target_family = "wasm")).then(|| row(tr("启动时打开", "On launch"), desc(tr("上次阅读的文档，或文档文件夹。", "The document read last, or the documents folder.")),
            segmented("pref-start", &[tr("上次文档", "Last document"), tr("文档文件夹", "Documents folder")], p.start_folder as usize,
                |w, i, cx| w.set_pref(|p| p.start_folder = i == 1, cx), cx)).into_any_element());
        let search_sel = match p.search_engine.as_str() { "baidu" => 1, "bing" => 2, "duckduckgo" => 3, _ => 0 };
        let search_row = row(tr("网页搜索", "Web search"), desc(tr("选中文字后「网页搜索」用哪个网站。", "Which site “Web search” opens the selected text in.")), {
            self.select("search-engine", vec!["Google", tr("百度", "Baidu"), "Bing", "DuckDuckGo"], search_sel,
                |w, i, cx| w.set_pref(|p| p.search_engine = ["", "baidu", "bing", "duckduckgo"][i].into(), cx), cx)
        }).into_any_element();
        div().w_full().flex().flex_col().gap(px(g.section_gap))
            // On the web a visit always opens on its folder's page and has no files opened alone.
            .child(group("group-general", Some(tr("基本", "Basics")), [
                Some(lang_row),
                start_row,
            ].into_iter().flatten().collect()))
            .child(group("group-links", Some(tr("链接与搜索", "Links and search")), links.into_iter().chain([search_row]).collect()))
            .into_any_element()
    }

    /// 网络与隐私: everything that may go over the network on its own (split off 通用, 2026-12-04).
    fn privacy_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs();
        if self.settings_phone.get() {
            return div().w_full().flex().flex_col().gap(px(20.))
                .child(phone_group("group-privacy-remote", None,
                    Some(tr("关闭后不联网，网络图片显示为占位，点击单独加载。", "When off the app stays offline; web images show a placeholder you can tap to load.")),
                    vec![self.phone_switch_row("pref-remote", tr("自动下载网络图片", "Download web images"), None, p.remote_images,
                        |w, _, _, cx| w.set_pref(|p| p.remote_images = !p.remote_images, cx), cx)]))
                .child(phone_group("group-privacy-stats", None,
                    Some(tr("轻羽每天发送一次匿名的使用次数，只有计数，不含任何个人信息、文档内容或文件名。", "QingYu sends anonymous usage counts once a day. Only counts: no personal information, documents or file names.")),
                    vec![self.phone_switch_row("pref-usage-stats", tr("匿名使用统计", "Anonymous usage statistics"), None, p.usage_stats.unwrap_or(p.auto_update),
                        |w, _, _, cx| w.set_pref(|p| p.usage_stats = Some(!p.usage_stats.unwrap_or(p.auto_update)), cx), cx)]))
                .into_any_element();
        }
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
            .child(group("group-privacy", None, [
                Some(row(tr("自动下载网络图片", "Download web images"), desc(tr("关闭后不联网，网络图片显示为占位，点击单独加载。", "When off the app stays offline; web images show a placeholder you can click to load.")),
                    switch("pref-remote", p.remote_images).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.remote_images = !p.remote_images, cx)))).into_any_element()),
                // the web is always the latest build; mobile updates through its store
                (!cfg!(any(target_family = "wasm", mobile))).then(|| row(tr("自动检查更新", "Check for updates automatically"), desc(tr("只读取一份版本信息，不发送任何数据；新版本由你决定何时下载安装。", "Reads a version file and sends nothing about you; you decide when to download and install.")),
                    switch("pref-update", p.auto_update).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.auto_update = !p.auto_update, cx)))).into_any_element()),
                Some(row(tr("匿名使用统计", "Anonymous usage statistics"), desc(tr("轻羽和命令行工具 qingyu 每天发送一次匿名的使用次数，例如应用打开了几次、各命令运行了几次。只有计数，不含任何个人信息、文档内容或文件名。", "QingYu and the qingyu command line tool send anonymous usage counts once a day, such as how often the app was opened and each command ran. Only counts: no personal information, documents or file names.")),
                    switch("pref-usage-stats", p.usage_stats.unwrap_or(p.auto_update)).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.usage_stats = Some(!p.usage_stats.unwrap_or(p.auto_update)), cx)))).into_any_element()),
            ].into_iter().flatten().collect()))
            // 网络代理: every request Quiet makes on its own goes through it (moved here from 同步, 2026-12-08)
            .when(!cfg!(any(target_family = "wasm", mobile)), |d| d.child(self.proxy_group(cx)))
            .into_any_element()
    }

    /// 编辑: how typing behaves, what ⌘N makes, quick notes and the snapshots kept (split off 通用,
    /// 2026-12-04).
    fn editing_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs();
        let phone = self.settings_phone.get();
        let new_key = crate::shortcuts::hint("workspace::NewDoc", "⌘N");
        let vim_key = crate::shortcuts::hint("workspace::ToggleVim", "⌘ + Shift + J");
        let g = crate::design::geo();
        // A phone has no keys for Vim or ⌘N, and no quick-note window: its page is the typing itself.
        let ios = cfg!(mobile);
        if phone {
            let comment_field = crate::design::Field::new("pref-comment-author").sized(crate::design::FieldSize::Sm).w_full()
                .child(div().flex_1().min_w_0().child(self.comment_author_field.clone()));
            let limit = self.history_limit;
            let history = crate::design::mobile::ListRow::new("pref-history").passive()
                .title(tr("版本历史", "Version history"))
                .child(crate::design::mobile::Stepper::new("history", limit.to_string())
                    .can_minus(limit > 1).can_plus(limit < 30)
                    .on_minus(cx.listener(|w, _, window, cx| w.change_history_limit(-1, window, cx)))
                    .on_plus(cx.listener(|w, _, window, cx| w.change_history_limit(1, window, cx))));
            return div().w_full().flex().flex_col().gap(px(20.))
                .child(phone_group("group-editing", None,
                    Some(tr("在正文开头按退格键时回到标题；输入时在汉字与英文字母、数字之间自动加空格，代码、链接和公式里不加。",
                        "Backspace at the start of the body returns to the title; spaces are added automatically between Chinese and Latin letters or digits except in code, links and formulas.")),
                    vec![
                        self.phone_switch_row("pref-backspace-title", tr("退格键回到标题", "Backspace returns to title"), None, p.backspace_to_title,
                            |w, _, _, cx| w.set_pref(|p| p.backspace_to_title = !p.backspace_to_title, cx), cx),
                        self.phone_switch_row("pref-cjk-spacing", tr("中英文之间自动加空格", "Space between Chinese and English"), None, p.cjk_spacing,
                            |w, _, _, cx| w.set_pref(|p| p.cjk_spacing = !p.cjk_spacing, cx), cx),
                    ]))
                // as on the desktop: no quick-note window or global shortcut on the web or a phone
                .when(!cfg!(any(target_family = "wasm", mobile)), |d| d.child(self.quick_notes_phone(cx)))
                .child(phone_group_mixed("group-comments", Some(tr("评论", "Comments")),
                    Some(tr("你在这台设备上写的评论和回复显示的名字。留空则用系统账户的名字。", "The name your comments and replies on this device carry. Empty uses your account's name.")),
                    vec![phone_field_row(tr("评论署名", "Comment name"), comment_field)]))
                // the range would be cut short beside the stepper: it goes under the group
                .child(phone_group("group-history", None, Some(tr("每篇文档保留的历史版本数（1–30 份）", "Snapshots kept for each document (1–30)")), vec![history]))
                .child(self.spelling_group(cx))
                .into_any_element();
        }
        let cjk = if ios { tr("输入时在汉字和英文字母、数字之间自动加一个空格，代码、链接和公式里不加。", "While typing, adds a space between Chinese characters and Latin letters or digits, except in code, links and formulas.") }
            else { tr("输入时在汉字和英文字母、数字之间自动加一个空格，代码、链接和公式里不加。已有的文字可用「编辑 › 整理本文空格」。", "While typing, adds a space between Chinese characters and Latin letters or digits, except in code, links and formulas. For existing text use Edit › Add Spaces Between Chinese and English.") };
        div().w_full().flex().flex_col().gap(px(g.section_gap))
            .child(group("group-editing", None, vec![
                row(tr("退格键回到标题", "Backspace returns to title"), desc(tr("在正文开头按退格键时回到标题，第一段文字并入标题。关闭后光标留在正文。", "Backspace at the start of the body moves to the title, joining the first paragraph to it. When off the caret stays in the body.")),
                    switch("pref-backspace-title", p.backspace_to_title).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.backspace_to_title = !p.backspace_to_title, cx)))).into_any_element(),
                row(tr("中英文之间自动加空格", "Space between Chinese and English"), desc(cjk),
                    switch("pref-cjk-spacing", p.cjk_spacing).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.cjk_spacing = !p.cjk_spacing, cx)))).into_any_element(),
            ].into_iter().chain((!ios).then(|| {
                row(tr("Vim 编辑模式", "Vim mode"), Some(tr("在正文里使用 Vim 的按键：普通、插入和可视模式，按 Esc 回到普通模式。按 ⌘⇧J 随时开关。", "Use Vim keys in the document: Normal, Insert and Visual modes; Esc returns to Normal. ⌘⇧J turns it on and off.").replace("⌘⇧J", vim_key).into()),
                    switch("pref-vim", p.vim).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.vim = !p.vim, cx)))).into_any_element()
            })).chain((p.vim && !ios && !cfg!(target_os = "linux")).then(|| {
                row(tr("自动切换输入法", "Switch input method automatically"), desc(tr("离开插入模式时切到英文输入，回到插入模式时切回来。", "Switches to English input outside Insert mode and back when you insert.")),
                    switch("pref-vim-ime", p.vim_ime).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.vim_ime = !p.vim_ime, cx)))).into_any_element()
            })).collect()))
            .when(!ios, |d| d.child(group("group-new", Some(tr("新建", "New")), vec![
                // The key as bound (Ctrl+N off macOS, or the user's own), in every language's text.
                row(tr("快捷新建默认类型", "Quick new (⌘N)").replace("⌘N", new_key), Some(tr("⌘N 新建时创建的类型；「记住上次」沿用你上次从新建菜单选的类型。", "What ⌘N creates; “Last used” repeats the type you last picked from the New menu.").replace("⌘N", new_key).into()), {
                    let sel = match p.new_default.as_str() { "doc" => 1, "markdown" => 2, _ => 0 };
                    self.select("quick-new", vec![tr("记住上次", "Last used"), tr("文档", "Document"), "Markdown"], sel,
                        |w, i, cx| w.set_pref(|p| p.new_default = ["", "doc", "markdown"][i].into(), cx), cx)
                }).into_any_element(),
            ]))
            // the web has no note windows and no global shortcut
            .when(!cfg!(target_family = "wasm"), |d| d.child(group("group-quick-notes", Some(tr("快速笔记", "Quick notes")), self.quick_notes(cx)))))
            .child(group("group-images", Some(tr("图片", "Pictures")), vec![
                row(tr("插入图片的默认宽度", "Width of new pictures"), desc(tr("拖入、粘贴或选取的图片插入时的宽度。之后仍可拖动图片边缘调整；把图片拖到另一张图片的左右两侧，可以并排放在一行。", "How wide a dropped, pasted or picked picture comes in. You can still drag its edges later; drag a picture to the left or right of another to put them side by side.")), {
                    let sel = match p.image_width.as_str() { "fit" => 1, "half" => 2, _ => 0 };
                    self.select("image-width", vec![tr("原始大小", "Original size"), tr("适应页宽", "Page width"), tr("页宽的一半", "Half the page")], sel,
                        |w, i, cx| w.set_pref(|p| p.image_width = ["", "fit", "half"][i].into(), cx), cx)
                }).into_any_element(),
            ]))
            .child(group("group-comments", Some(tr("评论", "Comments")), vec![
                wide_row(tr("评论署名", "Comment name"), desc(tr("你在这台设备上写的评论和回复显示的名字。留空则用系统账户的名字。", "The name your comments and replies on this device carry. Empty uses your account's name.")),
                    crate::design::Field::new("pref-comment-author").sized(crate::design::FieldSize::Sm).when(phone, |f| f.w_full()).when(!phone, |f| f.w(px(200.)))
                        .child(div().flex_1().min_w_0().child(self.comment_author_field.clone()))).into_any_element(),
            ]))
            .child(group("group-history", Some(tr("版本历史", "Version history")), self.history_rows(cx)))
            .child(self.spelling_group(cx))
            .into_any_element()
    }

    /// 外观's two font rows (界面字体, 文档字体): the family in use and a list of
    /// every family the system has. `about` describes the row; a family that
    /// was uninstalled since it was picked says so instead.
    fn font_row(&self, target: FontTarget, title: &'static str, about: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let family = target.current();
        let description = if family.is_empty() || crate::fonts::installed(&family, cx) {
            desc(about)
        } else if let Some(e) = crate::font_downloads::by_family(&family) {
            Some(if crate::font_downloads::pending(&e.id) { tr("正在载入这个字体…", "Loading that font…").into() }
                else { tr("这个字体还没下载（或已被删除），暂时用默认字体显示。打开列表可以重新下载。", "That font isn't downloaded (or was deleted); the default face stands in. Open the list to download it again.").into() })
        } else {
            Some(tr("这个字体没有安装，暂时用默认字体显示。", "That font isn't installed; the default face stands in for now.").into())
        };
        let label: SharedString = if family.is_empty() { target.reset_label().into() }
            else { crate::font_downloads::by_family(&family).map_or_else(|| family.clone(), |e| e.name().to_string()).into() };
        if self.settings_phone.get() {
            return self.phone_value_row(SharedString::from(format!("{}-font-picker", target.key())), title, None, label,
                move |w, _, window, cx| w.toggle_font_menu(target, window, cx), cx).into_any_element();
        }
        row(title, description, {
            let anchors = self.font_anchors.clone();
            let key = target.key();
            let open = self.font_menu.as_ref().is_some_and(|m| m.target == target);
            popup_button(format!("{}-font-picker", target.key()), label, open)
                .child(canvas(move |b, _, _| { anchors.borrow_mut().insert(key, b); }, |_, _, _, _| {}).absolute().inset_0())
                .children(crate::devtools::anchor_probe(format!("{}-font-picker", target.key())))
                .relative()
                .on_click(cx.listener(move |w, _, window, cx| w.toggle_font_menu(target, window, cx)))
        }).into_any_element()
    }

    fn appearance_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let phone = self.settings_phone.get();
        let current = prefs().theme_id();
        let list = themes::themes();
        let sel = list.iter().find(|t| t.id == current).or_else(|| list.first());
        let (sel_id, sel_name, sel_path, customized, own, warnings) = match sel {
            Some(t) => (t.id.clone(), t.name().to_string(), t.path.clone(), t.customized(), t.bundled.is_none(), t.warnings.clone()),
            None => ("craft".into(), "Craft".into(), None, false, false, vec![]),
        };
        drop(list);
        let errors = themes::errors();
        let where_: SharedString = match &sel_path {
            // Inside the library: the short path (the full one wraps on narrow windows).
            Some(p) => p.strip_prefix(crate::store::Store::active_dir()).unwrap_or(p).display().to_string().into(),
            None => tr("内置主题", "Built in").into(),
        };
        let (edit_id, dup_id, rm_id, open_id) = (sel_id.clone(), sel_id.clone(), sel_id.clone(), sel_id);
        let shown = { let list = themes::themes(); list.iter().find(|t| t.id == current).or_else(|| list.first()).map(|t| sample_page(t, PAGE_S)) };
        let sample = div().w_full().h(px(if phone { 380. } else { 640. })).children(shown);
        if phone {
            let appearance_sel = match prefs().appearance.as_str() { "light" => 1, "dark" => 2, _ => 0 };
            let motion_sel = usize::from(prefs().motion == "high");
            let ui_font_sel = match prefs().ui_font.as_str() { "small" => 0, "large" => 2, _ => 1 };
            let body_pt = themes::active().num("page.size");
            let doc_pt = themes::doc_size_pt(&prefs().doc_size, body_pt);
            let doc_preset = themes::DOC_PRESETS.iter().position(|n| themes::doc_size_pt(n, body_pt) == doc_pt);
            let doc_custom = DOC_CUSTOM.with(|c| c.get()) || doc_preset.is_none();
            let doc_sel = if doc_custom { 4 } else { doc_preset.unwrap_or(1) };
            let title_sel = title_mode_of(&prefs().title_size) as usize;
            let font_list_row = |target: FontTarget, title: &'static str, cx: &mut Context<Self>| {
                let family = target.current();
                let label: SharedString = if family.is_empty() { target.reset_label().into() }
                    else { crate::font_downloads::by_family(&family).map_or_else(|| family.clone(), |e| e.name().to_string()).into() };
                self.phone_value_row(SharedString::from(format!("{}-font-picker", target.key())), title, None, label,
                    move |w, _, window, cx| w.toggle_font_menu(target, window, cx), cx)
            };
            let labels = vec![tr("小", "Small"), tr("标准", "Default"), tr("大", "Large"), tr("特大", "Extra large"), tr("自定义", "Custom")];
            let shown_val: SharedString = if doc_custom { format!("{doc_pt} pt").into() } else { labels[doc_sel].into() };
            let labels_owned: Vec<SharedString> = labels.into_iter().map(Into::into).collect();
            let on_doc_size = std::rc::Rc::new(move |w: &mut Workspace, i: usize, cx: &mut Context<Workspace>| {
                DOC_CUSTOM.with(|c| c.set(i == 4));
                w.set_pref(|p| p.doc_size = if i == 4 { format!("{doc_pt}") } else { themes::DOC_PRESETS[i].into() }, cx)
            });
            let doc_size_row = self.phone_value_row("doc-size", tr("正文字号", "Text size"), None, shown_val, move |w, _, _, cx| {
                w.lang_menu = None; w.theme_menu = None;
                w.pref_menu = Some(PrefMenu { id: "doc-size".into(), labels: labels_owned.clone(), selected: doc_sel, focused: doc_sel, on: on_doc_size.clone() });
                cx.notify();
            }, cx);
            let step = move |d: f32| move |w: &mut Workspace, _: &ClickEvent, _: &mut Window, cx: &mut Context<Workspace>| {
                let next = (doc_pt + d).clamp(themes::DOC_MIN, themes::DOC_MAX);
                if next != doc_pt { w.set_doc_size_soon(format!("{next}"), cx) }
            };
            let theme_row = self.phone_value_row("theme-picker", tr("文档主题", "Document theme"), None, sel_name, move |w, _, _, cx| {
                if w.theme_menu.is_none() && !themes::all_loaded() {
                    themes::load(&prefs().theme_id(), true, || cx.text_system().all_font_names());
                }
                w.theme_menu = if w.theme_menu.is_some() { None } else { Some(open_id.clone()) };
                cx.notify();
            }, cx);
            let mut doc_rows: Vec<AnyElement> = vec![
                font_list_row(FontTarget::Doc, tr("文档字体", "Document font"), cx).ends(true, false).into_any_element(),
                font_list_row(FontTarget::Code, tr("代码字体", "Code font"), cx).into_any_element(),
                doc_size_row.into_any_element(),
            ];
            if doc_custom {
                doc_rows.push(crate::design::mobile::ListRow::new("doc-size-stepper").passive()
                    .title(tr("自定义字号", "Custom size"))
                    .child(crate::design::mobile::Stepper::new("doc-size", format!("{doc_pt} pt"))
                        .can_minus(doc_pt > themes::DOC_MIN).can_plus(doc_pt < themes::DOC_MAX)
                        .on_minus(cx.listener(step(-1.)))
                        .on_plus(cx.listener(step(1.)))).into_any_element());
            }
            doc_rows.push(self.phone_choice_row("title-size", tr("标题", "Title"), None, vec![tr("标准", "Default"), tr("小", "Small"), tr("隐藏", "Hidden")], title_sel,
                |w, i, cx| w.set_pref(|p| p.title_size = ["", "small", "hidden"][i].into(), cx), cx).into_any_element());
            doc_rows.push(self.phone_switch_row("pref-doc-info", tr("文档信息", "Document info"),
                desc(tr("显示创建时间和最近修改时间", "Shows created and modified dates")), prefs().doc_info,
                |w, _, _, cx| w.set_pref(|p| p.doc_info = !p.doc_info, cx), cx).into_any_element());
            doc_rows.push(theme_row.into_any_element());
            doc_rows.push(sample.into_any_element());
            return div().w_full().flex().flex_col().gap(px(20.))
                .child(phone_group("group-appearance", None,
                    Some(tr("克制：切换即时，只有拖拽带动画。丰富：展开收起和选中也带动画。", "Low: switching is instant, only dragging animates. High: folding and selection animate too.")),
                    vec![
                        self.phone_choice_row("appearance", tr("外观", "Appearance"), None, vec![tr("跟随系统", "System"), tr("浅色", "Light"), tr("深色", "Dark")], appearance_sel,
                            |w, i, cx| w.set_pref(|p| p.appearance = ["", "light", "dark"][i].into(), cx), cx),
                        self.phone_choice_row("motion", tr("动画", "Animation"), None, vec![tr("克制", "Low"), tr("丰富", "High")], motion_sel,
                            |w, i, cx| w.set_pref(|p| p.motion = ["", "high"][i].into(), cx), cx),
                    ]))
                .child(phone_group("group-interface", Some(tr("界面", "Interface")), None, vec![
                    font_list_row(FontTarget::Ui, tr("界面字体", "Interface font"), cx),
                    self.phone_choice_row("ui-font", tr("界面字号", "Interface size"), None, vec![tr("小", "Small"), tr("标准", "Default"), tr("大", "Large")], ui_font_sel,
                        |w, i, cx| w.set_pref(|p| p.ui_font = ["small", "", "large"][i].into(), cx), cx),
                ]))
                .child(phone_group_mixed("group-document", Some(tr("文档", "Document")),
                    Some(tr("隐藏标题后只在光标移到标题时显示，标题和文件名不受影响。", "When hidden, the title shows only while editing it; the title and file name stay.")),
                    doc_rows))
                .children(errors.into_iter().chain(warnings.into_iter().take(8).map(|w| format!("{}：{w}", tr("未生效", "Ignored")))).map(|e| div().px(px(4.)).text_size(px(theme::ui_font_small())).line_height(px(theme::ui_font_small() + 6.)).text_color(Theme::danger()).child(e)))
                .into_any_element();
        }
        let anchor = self.theme_anchor.clone();
        let picker = popup_button("theme-picker", sel_name, self.theme_menu.is_some())
            .child(canvas(move |b, _, _| anchor.set(Some(b)), |_, _, _, _| {}).absolute().inset_0())
            .relative()
            .on_click(cx.listener(move |w, _, _, cx| {
                if w.theme_menu.is_none() && !themes::all_loaded() {
                    themes::load(&prefs().theme_id(), true, || cx.text_system().all_font_names());
                }
                w.theme_menu = if w.theme_menu.is_some() { None } else { Some(open_id.clone()) };
                cx.notify();
            }));
        let theme_row = row(tr("文档主题", "Document theme"), None, picker).into_any_element();
        let appearance_sel = match prefs().appearance.as_str() { "light" => 1, "dark" => 2, _ => 0 };
        let appearance_row = row(tr("外观", "Appearance"), None,
            segmented("appearance", &[tr("跟随系统", "System"), tr("浅色", "Light"), tr("深色", "Dark")], appearance_sel,
                |w, i, cx| w.set_pref(|p| p.appearance = ["", "light", "dark"][i].into(), cx), cx)).into_any_element();
        let motion_sel = usize::from(prefs().motion == "high");
        let motion_row = row(tr("动画", "Animation"), Some(tr("克制：切换即时，只有拖拽带动画。丰富：展开收起、选中和悬停也带动画。", "Low: switching is instant, only dragging animates. High: folding, selection and hover animate too.").into()),
            segmented("motion", &[tr("克制", "Low"), tr("丰富", "High")], motion_sel,
                |w, i, cx| w.set_pref(|p| p.motion = ["", "high"][i].into(), cx), cx)).into_any_element();
        let ui_font_sel = match prefs().ui_font.as_str() { "small" => 0, "large" => 2, _ => 1 };
        let ui_font_row = row(tr("界面字号", "Interface size"), None,
            segmented("ui-font", &[tr("小", "Small"), tr("标准", "Default"), tr("大", "Large")], ui_font_sel,
                |w, i, cx| w.set_pref(|p| p.ui_font = ["small", "", "large"][i].into(), cx), cx)).into_any_element();
        let body_pt = themes::active().num("page.size");
        let doc_pt = themes::doc_size_pt(&prefs().doc_size, body_pt);
        let doc_preset = themes::DOC_PRESETS.iter().position(|n| themes::doc_size_pt(n, body_pt) == doc_pt);
        let doc_custom = DOC_CUSTOM.with(|c| c.get()) || doc_preset.is_none();
        let doc_sel = if doc_custom { 4 } else { doc_preset.unwrap_or(1) };
        let doc_step = move |d: f32| move |w: &mut Workspace, _: &ClickEvent, _: &mut Window, cx: &mut Context<Workspace>| {
            let next = (doc_pt + d).clamp(themes::DOC_MIN, themes::DOC_MAX);
            if next != doc_pt { w.set_doc_size_soon(format!("{next}"), cx) }
        };
        let doc_size_row = wide_row(tr("正文字号", "Text size"), None,
            div().flex_none().flex().flex_col().gap(px(10.)).items_end()
                .child(segmented("doc-size", &[tr("小", "Small"), tr("标准", "Default"), tr("大", "Large"), tr("特大", "Extra large"), tr("自定义", "Custom")], doc_sel,
                    move |w, i, cx| {
                        DOC_CUSTOM.with(|c| c.set(i == 4));
                        w.set_pref(|p| p.doc_size = if i == 4 { format!("{doc_pt}") } else { themes::DOC_PRESETS[i].into() }, cx)
                    }, cx))
                .when(doc_custom, |d| d.child(div().flex_none().flex().items_center().gap(px(12.))
                    .child(button("doc-size-minus", "−").on_click(cx.listener(doc_step(-1.))))
                    .child(div().w(px(56.)).flex().items_center().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text()).child(format!("{doc_pt} pt")))
                    .child(button("doc-size-plus", "+").on_click(cx.listener(doc_step(1.))))))).into_any_element();
        let title_sel = title_mode_of(&prefs().title_size) as usize;
        let title_row = row(tr("标题", "Title"), desc(tr("文档顶部的大标题。隐藏后只在光标移到标题时显示，标题和文件名不受影响。", "The large title at the top of a note. When hidden it shows only while the caret is in it; the title and file name stay.")),
            segmented("title-size", &[tr("标准", "Default"), tr("小", "Small"), tr("隐藏", "Hidden")], title_sel,
                |w, i, cx| w.set_pref(|p| p.title_size = ["", "small", "hidden"][i].into(), cx), cx)).into_any_element();
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
            .child(div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
                .child(group("group-appearance", None, [
                    Some(appearance_row),
                    Some(motion_row),
                    // 窗口背景: the sidebar sits on the desktop material by
                    // default; a busy wallpaper behind it can be distracting. (A browser has none; iOS neither.)
                    (!cfg!(target_family = "wasm") && !cfg!(mobile)).then(|| row(tr("窗口背景", "Window background"), Some(tr("默认让侧栏透出桌面的毛玻璃。开启后整个窗口不透明，背景里动的东西不会透进来。", "By default the sidebar shows the desktop through a frosted surface. Turn this on for an opaque window.").into()),
                        switch("pref-opaque", prefs().opaque_window).on_click(cx.listener(|w, _, window, cx| {
                            w.set_pref(|p| p.opaque_window = !p.opaque_window, cx);
                            window.refresh();
                        }))).into_any_element()),
                ].into_iter().flatten().collect()))
                // 界面, then 文档: each font before its size, and the document theme last, right above
                // the sample it shapes (the user's order, 2026-11-25)
                .child(group("group-interface", if phone { None } else { Some(tr("界面", "Interface")) }, vec![
                    // 界面字体: the chrome — sidebar, menus, this page.
                    self.font_row(FontTarget::Ui, tr("界面字体", "Interface font"),
                        tr("侧栏、菜单和设置页用这个字体；文档用下面的「文档字体」。", "The sidebar, menus and settings use it; the note has its own below."), cx),
                    // 界面字号: the sidebar and this page together, so the pairs
                    // (label, description) stay in proportion.
                    ui_font_row,
                ]))
                .child(group("group-document", if phone { None } else { Some(tr("文档", "Document")) }, [
                    // 文档字体: every family the system has, for the note's
                    // body text and headings (code keeps the theme's).
                    Some(self.font_row(FontTarget::Doc, tr("文档字体", "Document font"),
                        tr("正文和标题用这个字体；代码用下面的「代码字体」。", "Body text and headings use it; code has its own below."), cx)),
                    // 代码字体 (#495): inline code and code blocks; the theme's monospace face until one is picked.
                    Some(self.font_row(FontTarget::Code, tr("代码字体", "Code font"),
                        tr("行内代码和代码块用这个字体，建议选等宽字体。", "Inline code and code blocks use it; a monospace face suits best."), cx)),
                    Some(doc_size_row),
                    // 默认页宽 (#585, #604): what a document takes until its 「…」 › 页宽 picks one.
                    Some(row(tr("默认页宽", "Default page width"), desc(tr("文档的正文宽度。在单篇文档的「…」菜单里选过页宽的，按它自己的。", "How wide a note's text runs. A note given its own width in its ··· menu keeps it.")), {
                        let sel = page_width_of(&prefs().page_width) as usize;
                        segmented("page-width", &[tr("标准", "Standard"), tr("较宽", "Wide"), tr("全宽", "Full width")], sel,
                            |w, i, cx| w.set_pref(|p| p.page_width = ["", "wide", "full"][i].into(), cx), cx)
                    }).into_any_element()),
                    Some(title_row),
                    // 文档信息: the row under the title, as Feishu shows one (each document can still hide it or pick its items).
                    Some(row(tr("文档信息", "Document info"), desc(tr("在标题下方显示创建时间和最近修改时间。", "Shows when a note was created and last modified, under its title.")),
                        switch("pref-doc-info", prefs().doc_info).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.doc_info = !p.doc_info, cx)))).into_any_element()),
                    // 文档大纲 (#518): which margin the outline takes, or none (`hide_outline` stays the off switch).
                    (!cfg!(mobile)).then(|| row(tr("文档大纲", "Outline"), desc(tr("在正文旁显示标题目录。", "Shows the headings beside the text.")), {
                        let p = prefs();
                        let sel = if p.hide_outline { 2 } else { usize::from(p.outline_right) };
                        segmented("pref-outline", &[tr("左侧", "Left"), tr("右侧", "Right"), tr("关闭", "Off")], sel,
                            |w, i, cx| w.set_pref(|p| { p.hide_outline = i == 2; if i < 2 { p.outline_right = i == 1 } }, cx), cx)
                    }).into_any_element()),
                    Some(theme_row),
                    Some(sample.into_any_element()),
                ].into_iter().flatten().chain(THEME_CSS.then(|| {
                    row(tr("主题 CSS", "Theme CSS"), Some(where_),
                        div().flex().items_center().gap(px(8.))
                            .when(customized || own, |d| d.child(link_button("theme-remove", if customized { tr("恢复默认", "Restore") } else { tr("删除", "Delete") })
                                .on_click(cx.listener(move |w, _, _, cx| w.remove_theme(&rm_id, cx)))))
                            .child(button("theme-duplicate", tr("复制为新主题", "Duplicate")).on_click(cx.listener(move |w, _, _, cx| w.duplicate_theme(&dup_id, cx))))
                            .child(button("theme-edit", tr("编辑 CSS", "Edit CSS")).on_click(cx.listener(move |w, _, _, cx| w.edit_theme(&edit_id, cx))))).into_any_element()
                })).collect()))
                .children(errors.into_iter().chain(warnings.into_iter().take(8).map(|w| format!("{}：{w}", tr("未生效", "Ignored")))).map(|e| div().px(px(4.)).text_size(px(theme::ui_font_small())).line_height(px(theme::ui_font_small() + 6.)).text_color(Theme::danger()).child(e)))
                )
            .into_any_element()
    }

    /// 版本历史: the retention count is stored in the library, so every
    /// window sees it; the cached copy only avoids reading a file per frame.
    pub(crate) fn change_history_limit(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let next = (self.store.history_limit() as i32 + delta).clamp(1, 30) as u32;
        if self.store.set_history_limit(next).is_err() { return }
        self.history_limit = next;
        // Other windows cache the number for their settings page; saving
        // always reads the library, so this is display-only.
        for handle in cx.windows().into_iter()
            .filter(|w| w.window_id() != window.window_handle().window_id())
            .filter_map(|w| w.downcast::<Workspace>()) {
            let _ = handle.update(cx, |ws, _, cx| { ws.history_limit = next; cx.notify() });
        }
        cx.notify();
    }

    fn measure_local_workspace(&mut self, cx: &mut Context<Self>) {
        self.local_storage_usage = None;
        let Some(path) = self.store.shown_tops().into_iter().next().map(|(_, _, path, _)| path) else { return; };
        cx.spawn(async move |this, cx| {
            let usage = cx.background_executor().spawn(async move { crate::store::Store::storage_usage(&path) }).await;
            let _ = this.update(cx, |w, cx| { w.local_storage_usage = Some(usage); cx.notify(); });
        }).detach();
    }

    /// Mobile read-only storage usage group for Settings › Storage & Sync.
    #[cfg(mobile)]
    pub(crate) fn mobile_storage_group(&self, cx: &mut Context<Self>) -> Div {
        use crate::design::{chip, color, mobile::{self, ListRow}};
        let top = self.store.top_folders().into_iter().next();
        let usage = self.local_storage_usage.as_ref().and_then(|r| r.as_ref().ok());
        let total = usage.map(|n| n.iter().sum::<u64>());
        let total_label = total.map(crate::docinfo::format_size).unwrap_or_else(|| {
            if top.as_ref().is_none_or(|t| t.3.is_some()) || self.local_storage_usage.is_some() { tr("无法读取", "Unavailable").into() }
            else { tr("正在统计…", "Measuring…").into() }
        });
        let colors = [color::warning_foreground(), chip::colors(0).1, color::muted_foreground()];
        let bar = div().mx(px(mobile::ROW_PX)).mb(px(14.)).h(px(6.)).rounded_full().overflow_hidden().bg(color::muted()).flex()
            .children(usage.zip(total.filter(|n| *n > 0)).into_iter().flat_map(|(sizes, total)| {
                sizes.iter().zip(colors).map(move |(&size, tone)| div().h_full().w(relative(size as f32 / total as f32)).bg(tone))
            }));
        let mut rows: Vec<AnyElement> = vec![
            div().w_full().flex().flex_col()
                .child(ListRow::new("storage-total").passive().title(tr("存储用量", "Storage Usage")).detail(total_label))
                .child(bar)
                .into_any_element(),
        ];
        let labels = [tr("笔记与应用", "Notes & App Data"), tr("附件与文件", "Attachments & Files"), tr("废纸篓", "Trash")];
        for (i, lbl) in labels.into_iter().enumerate() {
            let val = usage.map(|sizes| crate::docinfo::format_size(sizes[i])).unwrap_or_else(|| "—".into());
            rows.push(ListRow::new(("storage-item", i)).passive()
                .leading(div().size(px(8.)).rounded_full().bg(colors[i]))
                .title(lbl).detail(val).into_any_element());
        }
        let _ = cx;
        phone_group_mixed("mobile-storage", Some(tr("存储", "Storage")), None, rows)
    }

    /// Mobile quick notes group inside `phone_group_mixed`.
    fn quick_notes_phone(&self, cx: &mut Context<Self>) -> Div {
        let mut rows: Vec<AnyElement> = vec![];
        let open: Vec<(String, String)> = self.store.top_folders().into_iter().filter(|r| r.3.is_none()).map(|r| (r.0, r.1)).collect();
        if open.len() > 1 {
            let at = self.store.quick_note_folder().and_then(|k| open.iter().position(|r| r.0 == k)).unwrap_or(0);
            let keys: Vec<String> = open.iter().map(|r| r.0.clone()).collect();
            let labels: Vec<SharedString> = open.into_iter().map(|r| r.1.into()).collect();
            let current = labels.get(at).cloned().unwrap_or_default();
            let on = std::rc::Rc::new(move |w: &mut Workspace, i: usize, cx: &mut Context<Workspace>| { let k = keys[i].clone(); w.set_pref(|p| p.quick_note_folder = k, cx) });
            rows.push(self.phone_value_row("quick-note-folder", tr("快速笔记保存到", "Quick notes go to"), None, current, move |w, _, _, cx| {
                w.lang_menu = None; w.theme_menu = None;
                w.pref_menu = Some(PrefMenu { id: "quick-note-folder".into(), labels: labels.clone(), selected: at, focused: at, on: on.clone() });
                cx.notify();
            }, cx).ends(true, false).into_any_element());
        }
        let field = |id: &'static str, f: &Entity<TextField>| Field::new(id).sized(FieldSize::Sm).w_full().child(div().flex_1().min_w_0().child(f.clone()));
        let drop_empty = prefs().quick_note_drop_empty;
        rows.push(phone_field_row(tr("子文件夹", "Subfolder"), field("quick-note-path", &self.quick_path_field)));
        rows.push(phone_field_row(tr("名称格式", "Name format"), field("quick-note-name", &self.quick_name_field)));
        rows.push(self.phone_switch_row("pref-quick-drop-empty", tr("关闭时删除空白笔记", "Remove empty notes on close"), None, drop_empty,
            |w, _, _, cx| w.set_pref(|p| p.quick_note_drop_empty = !p.quick_note_drop_empty, cx), cx).ends(false, true).into_any_element());
        phone_group_mixed("group-quick-notes", Some(tr("快速笔记", "Quick notes")),
            Some(tr("子文件夹用 / 分隔，支持 YYYY、MM、DD、HH、mm、ss 日期代码；空白快速笔记关闭后移到回收站。",
                "Separate subfolders with /; supports YYYY, MM, DD, HH, mm, ss date codes. Empty quick notes move to Trash on close.")),
            rows)
    }

    #[cfg_attr(mobile, allow(dead_code))]
    pub(crate) fn local_workspace_group(&self, cx: &mut Context<Self>) -> Div {
        use crate::design::{chip, color, geo};
        let top = self.store.top_folders().into_iter().next();
        let path = top.as_ref().map(|(_, _, root, _)| {
            dirs::home_dir().and_then(|home| root.strip_prefix(home).ok().map(|p| format!("~/{}", p.display())))
                .unwrap_or_else(|| root.display().to_string())
        });
        let usage = self.local_storage_usage.as_ref().and_then(|r| r.as_ref().ok());
        let total = usage.map(|n| n.iter().sum::<u64>());
        let total_label = total.map(crate::docinfo::format_size).unwrap_or_else(|| {
            if top.as_ref().is_none_or(|t| t.3.is_some()) || self.local_storage_usage.is_some() { tr("无法读取", "Unavailable").into() }
            else { tr("正在统计…", "Measuring…").into() }
        });
        let colors = [color::warning_foreground(), chip::colors(0).1, color::muted_foreground()];
        let mut rows = vec![div().flex().flex_col()
            .child(row(tr("存储用量", "Storage Usage"), desc(tr("当前笔记库", "Current library")), total_label))
            .child(div().mx(px(geo().item_px)).mb(px(geo().item_py)).h(px(6.)).rounded_full().overflow_hidden().bg(color::muted()).flex()
                .children(usage.zip(total.filter(|n| *n > 0)).into_iter().flat_map(|(sizes, total)| sizes.iter().zip(colors).map(move |(&size, tone)| div().h_full().w(relative(size as f32 / total as f32)).bg(tone)))))
            .into_any_element()];
        let labels = [tr("笔记与应用", "Notes & App Data"), tr("附件与文件", "Attachments & Files"), tr("废纸篓", "Trash")];
        rows.extend(labels.into_iter().enumerate().map(|(i, label)| {
            let value = usage.map(|sizes| crate::docinfo::format_size(sizes[i])).unwrap_or_else(|| "—".into());
            div().relative().child(row(label, None, value).pl(px(14.)))
                .child(div().absolute().left(px(geo().item_px)).top_0().bottom_0().flex().items_center()
                    .child(div().size(px(7.)).rounded_full().bg(colors[i]))).into_any_element()
        }));
        let change = button("workspace-change", tr("更改", "Change")).relative().children(crate::devtools::anchor_probe("workspace-change"))
            .on_click(cx.listener(|w, _, window, cx| w.open_folder_dialog(window, cx)));
        let actions = div().flex().flex_wrap().justify_end().gap(px(8.)).child(change)
            .when_some(top.filter(|t| t.3.is_none()).map(|t| t.2), |d, root| d.child(button("workspace-unused", tr("检查未使用资源", "Check for Unused Assets"))
                .relative().children(crate::devtools::anchor_probe("workspace-unused"))
                .on_click(cx.listener(move |w, _, _, cx| w.check_unused(root.clone(), cx)))));
        rows.push(row(tr("笔记位置", "Library Location"), Some(path.unwrap_or_else(|| tr("尚未打开笔记文件夹", "No note library is open").into()).into()), actions).into_any_element());
        div().w_full().flex().flex_col().gap(px(28.))
            .child(settings_heading(tr("存储", "Storage"), false))
            .child(group("local-workspace", None, rows))
    }

    /// #237: the files in `root`'s asset folder no document (the Trash included) mentions; any, and
    /// a confirm offers to move them out.
    pub(crate) fn check_unused(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let (live, outside) = self.sweep_inputs(cx);
        cx.spawn(async move |this, cx| {
            let at = root.clone();
            let sweep = cx.background_executor().spawn(async move { crate::store::Store::unused_assets_at(at, live, outside) }).await;
            let _ = this.update(cx, |w, cx| match sweep {
                Ok(files) if files.is_empty() => w.show_toast_kind(ui::ToastKind::Info, crate::settings::text("资源都在使用中"), cx),
                Ok(files) => { w.confirm = Some(crate::app::Confirm::RemoveUnused(root, files)); cx.notify(); }
                Err(e) => w.sweep_failed(&e, cx),
            });
        }).detach();
    }

    /// 通用 › 快速笔记: where 新建笔记窗口 and the global shortcut put a note, and how it is named.
    fn quick_notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![];
        // 快速笔记保存到 (2.8): a choice once there is one to make.
        let open: Vec<(String, String)> = self.store.top_folders().into_iter().filter(|r| r.3.is_none()).map(|r| (r.0, r.1)).collect();
        if open.len() > 1 {
            let at = self.store.quick_note_folder().and_then(|k| open.iter().position(|r| r.0 == k)).unwrap_or(0);
            let keys: Vec<String> = open.iter().map(|r| r.0.clone()).collect();
            rows.push(row(tr("快速笔记保存到", "Quick notes go to"), desc(tr("「新建笔记窗口」和全局快捷键记下的笔记放在这个文件夹里。", "Notes from New Note Window and the global shortcut are saved in this folder.")),
                self.select("quick-note-folder", open.into_iter().map(|r| r.1).collect(), at, move |w, i, cx| { let k = keys[i].clone(); w.set_pref(|p| p.quick_note_folder = k, cx) }, cx)).into_any_element());
        }
        let phone = self.settings_phone.get();
        let field = |id: &'static str, f: &Entity<TextField>| Field::new(id).sized(FieldSize::Sm).when(phone, |f| f.w_full()).when(!phone, |f| f.w(px(200.))).child(div().flex_1().min_w_0().child(f.clone()));
        let drop_empty = prefs().quick_note_drop_empty;
        rows.extend([
            wide_row(tr("子文件夹", "Subfolder"), desc(tr("放在快速笔记文件夹里的哪个文件夹，用 / 分隔，没有就新建。也可以用下面的日期代码。", "Where in the quick notes folder they go, separated by /; missing folders are made. The date codes below work here too.")),
                field("quick-note-path", &self.quick_path_field)).into_any_element(),
            wide_row(tr("名称格式", "Name format"), desc(tr("新快速笔记的标题：YYYY 年、MM 月、DD 日、HH 时、mm 分、ss 秒，方括号里的文字原样保留。留空则不命名。", "The title a new quick note gets: YYYY year, MM month, DD day, HH hour, mm minute, ss second; text in [brackets] stays as written. Empty: untitled.")),
                field("quick-note-name", &self.quick_name_field)).into_any_element(),
            row(tr("关闭时删除空白笔记", "Remove empty notes on close"), desc(tr("什么都没写就关掉的快速笔记移到回收站。", "A quick note closed with nothing written in it goes to the Trash.")),
                switch("pref-quick-drop-empty", drop_empty).on_click(cx.listener(|w, _, _, cx| w.set_pref(|p| p.quick_note_drop_empty = !p.quick_note_drop_empty, cx)))).into_any_element(),
        ]);
        rows
    }

    /// 通用 › 版本历史: whether this computer keeps versions of each document (#611), how many, and clearing them.
    fn history_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let on = self.store.keeps_history();
        let mut rows = vec![row(tr("保存本机历史版本", "Keep versions on this computer"),
            desc(tr("每篇文档的旧版本存在文件夹的 .quiet 里。云同步的历史版本另外保存，不受影响。", "Each document's earlier versions are kept in its folder's .quiet. Cloud sync keeps its own history, which this doesn't change.")),
            switch("pref-local-history", on).on_click(cx.listener(move |w, _, window, cx| {
                // Off asks first; on is at once.
                if on { w.confirm = Some(crate::app::Confirm::HistoryOff); cx.notify() } else { w.set_keeps_history(true, window, cx) }
            }))).into_any_element()];
        if on {
            rows.push(row(tr("保留份数", "Versions kept"),
                desc(tr("每篇文档保留的历史版本数（1–30 份）", "Snapshots kept for each document (1–30)")),
                // narrower on iOS, where a phone's row leaves the description little room
                div().flex_none().flex().items_center().gap(px(if cfg!(mobile) { 4. } else { 12. }))
                    .child(button("history-minus", "−").on_click(cx.listener(|w, _, window, cx| w.change_history_limit(-1, window, cx))))
                    .child(div().w(px(if cfg!(mobile) { 28. } else { 40. })).flex().items_center().justify_center().text_size(px(theme::ui_font())).text_color(Theme::text()).child(self.history_limit.to_string()))
                    .child(button("history-plus", "+").on_click(cx.listener(|w, _, window, cx| w.change_history_limit(1, window, cx))))).into_any_element());
        }
        rows.push(row(tr("清除本机历史版本", "Clear versions on this computer"),
            desc(tr("删除已经保存的所有本机版本，包括命名的版本。文档本身和云端历史不变。", "Deletes every version kept on this computer, named ones too. Your documents and the cloud's history stay.")),
            button("history-clear", tr("清除…", "Clear…")).on_click(cx.listener(|w, _, _, cx| {
                let (n, bytes) = w.store.history_usage();
                w.confirm = Some(crate::app::Confirm::ClearLocalHistory(n, bytes));
                cx.notify()
            }))).into_any_element());
        rows
    }

    /// 保存本机历史版本 on or off, in every top-level folder; the history drawers follow.
    pub(crate) fn set_keeps_history(&mut self, on: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.store.set_keeps_history(on) { self.show_toast_kind(crate::editor_ui::ToastKind::Error, &e.to_string(), cx); }
        for handle in cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()) { let _ = handle.update(cx, |_, _, cx| cx.notify()); }
        cx.notify();
    }

    /// 清除本机历史版本, once asked: every open top-level folder's snapshots.
    pub(crate) fn clear_history(&mut self, cx: &mut Context<Self>) {
        match self.store.clear_history() {
            Ok(()) => self.show_toast_kind(crate::editor_ui::ToastKind::Success, tr("已清除本机历史版本", "Cleared the versions on this computer"), cx),
            Err(e) => self.show_toast_kind(crate::editor_ui::ToastKind::Error, &e.to_string(), cx),
        }
        cx.notify();
    }

    fn about_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let phone = self.settings_phone.get();
        if phone {
            use crate::design::mobile::{ListRow, tone};
            let tagline = tr("本地优先的笔记应用，支持轻羽云与自定义 S3 同步。", "Local-first notes with QingYu Cloud and custom S3 sync.");
            let hero = Card::new("about-hero").w_full().p(px(16.)).child(
                div().w_full().flex().items_start().gap(px(14.))
                    .child(img(about_icon()).size(px(56.)).rounded(px(14.)).flex_none())
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                        .child(div().flex().items_baseline().justify_between().gap(px(8.))
                            .child(div().text_size(px(20.)).line_height(px(25.)).font_weight(FontWeight::SEMIBOLD).text_color(tone::title()).child(app_name()))
                            .child(div().text_size(px(15.)).text_color(tone::caption()).child(env!("CARGO_PKG_VERSION"))))
                        .child(div().text_size(px(14.)).line_height(px(20.)).text_color(tone::caption()).child(crate::ui::ui_para(tagline)))));
            let links = phone_group("about-links", None, None, vec![
                ListRow::new("import-guide").title(tr("导入最新的开始指南", "Import the latest guide")).chevron()
                    .on_click(cx.listener(|w, _, window, cx| w.import_guides(window, cx))),
                ListRow::new("open-repo").title(tr("项目主页", "Project page")).chevron()
                    .on_click(|_, _, cx| { crate::editor::open_link(cx, REPO); }),
            ]);
            return div().w_full().flex().flex_col().gap(px(20.)).child(hero).child(links).into_any_element();
        }
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap)).child(div().w_full().pt(px(24.)).flex().flex_col().items_center().gap(px(10.))
            .child(img(about_icon()).size(px(88.)))
            .child(div().text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).child(app_name()))
            .child(div().text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 5.)).text_color(Theme::text_caption()).child(format!("{} {}", tr("版本", "Version"), env!("CARGO_PKG_VERSION"))))
            .child(div().text_size(px(theme::ui_font())).line_height(px(theme::ui_font() + 7.)).text_color(Theme::text_caption()).child(if cfg!(target_os = "macos") { tr("本地优先的笔记应用：无需账号，文档就是你电脑上的文件。", "Local-first notes: no account, your documents are files on your Mac.") }
                // a phone signs in to sync: no "no account" there
                else if cfg!(mobile) { tr("本地优先的笔记应用：文档就是你设备上的文件。", "Local-first notes: your documents are files on your device.") }
                else { tr("本地优先的笔记应用：无需账号，文档就是你电脑上的文件。", "Local-first notes: no account, your documents are files on your computer.") })))
            // the web is always the latest build; mobile updates through its store
            .when(!cfg!(any(target_family = "wasm", mobile)), |d| d.child(group("group-update", None, vec![update_row(cx).into_any_element()])))
            // The guides of this version beside the ones there are (a first launch's, maybe older).
            .child(group("group-guide", None, vec![wide_row(tr("开始指南", "Getting started"), desc(tr("把这个版本的开始指南放进一个新文件夹，已有的指南和文档不变。", "Puts this version’s guide in a new folder; your existing guides and documents stay as they are.")),
                button("import-guide", tr("导入最新的开始指南", "Import the latest guide")).when(phone, |b| b.w_full()).on_click(cx.listener(|w, _, window, cx| w.import_guides(window, cx)))).into_any_element()]))
            .child(group("group-repo", None, vec![row(tr("项目主页", "Project page"), Some(REPO.trim_start_matches("https://").into()),
                button("open-repo", tr("打开", "Open")).on_click(|_, _, cx| { crate::editor::open_link(cx, REPO); })).into_any_element()]))
            .into_any_element()
    }
}

/// 关于 › 项目主页: the source repository, opened in the 打开链接 browser.
const REPO: &str = "https://github.com/s1dashu/quiet-md";

/// The header's update button, only once a new version has downloaded and
/// verified in the background (update.rs): a small green disc with a white
/// arrow, the size of the header's icon buttons, and one click restarts into
/// it. Over the sidebar, beside its buttons; with the sidebar hidden, by the
/// button that shows it again. While the helper waits for Quiet to quit, the
/// arrow turns into a spinner. The download itself stays out of sight.
pub(crate) fn update_pill(cx: &mut Context<Workspace>) -> Option<AnyElement> {
    use crate::design::{color, Spinner};
    use crate::update::State;
    // iOS and Android update through their stores
    if cfg!(mobile) { return None }
    let state = crate::update::state(cx);
    let tip = match &state {
        State::Ready(m, _) => crate::localized_format!("重启以升级到 {}", "Restart to update to {}", m.version),
        State::Installing(m) => crate::localized_format!("轻羽退出后安装 {}", "{} installs when QingYu quits", m.version),
        _ => return None,
    };
    let busy = matches!(state, State::Installing(_));
    let disc = div().size(px(20.)).flex_none().rounded_full().flex().items_center().justify_center().bg(color::success())
        .when(busy, |d| d.opacity(0.6).child(Spinner::new(14.).color(color::success_foreground()).id("update-busy")))
        .when(!busy, |d| d.child(crate::ui::icon("update-arrow", 12., color::success_foreground())));
    Some(div().id("update-pill").no_drag().size(px(crate::app::HEADER_ACTIONS_H)).flex_none().flex().items_center().justify_center()
        .when(!busy, |d| d.cursor_control().hover(|s| s.opacity(0.9)))
        .child(disc)
        .children(crate::devtools::anchor_probe("update-pill"))
        .tip(&tip, None)
        .on_click(move |_, _, cx| if let State::Ready(..) = &state { crate::update::install(cx) })
        .into_any_element())
}

/// 软件更新: where the updater stands and the one next step.
fn update_row(cx: &mut Context<Workspace>) -> Div {
    use crate::update::State;
    let state = crate::update::state(cx);
    let (title, detail): (SharedString, Option<SharedString>) = match &state {
        State::Idle => (tr("软件更新", "Software update").into(), None),
        State::Unsupported => (tr("软件更新", "Software update").into(), desc(tr("这个版本不能自动更新，请从网站下载新版本。", "This copy cannot update itself. Download new versions from the website."))),
        State::Checking => (tr("正在检查更新…", "Checking for updates…").into(), None),
        State::Current => (tr("已是最新版本", "QingYu is up to date").into(), None),
        State::Available(m) => (crate::localized_format!("新版本 {} 可用", "Version {} is available", m.version).into(), None),
        State::Downloading(m) => (crate::localized_format!("正在下载 {}… {:.0}%", "Downloading {}… {:.0}%", m.version, crate::update::progress(m) * 100.).into(), None),
        State::Ready(m, _) => (crate::localized_format!("{} 已准备好", "{} is ready to install", m.version).into(), desc(tr("重启后完成更新，打开的文档会先保存。", "QingYu restarts to finish; open documents are saved first."))),
        State::Installing(m) => (crate::localized_format!("{} 将在退出后安装", "{} installs when QingYu quits", m.version).into(), None),
        State::Failed(e) => (tr("更新失败", "Update failed").into(), Some(e.clone().into())),
    };
    let control = match &state {
        State::Checking | State::Downloading(_) | State::Installing(_) => None,
        State::Available(_) => Some(button("update-download", tr("下载更新", "Download")).on_click(|_, _, cx| crate::update::download(cx))),
        State::Ready(..) => Some(button("update-install", tr("重启以更新", "Restart to Update")).on_click(|_, _, cx| crate::update::install(cx))),
        _ => Some(button("update-check", tr("检查更新", "Check Now")).on_click(|_, _, cx| crate::update::check(true, cx))),
    };
    row(title, detail, div().children(control))
}

/// The app icon resampled once to 176px, its size at 88pt on a 2x screen.
/// GPUI samples images bilinearly without mipmaps, so the 1024px file shrunk
/// 5.8× on the GPU skips most of its pixels and the edges come out jagged.
/// On a 1x screen the 2:1 step is still an exact box filter.
pub(crate) fn about_icon() -> ImageSource {
    const PATH: &str = "branding/app-icon.png";
    static ICON: LazyLock<Option<Arc<RenderImage>>> = LazyLock::new(|| {
        let bytes = crate::assets::get(PATH)?;
        let mut buf = image::imageops::resize(&image::load_from_memory(bytes).ok()?.into_rgba8(), 176, 176, image::imageops::FilterType::Lanczos3);
        for px in buf.pixels_mut() {
            px.0.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
    });
    match &*ICON { Some(icon) => icon.clone().into(), None => PATH.into() }
}

pub fn label(text: impl AsRef<str>) -> String { translate(text.as_ref(), lang()).to_string() }

pub fn text(text: &str) -> &str { translate(text, lang()) }

/// `localize` for any language: its own string, else the English one.
pub(crate) fn translate(text: &str, lang: Lang) -> &str {
    match lang { Lang::Zh | Lang::En => localize(text, lang == Lang::En), l => crate::l10n::get(l, text).unwrap_or_else(|| localize(text, true)) }
}

pub(crate) fn localize(text: &str, english: bool) -> &str {
    if !english { return text; }
    match text {
        "我的文档" => "My documents",
        "置顶" => "Pinned",
        "收藏" => "Favorites",
        "设置" => "Settings",
        "新建" => "New",
        "新建文档" => "New document",
        "搜索" => "Search",
        "搜索文档…" => "Search documents…",
        "搜索文档..." => "Search documents...",
        "最近访问" => "Recently visited",
        "最近访问时间" => "Last visited",
        "最近修改时间" => "Last modified",
        "创建时间" => "Date created",
        "修改时间" => "Date modified",
        "文档名称" => "Document name",
        "名称" => "Name",
        "回收站" => "Trash",
        "存储管理" => "Storage",
        "更多" => "More",
        "返回" => "Back",
        "取消" => "Cancel",
        "确定" => "OK",
        "删除" => "Delete",
        "移到回收站" => "Move to trash",
        "恢复" => "Restore",
        "清空回收站" => "Empty trash",
        "永久删除" => "Delete permanently",
        "彻底删除" => "Delete permanently",
        "重命名" => "Rename",
        "创建副本" => "Duplicate",
        "复制" => "Copy",
        "粘贴" => "Paste",
        "剪切" => "Cut",
        "全选" => "Select all",
        "导入" => "Import",
        "导出" => "Export",
        "下载" => "Download",
        "移动到" => "Move to",
        "取消置顶" => "Unpin",
        "文档信息" => "Document information",
        "快捷键" => "Keyboard shortcuts",
        "最近浏览" => "Recently viewed",
        "所有文档" => "All documents",
        "按名称" => "By name",
        "上次浏览" => "Last viewed",
        "创建" => "Created",
        "修改" => "Modified",
        "访问" => "Visited",
        "文档标题" => "Document title",
        "暂无文档" => "No documents yet",
        "没有找到相关文档" => "No documents found",
        "左对齐" => "Align left",
        "居中对齐" => "Align center",
        "右对齐" => "Align right",
        "两端对齐" => "Justify",
        "正文" => "Text",
        "一级标题" => "Heading 1",
        "二级标题" => "Heading 2",
        "三级标题" => "Heading 3",
        "四级标题" => "Heading 4",
        "五级标题" => "Heading 5",
        "六级标题" => "Heading 6",
        "加粗" => "Bold",
        "斜体" => "Italic",
        "下划线" => "Underline",
        "删除线" => "Strikethrough",
        "行内代码" => "Inline code",
        "链接" => "Link",
        "代码块" => "Code block",
        "无序列表" => "Bulleted list",
        "有序列表" => "Numbered list",
        "任务" => "Task",
        "待办事项" => "To-do list",
        "引用" => "Quote",
        "分割线" => "Divider",
        "高亮块" => "Callout",
        "图片" => "Image",
        "表格" => "Table",
        "分栏" => "Columns",
        "基础" => "Basic",
        "常用" => "Common",
        "更多类型" => "More blocks",
        "文字颜色" => "Text color",
        "背景颜色" => "Background color",
        "边框颜色" => "Border color",
        "添加图标" => "Add icon",
        "添加封面" => "Add cover",
        "添加属性" => "Add property",
        "属性" => "Properties",
        "属性名称" => "Property name",
        "属性类型" => "Property type",
        "删除属性" => "Remove property",
        "在源码中编辑" => "Edit in source",
        "源码" => "Source",
        "日期和时间" => "Date & time",
        "列表" => "List",
        "添加…" => "Add…",
        "完成" => "Done",
        "编辑封面" => "Edit cover",
        "移除封面" => "Remove cover",
        "自动换行" => "Wrap lines",
        "取消换行" => "Unwrap lines",
        "文档库内搜索" => "Search documents",
        "网页搜索" => "Search the web",
        "展开" => "Expand",
        "收起" => "Collapse",
        "选择语言" => "Choose language",
        "视频或文件" => "Video or file",
        "清除格式" => "Clear formatting",
        "转换为" => "Turn into",
        "向上插入" => "Insert above",
        "向下插入" => "Insert below",
        "保存" => "Save",
        "关闭" => "Close",
        "缩进和对齐" => "Indent and align",
        "缩进" => "Indent",
        "颜色" => "Color",
        "在下方添加" => "Add below",
        "分隔线" => "Divider",
        "团队协作" => "Collaboration",
        "小应用" => "Widgets",
        "按钮" => "Button",
        "子页面列表" => "Child pages",
        "日期提醒" => "Date reminder",
        "倒计时" => "Countdown",
        "公式" => "Equation",
        "Craft for macOS 的文档样式：SF Pro 15 / 22，虚点分隔线，蓝色强调。" => "Craft-style typography: SF Pro 15 / 22, dotted dividers and blue accents.",
        "飞书文档的正文样式：16 / 26，标题 Medium，蓝色链接。" => "Feishu-style typography: 16 / 26 body text, medium headings and blue links.",
        "Notion 的默认浅色页面：暖灰正文、紧凑的块、灰底红字的行内代码、深色引用竖线。" => "Warm gray text, compact blocks, red inline code and dark quote borders.",
        "Obsidian 默认主题的浅色模式：紫色强调、浅灰列表符号、更大的标题与段落间距。" => "Purple accents, subtle list markers and generous heading and paragraph spacing.",
        "阅读模式切回编辑" => "Switch from reading to editing",
        "复制 / 剪切 / 粘贴" => "Copy / Cut / Paste",
        "逐字扩选" => "Extend selection by character",
        "逐行扩选" => "Extend selection by line",
        "选到行首 / 行尾" => "Select to start / end of line",
        "选到文档开头 / 结尾" => "Select to start / end of document",
        "# 空格" => "# Space",
        "## 空格" => "## Space",
        "### 空格" => "### Space",
        "1. 空格" => "1. Space",
        "- 空格 或 * 空格" => "- Space or * Space",
        "任务列表" => "To-do list",
        "[] 空格" => "[] Space",
        "增加缩进" => "Increase indent",
        "减少缩进" => "Decrease indent",
        "全文首行缩进" => "Indent all paragraphs",
        "> 空格" => "> Space",
        "代码" => "Code",
        "`代码`" => "`code`",
        "``` 空格 或 ``` 代码语言 空格" => "``` Space or ``` language Space",
        "**文字** 空格" => "**text** Space",
        "*文字* 空格" => "*text* Space",
        "~文字~ 空格" => "~text~ Space",
        "~~文字~~ 空格" => "~~text~~ Space",
        "$$文字$$" => "$$text$$",
        "转为公式" => "Convert to equation",
        "只有同一段里的文字能转为公式" => "Only text within one paragraph can become an equation",
        "单元格里没有能转为公式的文字" => "No text in these cells can become an equation",
        "--- 或 ***" => "--- or ***",
        "阅读模式" => "Reading mode",
        "已切换为阅读模式" => "Switched to reading mode",
        "已切换为编辑模式" => "Switched to editing mode",
        "编辑" => "Edit",
        "可编辑文档" => "Edit this document",
        "阅读" => "Read",
        "仅查看或评论文档" => "View this document",
        "键盘快捷键" => "Keyboard shortcuts",
        "Markdown 是一种快速输入带格式文本的方式，让你书写文档时行云流水，一气呵成，例如输入#空格，即可输入一级标题。" => "Markdown lets you format text as you type. For example, type # followed by Space to create a heading.",
        "页宽设置" => "Page width",
        "查找和替换" => "Find and replace",
        "从“置顶”移除" => "Unpin",
        "添加到“置顶”" => "Pin",
        "下载为" => "Download as",
        "打印" => "Print",
        "显示引用列表" => "Show references",
        "复制为 Markdown" => "Copy as Markdown",
        "粘贴为纯文本" => "Paste as plain text",
        "插入链接" => "Insert link",
        "插入" => "Insert",
        "对齐" => "Align",
        "上移块" => "Move block up",
        "下移块" => "Move block down",
        "复制文件地址" => "Copy file path",
        "已复制文件地址" => "File path copied",
        "已复制图片" => "Image copied",
        "已复制为 Markdown" => "Copied as Markdown",
        "为当前窗口选择合适页宽" => "Choose a page width for this window",
        "默认" => "Default",
        "标准" => "Standard",
        "较宽" => "Wide",
        "全宽" => "Full width",
        "几秒前" => "a few seconds ago",
        "今天" => "Today",
        "昨天" => "Yesterday",
        "前天" => "Two days ago",
        "天" => "d",
        "时" => "h",
        "分" => "min",
        "秒" => "s",
        "无效公式" => "Invalid equation",
        "目录下暂无子页面" => "No child pages yet",
        "切换为宫格视图" => "Switch to grid view",
        "切换为列表视图" => "Switch to list view",
        "当前列表暂无内容" => "Nothing here yet",
        "标题" => "Title",
        "类型" => "Kind",
        "空白文档" => "Untitled",
        "退出" => "Exit",
        "退出批量操作" => "Exit selection mode",
        "点击展开" => "Click to expand",
        "点击折叠" => "Click to collapse",
        "批量操作" => "Select documents",
        "批量管理" => "Manage",
        "无法选中，选择的页面数已到达上限" => "Selection limit reached",
        "在新窗口中打开" => "Open in new window",
        "评论" => "Comment",
        "搜索目标位置" => "Search destinations",
        "移动成功" => "Moved successfully",
        "无搜索结果" => "No results",
        "移动到…" => "Move to…",
        "信息与数据" => "Information and data",
        "概览" => "Overview",
        "最近修改" => "Last modified",
        "文档统计" => "Document statistics",
        "总字数" => "Words",
        "总字符数" => "Characters",
        "大小" => "Size",
        "打印超时，请稍后重试" => "Printing timed out. Please try again.",
        "打印失败，请重试" => "Printing failed. Please try again.",
        "需要 Microsoft Edge WebView2 运行时" => "Requires the Microsoft Edge WebView2 Runtime",
        "没有找到匹配的结果，尝试其他关键词进行搜索" => "No results. Try another search term.",
        "请先关闭正在编辑这些文档的其他窗口，再删除" => "Close other windows editing these documents before deleting them.",
        "删除成功" => "Deleted successfully",
        "资源都在使用中" => "All assets are in use",
        "已添加到“置顶”" => "Pinned",
        "已从“置顶”移除" => "Unpinned",
        "保存失败" => "Save failed",
        "搜索(⌘ + J)" => "Search (⌘ + J)",
        "导出失败，请重试" => "Export failed. Please try again.",
        "正在导出文档" => "Exporting document",
        "文档打印中" => "Printing document",
        "文件格式不支持" => "Unsupported file format",
        "导入失败，请检查文件格式" => "Import failed. Check the file format.",
        "导出 Markdown 设置" => "Export Markdown",
        "内容范围" => "Content",
        "仅文本（不含图片和附件）" => "Text only (no images or attachments)",
        "所有内容" => "All content",
        "即将彻底删除" => "Deleting soon",
        "回收站暂无内容" => "Trash is empty",
        "位置" => "Location",
        "剩余时间" => "Time remaining",
        "恢复成功" => "Restored successfully",
        "已彻底删除" => "Permanently deleted",
        "清空" => "Empty",
        "已清空回收站" => "Trash emptied",
        "清理未使用资源" => "Remove unused assets",
        "移出" => "Move out",
        "确认清空回收站？" => "Empty the Trash?",
        "删除的内容将进入回收站，30 天后自动彻底删除" => "Deleted items will be moved to Trash and permanently deleted after 30 days.",
        "确认恢复？" => "Restore this document?",
        "确认后将恢复至原位置" => "The document will be restored to its original location.",
        "确认彻底删除？" => "Delete permanently?",
        "彻底删除后，该页面及其子页面将无法恢复" => "This page and its child pages cannot be recovered after permanent deletion.",
        "是否隐藏引用列表？" => "Hide references?",
        "选择隐藏后，协作者将无法查看本文的引用列表。如需重新显示，可点击文档右上角的更多按钮“...”，打开“显示引用列表”开关。" => "The reference list will be hidden. To show it again, open the document’s More menu and turn on Show references.",
        "隐藏" => "Hide",
        "是否显示引用列表？" => "Show references?",
        "选择显示后，协作者可再次查看本文的引用列表。" => "The document’s reference list will be visible again.",
        "显示" => "Show",
        "文档保存失败" => "Could not save document",
        "重试" => "Retry",
        "不再提示" => "Do not ask again",
        "放弃修改" => "Discard changes",
        "轻羽 · 快速笔记" => "QingYu · Quick note",
        "没有匹配结果，换个关键词试试吧" => "No results. Try another search term.",
        "本文被以下文档所引用" => "Referenced by these documents",
        "隐藏引用列表" => "Hide references",
        "子文档" => "Subdocuments",
        "反向引用" => "Backlinks",
        "本文引用" => "Links from this document",
        "此文档已被删除" => "This document was deleted",
        "本文暂未被其它文档引用" => "No backlinks yet",
        "本文暂未引用其它文档" => "No linked documents yet",
        "查看更多" => "Show more",
        "表情符号" => "Emoji",
        "动物" => "Animals",
        "食物" => "Food",
        "活动" => "Activities",
        "地点" => "Places",
        "物件" => "Objects",
        "符号" => "Symbols",
        "最近" => "Recent",
        "随机" => "Random",
        "移除" => "Remove",
        "输入“/”快速插入内容" => "Type / to insert content",
        "点击更换图标" => "Click to change icon",
        "请输入标题" => "Enter a title",
        "确认" => "Confirm",
        "文本" => "Text",
        "复制原始网页链接" => "Copy original link",
        "链接已复制到剪贴板" => "Link copied to clipboard",
        "编辑链接" => "Edit link",
        "移除链接" => "Remove link",
        "渐变" => "Gradients",
        "极光" => "Aurora",
        "山峦" => "Mountains",
        "几何" => "Geometry",
        "上传图片" => "Upload image",
        "展示文档信息" => "Show document information",
        "更换图标" => "Change icon",
        "拖拽以调整图片的位置" => "Drag to reposition the image",
        "选择图片" => "Choose image",
        "调整图片位置" => "Reposition image",
        "官方图库" => "Gallery",
        "本地上传" => "Upload",
        "推荐使用尺寸为 2,000 × 400 的图片，显示效果最佳" => "For best results, use a 2,000 × 400 image.",
        "新增分栏" => "Add column",
        "图片格式仅支持 jpeg、jpg、png、gif、webp、bmp" => "Supported image formats: JPEG, JPG, PNG, GIF, WebP and BMP",
        "识别图片宽高失败" => "Could not read image dimensions",
        "上传图片大小不能超过 20 MB" => "Images must be 20 MB or smaller",
        "文件不存在" => "File not found",
        "文件夹不存在" => "Folder not found",
        "这个文件夹在文档库里，它的内容已经在我的文档中" => "This folder is inside the library; its notes are already in My documents",
        "加载失败，" => "Could not load. ",
        "点击重试" => "Retry",
        "图片过小，请放大后重试" => "Image too small. Enlarge it and try again.",
        "保存裁剪" => "Save crop",
        "裁剪" => "Crop",
        "重置图片" => "Reset image",
        "编辑描述" => "Edit caption",
        "添加描述" => "Add caption",
        "上一张" => "Previous image",
        "下一张" => "Next image",
        "缩小" => "Zoom out",
        "放大" => "Zoom in",
        "适应页面" => "Fit to page",
        "原始尺寸" => "Actual size",
        "旋转" => "Rotate",
        "红色" => "Red",
        "橙色" => "Orange",
        "黄色" => "Yellow",
        "绿色" => "Green",
        "蓝色" => "Blue",
        "紫色" => "Purple",
        "灰色" => "Gray",
        "倒计时已结束" => "Countdown finished",
        "设置的倒计时时间必须晚于当前 GMT+8 的时间" => "Choose a time later than the current time in GMT+8.",
        "输入倒计时时长" => "Enter duration",
        "选择具体日期" => "Choose date and time",
        "倒计时结束时显示气泡提醒" => "Show a notification when the countdown ends",
        "倒计时设置" => "Countdown settings",
        "一" => "Mon",
        "二" => "Tue",
        "三" => "Wed",
        "四" => "Thu",
        "五" => "Fri",
        "六" => "Sat",
        "日" => "Sun",
        "周一" => "Mon",
        "周二" => "Tue",
        "周三" => "Wed",
        "周四" => "Thu",
        "周五" => "Fri",
        "周六" => "Sat",
        "周日" => "Sun",
        "事件发生时" => "At time of event",
        "提前 5 分钟" => "5 minutes before",
        "提前 15 分钟" => "15 minutes before",
        "提前 30 分钟" => "30 minutes before",
        "提前 1 小时" => "1 hour before",
        "提前 2 小时" => "2 hours before",
        "提前 1 天" => "1 day before",
        "提前 2 天" => "2 days before",
        "提前 1 周" => "1 week before",
        "当天 (09:00)" => "Same day (09:00)",
        "提前 1 天 (09:00)" => "1 day before (09:00)",
        "提前 2 天 (09:00)" => "2 days before (09:00)",
        "提前 1 周 (09:00)" => "1 week before (09:00)",
        "当天 (18:00)" => "Same day (18:00)",
        "明天" => "Tomorrow",
        "设置时间" => "Set time",
        "提醒" => "Reminder",
        "收起目录" => "Hide table of contents",
        "展开目录" => "Show table of contents",
        "#### 空格" => "#### Space",
        "##### 空格" => "##### Space",
        "列" => "columns",
        "行" => "rows",
        "插入列" => "Insert column",
        "插入行" => "Insert row",
        "添加 LaTeX 公式" => "Add LaTeX equation",
        "上一处" => "Previous match",
        "下一处" => "Next match",
        "查找" => "Find",
        "替换为" => "Replace with",
        "全部替换" => "Replace all",
        "正则表达式" => "Regular expression",
        "正则有误" => "Invalid regex",
        "替换" => "Replace",
        "请输入代码块名称" => "Enter code block name",
        "输入图片描述" => "Enter image caption",
        "新编号为" => "Start at",
        "继续之前的编号" => "Continue numbering",
        "开始新列表" => "Start new list",
        "修改编号值" => "Change list number",
        "未能找到相关结果" => "No results found",
        "插入支持富文本的表格" => "Insert a rich text table",
        "选择栏数" => "Choose number of columns",
        "字体颜色" => "Text color",
        "恢复默认" => "Reset to default",
        "填充颜色" => "Fill color",
        "按 ESC 完成输入" => "Press Esc to finish",
        "无匹配结果" => "No matches",
        "粗体" => "Bold",
        "**文本** 空格" => "**text** Space",
        "~~文本~~ 空格" => "~~text~~ Space",
        "*文本* 空格" => "*text* Space",
        "~文本~ 空格" => "~text~ Space",
        "拆分单元格" => "Split cells",
        "合并单元格" => "Merge cells",
        "单元格背景颜色" => "Cell background",
        "删除列" => "Delete columns",
        "删除行" => "Delete rows",
        "上方插入行" => "Insert row above",
        "下方插入行" => "Insert row below",
        "左侧插入列" => "Insert column left",
        "右侧插入列" => "Insert column right",
        "清空内容" => "Clear contents",
        "删除表格" => "Delete table",
        "顶部对齐" => "Align top",
        "垂直居中" => "Align middle",
        "底部对齐" => "Align bottom",
        "标题行" => "Header row",
        "标题列" => "Header column",
        "均分列宽" => "Distribute columns evenly",
        "粘贴或输入链接" => "Paste or enter a link",
        "输入文本" => "Enter text",
        "在文档内查找" => "Find in document",
        "请输入文字" => "Enter text",
        "编号" => "Number",
        "请输入公式" => "Enter an equation",
        "插入图片" => "Insert image",
        "请输入按钮" => "Enter button text",
        "请输入链接地址" => "Enter link URL",
        "按钮不能为空" => "Button text is required",
        "按钮文字不能超过 200 个字" => "Button text must be 200 characters or fewer",
        "超链接不合法，请重新输入" => "Invalid link. Please enter a valid URL.",
        "当前位置暂不支持该功能" => "This action is not available here.",
        "按钮文字" => "Button text",
        "按钮颜色" => "Button color",
        "执行操作" => "Action",
        "超链接地址" => "Link URL",
        "选择按钮类型" => "Choose button type",
        "无法播放" => "Cannot play",
        "暂停" => "Pause",
        "播放" => "Play",
        "取消静音" => "Unmute",
        "静音" => "Mute",
        "预览" => "Preview",
        "全屏" => "Full screen",
        "文本视图" => "Text view",
        "卡片视图" => "Card view",
        "预览视图" => "Preview view",
        "插入视频或文件" => "Insert video or file",
        "文件读取失败" => "Could not read file",
        "未命名文档" => "Untitled",
        "画板" => "Board",
        // 数据库
        "查看" => "Open",
        "退出全屏" => "Exit full screen",
        "上周" => "Last week",
        "上月" => "Last month",
        "下周" => "Next week",
        "下月" => "Next month",
        "不为空" => "Is not empty",
        "不包含" => "Does not contain",
        "不展示" => "None",
        "不等于" => "Is not",
        "业务" => "Business",
        "中等" => "Medium",
        "为空" => "Is empty",
        "人员" => "Person",
        "人民币" => "Chinese yuan",
        "任一" => "any",
        "位" => "places",
        "低" => "Short",
        "俄罗斯卢布" => "Russian ruble",
        "修改字段/列" => "Edit field",
        "倒序" => "Descending",
        "允许关联多条记录" => "Allow linking to multiple records",
        "全部展开" => "Expand all",
        "全部折叠" => "Collapse all",
        "全部显示" => "Show all",
        "全部隐藏" => "Hide all",
        "公式内容" => "Formula",
        "公式有效" => "Formula is valid",
        "关联" => "Link",
        "关联到" => "Link to",
        "关联字段" => "Link field",
        "关联的数据库" => "Linked database",
        "具体日期" => "Exact date",
        "冻结至此字段/列" => "Freeze up to this field",
        "函数" => "Functions",
        "分组" => "Group",
        "创建于" => "Created",
        "删除字段/列" => "Delete field",
        "主字段作为记录标题保留" => "Kept as each record’s title",
        "撤销可以恢复。" => "Undo brings it back.",
        "删除数据库" => "Delete database",
        "删除视图" => "Delete view",
        "删除记录" => "Delete record",
        "删除选项" => "Delete option",
        "加拿大元" => "Canadian dollar",
        "包含" => "Contains",
        "千分位" => "Thousands separator",
        "千分位（小数点）" => "Thousands separator (decimal)",
        "单选" => "Single select",
        "印度卢比" => "Indian rupee",
        "原样引用" => "Original values",
        "去重" => "Unique values",
        "双向关联" => "Two-way link",
        "取消冻结" => "Unfreeze",
        "取消选择" => "Deselect",
        "合并文本" => "Join text",
        "向上插入 1 行" => "Insert row above",
        "向下插入 1 行" => "Insert row below",
        "向右插入字段/列" => "Insert field right",
        "向左插入字段/列" => "Insert field left",
        "唯一值" => "Unique",
        "地理位置" => "Location",
        "填色" => "Color",
        "复制为 Markdown 表格" => "Copy as Markdown table",
        "复制字段/列" => "Duplicate field",
        "复制视图" => "Duplicate view",
        "复选框" => "Checkbox",
        "多维表格" => "Base",
        "多选" => "Multiple select",
        "大于" => "Greater than",
        "大于或等于" => "Greater than or equal",
        "字段与函数" => "Fields and functions",
        "字段引用" => "Field references",
        "字段格式" => "Format",
        "字段类型" => "Field type",
        "字段配置" => "Fields",
        "导入 CSV 为新数据库" => "Import CSV as new database",
        "导出为 CSV" => "Export as CSV",
        "小于" => "Less than",
        "小于或等于" => "Less than or equal",
        "小数位数" => "Decimal places",
        "已勾选" => "Checked",
        "已填写" => "Filled",
        "已填写占比" => "Percent filled",
        "巴西雷亚尔" => "Brazilian real",
        "常规" => "General",
        "平均值" => "Average",
        "成员" => "Members",
        "所有" => "all",
        "按 A 到 Z 排序" => "Sort A to Z",
        "按 Z 到 A 排序" => "Sort Z to A",
        "按此字段分组" => "Group by this field",
        "按此字段筛选" => "Filter by this field",
        "排序" => "Sort",
        "搜索记录" => "Search records",
        "数字" => "Number",
        "数字格式" => "Number format",
        "数据库" => "Database",
        "整数" => "Integer",
        "新增字段" => "Add field",
        "新增记录" => "Add record",
        "新建数据库" => "New database",
        "新建视图" => "New view",
        "新建选项" => "Create option",
        "新记录默认填入创建日期" => "Default to the creation date",
        "无法读取数据库" => "Could not read the database",
        "无法读取文件夹" => "Could not read the folder",
        "无结果" => "No results",
        "日历" => "Calendar",
        "日历视图" => "Calendar view",
        "日期格式" => "Date format",
        "早于" => "Is before",
        "显示时间" => "Include time",
        "晚于" => "Is after",
        "最后更新于" => "Last modified",
        "最后更新时间" => "Last modified time",
        "最大值" => "Max",
        "最大分值" => "Maximum",
        "最小值" => "Min",
        "最早" => "Earliest",
        "最晚" => "Latest",
        "未分类" => "Uncategorized",
        "未勾选" => "Unchecked",
        "未命名数据库" => "Untitled database",
        "未命名记录" => "Untitled record",
        "未填写" => "Empty",
        "未填写占比" => "Percent empty",
        "未来 30 天内" => "Next 30 days",
        "未来 7 天内" => "Next 7 days",
        "本周" => "This week",
        "本月" => "This month",
        "条码" => "Barcode",
        "查找引用" => "Lookup",
        "查找或创建选项" => "Find or create an option",
        "查看详情" => "Open record",
        "打开链接" => "Open link",
        "⌘ + 点击" => "⌘ + click",
        "一起删除" => "Delete both",
        "保留笔记" => "Keep the notes",
        "找不到笔记" => "Note not found",
        "指向已有笔记" => "Point to an existing note",
        "搜索笔记" => "Search notes",
        "整页打开" => "Open as a page",
        "新建笔记" => "New note",
        "没有笔记" => "No notes",
        "独立的数据库才能加笔记列" => "Only a database of its own can have a note column",
        "空笔记" => "Empty",
        "笔记" => "Note",
        "欧元" => "Euro",
        "求和" => "Sum",
        "没有符合筛选条件的记录" => "No records match the filter",
        "没有记录" => "No records",
        "没有选项" => "No options",
        "添加人员" => "Add person",
        "添加成员" => "Add member",
        "添加条件" => "Add condition",
        "添加记录" => "Add record",
        "添加选项" => "Add option",
        "添加附件" => "Add attachment",
        "港元" => "Hong Kong dollar",
        "澳大利亚元" => "Australian dollar",
        "瑞士法郎" => "Swiss franc",
        "甘特图" => "Gantt",
        "甘特视图" => "Gantt view",
        "电话号码" => "Phone",
        "百分比" => "Percent",
        "百分比（小数点）" => "Percent (decimal)",
        "看板" => "Kanban",
        "看板视图" => "Kanban view",
        "看板需要按单选字段分组，请先添加一个单选字段" => "A kanban is grouped by a single select field: add one first",
        "空" => "Empty",
        "等于" => "Is",
        "筛选" => "Filter",
        "统计" => "Summary",
        "编号前缀" => "Prefix",
        "编号前缀，例如 NO." => "Prefix, e.g. NO.",
        "美元" => "US dollar",
        "自动编号" => "Auto number",
        "英镑" => "Pound sterling",
        "行高" => "Row height",
        "表单" => "Form",
        "表单视图" => "Form view",
        "表格视图" => "Grid view",
        "要引用的字段" => "Field to look up",
        "计数" => "Count",
        "计数（非空）" => "Count (non-empty)",
        "计算方式" => "Calculation",
        "记录总数" => "Count",
        "设置分组条件" => "Group by",
        "设置填色条件" => "Color rows",
        "设置排序条件" => "Sort by",
        "设置筛选条件" => "Filter",
        "设置行高" => "Row height",
        "评分" => "Rating",
        "请先添加关联字段" => "Add a link field first",
        "已删除的数据库" => "Deleted database",
        "是" => "Yes",
        "否" => "No",
        "已删除的字段" => "Deleted field",
        "这个字段来自有多张表的旧文件：它照常显示，设置不能再修改。" => "This field comes from an older file with several tables. It still shows its values, but its settings can no longer be changed.",
        "请输入" => "Enter",
        "请输入字段标题" => "Field name",
        "请输入选项" => "Option name",
        "请输入默认值" => "Default value",
        "请选择人员" => "Choose people",
        "请选择关联字段" => "Choose a link field",
        "请选择关联字段和要引用的字段" => "Choose a link field and the field to look up",
        "请选择日期" => "Choose a date",
        "请选择要引用的字段" => "Choose the field to look up",
        "请选择记录" => "Choose records",
        "请选择选项" => "Choose options",
        "货币" => "Currency",
        "超链接" => "URL",
        "超高" => "Extra tall",
        "适应内容" => "Fit to content",
        "输入名字后回车添加" => "Type a name and press Enter",
        "输入名称后回车新建选项" => "Type a name and press Enter to create an option",
        "过去 30 天内" => "Past 30 days",
        "过去 7 天内" => "Past 7 days",
        "还没有附件" => "No attachments yet",
        "进度" => "Progress",
        "选择一个单选或人员字段作为看板的分组依据" => "Choose a single select or person field to stack the kanban by",
        "选择字段" => "Choose a field",
        "选择条件" => "Add",
        "选项倒序" => "Options, last first",
        "选项内容" => "Options",
        "选项名称" => "Option name",
        "选项顺序" => "Options, first to last",
        "阿联酋迪拉姆" => "UAE dirham",
        "附件" => "Attachment",
        "隐藏字段/列" => "Hide field",
        "韩元" => "South Korean won",
        "顺序" => "Ascending",
        "高" => "Tall",
        "高级" => "Advanced",
        "默认值" => "Default value",
        "日期" => "Date",
        "添加" => "Add",
        "清除" => "Clear",
        "未命名画板" => "Untitled board",
        "退出画板" => "Exit board",
        "空画板" => "Empty board",
        "双击打开画板" => "Double-click to open the board",
        "重置缩放" => "Reset zoom",
        "缩放到全部内容" => "Zoom to fit all elements",
        "打开超链接" => "Open link",
        "关注文档更新" => "Follow document updates",
        "刚刚" => "just now",
        "文档不存在" => "Document not found",
        "文档文件已不在原处，可能已被移动或删除" => "The document's file is no longer where it was. It may have been moved or deleted.",
        "文档已被另一个实例修改，未覆盖磁盘内容。请另存副本或重新载入磁盘版本" => "Another instance modified this document. The file was not overwritten. Save a copy or reload the version on disk.",
        "这个文档库由更新版本的轻羽创建，请升级后再打开" => "This library was created by a newer version of QingYu. Update the app before opening it.",
        "文档库已升级到新格式，请重新打开轻羽" => "The library was upgraded to a new format. Reopen QingYu.",
        "这个文档库由更新版本的轻羽创建，部分内容可能无法正确显示，请升级后再编辑" => "These documents were created by a newer version of QingYu. Update the app before editing them.",
        _ => text,
    }
}

#[macro_export]
macro_rules! localized_format {
    ($zh:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        // Other languages translate the Chinese template; the values are read back out of the Chinese text.
        $crate::settings::localized($crate::settings::lang(), $zh, || format!($zh $(, $arg)*), || format!($en $(, $arg)*))
    };
}

/// User titles are content, not translation keys.
pub fn display_title(title: &str) -> String { crate::model::display_title(title) }

/// Core diagnostics stay independent of UI language. Only known message templates
/// are translated here; captured paths, document IDs and OS errors are preserved.
pub fn diagnostic(message: &str) -> String {
    let l = lang();
    if l != Lang::Zh && l != Lang::En
        && let Some(s) = crate::l10n::get(l, message).map(str::to_string).or_else(|| crate::l10n::refill_any(l, message)) { return s; }
    diagnostic_for(message, english())
}

fn diagnostic_for(message: &str, english: bool) -> String {
    if !english { return message.to_string(); }
    const TEMPLATES: &[(&str, &str)] = &[
        ("无法读取文档索引：{}", "Could not read document index: {}"),
        ("无法读取回收站索引：{}", "Could not read Trash index: {}"),
        ("文档索引已损坏，已从备份恢复（原文件保留为 {}）", "Document index was damaged and restored from backup (original retained as {})."),
        ("回收站索引已损坏，已从备份恢复（原文件保留为 {}）", "Trash index was damaged and restored from backup (original retained as {})."),
        ("文档索引已损坏且没有可用备份，部分文档的置顶、层级等信息已重置（原文件保留为 {}）", "Document index was damaged with no usable backup. Some pins and document hierarchy were reset (original retained as {})."),
        ("回收站索引已损坏且没有可用备份，部分文档的置顶、层级等信息已重置（原文件保留为 {}）", "Trash index was damaged with no usable backup. Some metadata was reset (original retained as {})."),
        ("回收站已存在同名文档，未覆盖：{}", "A document with this ID already exists in Trash and was not overwritten: {}"),
        ("文档库已存在同名文档，未覆盖：{}", "A document with this ID already exists in Documents and was not overwritten: {}"),
        ("文档已移入回收站，文档索引清理失败：{}", "Document moved to Trash, but the document index could not be cleaned up: {}"),
        ("回收站目录读取不完整：{}", "Could not fully read the Trash directory: {}"),
        ("无法清理过期回收站文档 {}：{}", "Could not remove expired Trash document {}: {}"),
        ("回收站索引保存失败：{}", "Could not save Trash index: {}"),
        ("无效的文档编号", "Invalid document ID"),
        ("回收站中的这项内容指向文档库以外，未恢复", "This Trash item points outside the library and was not restored"),
        ("恢复的文档原是文档库以外的文件，已放进文档库", "The restored document was a file outside the library; it was put in the library"),
        ("上次未完成的格式升级留下的记录无效，没有按它清理（记录保留为 {}）", "The record left by an unfinished format upgrade is invalid and was not used for cleanup (kept as {})"),
        ("{}还在 iCloud 上没有下载，这次没有读取", "{} is still only in iCloud and wasn't read this time"),
        ("{}被 iCloud 移到了云端（优化 Mac 储存空间），这次没能下载回来；为免覆盖其他设备的内容，没有保存。请确认已联网、iCloud 云盘正常，稍后再试", "{} was moved to iCloud (Optimise Mac Storage) and couldn't be downloaded in time, so nothing was saved, so as not to overwrite another device's data. Check that you're online and iCloud Drive is working, then try again"),
        ("这篇文档还在从 iCloud 下载，请稍后再打开", "This document is still downloading from iCloud. Open it again in a moment."),
        ("恢复文档 {} 失败，已恢复的文档保留在文档库", "Could not restore document {}. Documents already restored remain in Documents."),
        ("文档已恢复，回收站索引清理失败：{}", "Document restored, but the Trash index could not be cleaned up: {}"),
        // 移到另一个顶层文件夹（core across.rs）
        ("已在这个文件夹里", "Already in this folder"),
        ("不能移动到自身或后代文件夹中", "A folder can't move into itself or a folder inside it"),
        ("已存在同名文件：{}", "A file with this name is already there: {}"),
        ("文档或文件夹不存在", "This page or folder is no longer here"),
        ("旧格式的文档库没有真实文件夹", "Move the library to real folders first"),
        ("单独打开的文件只能复制进文件夹", "A file opened on its own is copied into a folder, not moved"),
        ("目标位置已改变，请重试", "The folder changed. Try again."),
        ("目标文件夹里已有相同编号的文档", "That folder already has a page with this ID"),
        // 自定义 S3（core remote/qingyu/s3/custom.rs）
        ("S3 地址格式不对", "Invalid S3 endpoint URL"),
        ("请使用 HTTPS；HTTP 只能用于局域网 IP 或 localhost", "Use HTTPS, or HTTP with a private IP address or localhost"),
        ("用 IP 地址连接 S3 时要打开 Path-style", "An S3 endpoint with an IP address requires path-style access"),
        ("请填写有效的 Region、存储桶、Access Key ID 和 Secret Access Key", "Enter a valid region, bucket, access key ID and secret access key"),
        ("路径前缀只能包含字母、数字、点、下划线和连字符", "Use letters, digits, dots, underscores or hyphens in the path prefix"),
        ("S3 请求无效", "Invalid S3 request"),
        ("连不上 S3：{}", "Could not reach S3: {}"),
        ("存储桶不存在", "The bucket does not exist"),
        ("S3 拒绝了签名，请检查密钥和 Region", "S3 rejected the signature. Check the keys and region."),
        ("S3 拒绝访问这个存储桶或对象", "S3 denied access to the bucket or object"),
        ("S3 重定向了请求，请检查地址和 Region", "S3 redirected the request. Check the endpoint and region."),
        ("S3 请求失败（HTTP {}）", "S3 request failed (HTTP {})"),
        ("该同步库使用旧密钥格式，请使用新的同步前缀", "This vault uses a legacy key format. Choose a new sync prefix."),
        ("远端同步密钥缺失，已停止以保护已有笔记", "The remote encryption key is missing. Sync stopped to protect existing notes."),
        ("S3 不支持条件写入，无法安全创建数据仓库密钥", "This S3 server does not support the conditional writes required to create an encryption key safely."),
        ("数据仓库密钥错误或密钥文件已损坏", "The vault encryption key is incorrect or the key file is damaged."),
    ];
    for (source, target) in TEMPLATES {
        let parts: Vec<_> = source.split("{}").collect();
        let Some(mut rest) = message.strip_prefix(parts[0]) else { continue };
        let mut values = Vec::new();
        let mut matched = true;
        for (i, suffix) in parts.iter().enumerate().skip(1) {
            let split = if i == parts.len() - 1 { rest.strip_suffix(suffix).map(|v| (v, "")) } else { rest.split_once(suffix) };
            let Some((value, next)) = split else { matched = false; break };
            values.push(value);
            rest = next;
        }
        if matched && rest.is_empty() {
            let mut result = String::new();
            let mut fragments = target.split("{}");
            result.push_str(fragments.next().unwrap_or_default());
            for (value, fragment) in values.iter().zip(fragments) { result.push_str(value); result.push_str(fragment); }
            return result;
        }
    }
    localize(message, true).to_string()
}

#[cfg(test)]
mod localization_tests {
    use fdl_core::vfs::PathExt as _;
    use super::{localize, diagnostic_for, display_title};

    #[test]
    fn ui_keys_and_menu_tables_have_english_translations() {
        fn check(key: &str) {
            if key.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)) {
                assert_ne!(localize(key, true), key, "Missing English UI translation: {key}");
                assert_eq!(localize(key, false), key);
            }
        }
        fn walk(dir: &std::path::Path, pattern: &regex::Regex) {
            for entry in fdl_core::vfs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.fs_is_dir() { walk(&path, pattern); }
                else if path.extension().is_some_and(|ext| ext == "rs") {
                    let source = fdl_core::vfs::read_to_string(path).unwrap();
                    for hit in pattern.captures_iter(source.split("#[cfg(test)]").next().unwrap()) { check(&hit[1]); }
                }
            }
        }
        let pattern = regex::Regex::new(r#"settings::(?:text|label)\("([^"\\]*)""#).unwrap();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &pattern);
        for item in crate::editor::menus::SLASH_ITEMS { check(item.label); }
        for item in crate::editor::menus::TURN_ITEMS { check(item.label); check(item.tip); if let Some(md) = item.md { check(md); } }
        for group in crate::editor::menus::GROUPS { check(group.title); }
    }

    #[test]
    fn diagnostics_preserve_paths_and_identifiers() {
        let source = "无法清理过期回收站文档 我的笔记.xml：Permission denied";
        assert_eq!(diagnostic_for(source, false), source);
        assert_eq!(diagnostic_for(source, true), "Could not remove expired Trash document 我的笔记.xml: Permission denied");
        assert_eq!(diagnostic_for("文档索引已损坏，已从备份恢复（原文件保留为 index.json.bad）", true), "Document index was damaged and restored from backup (original retained as index.json.bad).");
        assert_eq!(diagnostic_for("已存在同名文件：项目/甲.xml", true), "A file with this name is already there: 项目/甲.xml");
        assert_eq!(diagnostic_for("目标位置已改变，请重试", true), "The folder changed. Try again.");
        assert_eq!(diagnostic_for("unknown OS error", true), "unknown OS error");
    }

    #[test]
    fn user_titles_are_never_translation_keys() {
        for title in ["收藏", "未命名文档", "My notes", "我的中文笔记"] { assert_eq!(display_title(title), title); }
    }
}

#[cfg(test)]
mod preference_tests {
    use super::Preferences;

    #[test]
    fn new_preferences_use_feishu_without_overriding_saved_themes() {
        assert_eq!(Preferences::default().theme_id(), "feishu");
        for (json, expected) in [
            (r#"{}"#, "feishu"),
            (r#"{"feishu":false}"#, "craft"),
            (r#"{"feishu":true}"#, "feishu"),
            (r#"{"theme":"notion","feishu":false}"#, "notion"),
            (r#"{"theme":"craft","feishu":true}"#, "craft"),
            (r#"{"theme":"my-theme"}"#, "my-theme"),
        ] {
            let saved: Preferences = serde_json::from_str(json).unwrap();
            assert_eq!(saved.theme_id(), expected);
            let round_trip: Preferences = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            assert_eq!(round_trip.theme_id(), expected);
        }
    }

    #[test]
    fn language_comes_from_older_files_english_switch() {
        use super::Lang;
        for (json, expected) in [
            (r#"{"english":false}"#, Lang::Zh),
            (r#"{"english":true}"#, Lang::En),
            (r#"{"english":true,"language":"zh-TW"}"#, Lang::ZhTw),
            (r#"{"english":true,"language":"zh-Hant"}"#, Lang::ZhTw),
            (r#"{"english":true,"language":"ko"}"#, Lang::Ko),
            (r#"{"english":true,"language":"ar"}"#, Lang::Ar),
            (r#"{"english":true,"language":"tr"}"#, Lang::Tr),
            (r#"{"english":true,"language":"xx"}"#, Lang::En),
        ] {
            let saved: Preferences = serde_json::from_str(json).unwrap();
            assert_eq!(saved.lang(), expected, "{json}");
        }
        let mut p: Preferences = serde_json::from_str(r#"{"english":false}"#).unwrap();
        p.set_lang(Lang::Ko);
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!((json["language"].as_str(), json["english"].as_bool()), (Some("ko"), Some(true)), "older builds read English");
        p.set_lang(Lang::ZhTw);
        assert_eq!((p.language.as_str(), p.english), ("zh-TW", true));
        p.set_lang(Lang::Zh);
        assert!(!p.english);
    }

    #[test]
    fn system_locale_distinguishes_traditional_and_simplified_chinese() {
        use super::{Lang, lang_for_locale};
        for tag in ["zh-TW", "zh_TW.UTF-8", "zh-Hant", "zh-Hant-TW", "zh-Hant-HK", "zh-HK", "zh-MO"] {
            assert_eq!(lang_for_locale(tag), Some(Lang::ZhTw), "{tag}");
        }
        for tag in ["zh", "zh-CN", "zh_CN.UTF-8", "zh-Hans", "zh-Hans-CN", "zh-SG", "zh-Hans-HK"] {
            assert_eq!(lang_for_locale(tag), Some(Lang::Zh), "{tag}");
        }
        assert_eq!(lang_for_locale("fr_FR.UTF-8"), Some(Lang::Fr));
        assert_eq!(lang_for_locale("tr-TR"), Some(Lang::Tr));
        assert_eq!(lang_for_locale("C.UTF-8"), None);
    }

    /// `lang()` reads the stored discriminant back by its position in `ALL`.
    #[test]
    fn languages_are_listed_in_declaration_order() {
        use super::Lang;
        for (i, l) in Lang::ALL.into_iter().enumerate() { assert_eq!(l as usize, i, "{l:?}"); }
    }
}

#[cfg(test)]
mod tests {
    use super::{arrange, Choice, Lang, Preferences};

    fn fonts(list: &[Choice]) -> Vec<String> { list.iter().filter_map(|c| match c { Choice::Font { .. } => c.key(), _ => None }).collect() }
    fn headers(list: &[Choice]) -> Vec<String> { list.iter().filter_map(|c| if let Choice::Header(h) = c { Some(h.to_string()) } else { None }).collect() }

    /// Sections by class in the interface language's order, the downloads in
    /// theirs (not listed twice), symbols folded, 收藏 / 最近使用 on top, and
    /// a search flat and without the reset.
    #[test]
    fn font_list_is_grouped_and_searched() {
        let all: Vec<String> = ["Georgia", "Helvetica", "Menlo", "PingFang SC", "Songti SC", "Kaiti SC", "Webdings", "LXGW WenKai"].map(String::from).to_vec();
        let dl: Vec<_> = ["lxgw-wenkai", "zhuque-fangsong"].iter().filter_map(|id| crate::font_downloads::entry(id)).collect();
        let zh = arrange("", false, &all, &dl, &[], &[], Lang::Zh, false);
        assert_eq!(zh[0], Choice::Reset);
        // English labels: tests read the interface in English (`load`)
        assert_eq!(headers(&zh), ["Chinese sans", "Chinese serif", "Kai & handwriting", "Monospace", "Sans serif", "Serif"]);
        assert_eq!(fonts(&zh), ["PingFang SC", "Songti SC", "\u{1}zhuque-fangsong", "Kaiti SC", "\u{1}lxgw-wenkai", "Menlo", "Helvetica", "Georgia"]);
        assert!(matches!(zh.last(), Some(Choice::Others(1, false))), "Webdings folded");
        assert!(fonts(&arrange("", true, &all, &dl, &[], &[], Lang::Zh, false)).contains(&"Webdings".to_string()));
        let en = arrange("", false, &all, &dl, &[], &[], Lang::En, false);
        assert_eq!(&fonts(&en)[..3], ["Helvetica", "Georgia", "Menlo"]);
        let top = arrange("", false, &all, &dl, &["Georgia".into()], &["Menlo".into(), "Gone".into()], Lang::Zh, false);
        assert_eq!(&headers(&top)[..2], ["Favorites", "Recent"]);
        assert_eq!(&fonts(&top)[..2], ["Georgia", "Menlo"]);
        let hits = arrange("song", false, &all, &dl, &[], &[], Lang::Zh, false);
        assert_eq!(fonts(&hits), ["Songti SC", "\u{1}zhuque-fangsong"], "Zhuque Fangsong matches too");
        assert!(!hits.contains(&Choice::Reset) && headers(&hits).is_empty());
        assert_eq!(fonts(&arrange("朱雀", false, &all, &dl, &[], &[], Lang::Zh, false)), ["\u{1}zhuque-fangsong"]);
        // 代码字体 (#495): the monospace faces first, the rest in the language's order
        let code = arrange("", false, &all, &[], &[], &[], Lang::Zh, true);
        assert_eq!(headers(&code), ["Monospace", "Chinese sans", "Chinese serif", "Kai & handwriting", "Sans serif", "Serif"]);
        assert_eq!(fonts(&code)[0], "Menlo");
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert!(old.code_family.is_empty() && old.recent_code_fonts.is_empty(), "older preferences follow the theme");
    }

    /// A preferences.json from before the font settings reads with both
    /// empty: the theme's and the platform's faces.
    #[test]
    fn old_preferences_have_no_fonts() {
        let p: Preferences = serde_json::from_str(r#"{"theme":"craft","ui_font":"large"}"#).unwrap();
        assert_eq!((p.ui_family.as_str(), p.doc_family.as_str(), p.ui_font.as_str()), ("", "", "large"));
        // …and 正文字号 follows the theme.
        assert_eq!(p.doc_size, "");
    }
}

#[cfg(test)]
mod prefs_tests {
    use super::Preferences;

    /// 快捷新建默认类型 decides what ⌘N and a folder's right-click 新建文档 make, after a restart too.
    #[test]
    fn quick_new_type_survives_a_restart() {
        let saved: Preferences = serde_json::from_str("{\"new_default\":\"markdown\",\"last_new\":\"doc\"}").unwrap();
        let back: Preferences = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert!(super::quick_new_markdown(&back, false), "a fixed Markdown default wins over the last one made");
        let doc: Preferences = serde_json::from_str("{\"new_default\":\"doc\"}").unwrap();
        assert!(!super::quick_new_markdown(&doc, true), "a fixed 文档 default holds even in a Markdown folder");
        let last: Preferences = serde_json::from_str("{\"last_new\":\"markdown\"}").unwrap();
        assert!(super::quick_new_markdown(&last, false), "no fixed type: the last one made");
        assert!(super::quick_new_markdown(&Preferences::default(), true), "no fixed type: Markdown in a Markdown folder");
        assert!(!super::quick_new_markdown(&Preferences::default(), false));
    }

    /// 默认页宽 (#585, #604): older preferences are 标准; a document's own width is in the
    /// index as before, and a document that never picked one has none and follows this.
    #[test]
    fn default_page_width() {
        use crate::store::{Meta, PageWidth};
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert_eq!(super::page_width_of(&old.page_width), 0);
        assert_eq!(["", "wide", "full"].map(super::page_width_of), [0, 1, 2]);
        let none = Meta::default();
        assert_eq!(none.width, None);
        let json = serde_json::to_string(&none).unwrap();
        assert!(!json.contains("width"));
        let wide: Meta = serde_json::from_str(&json.replacen('{', "{\"width\":\"wide\",", 1)).unwrap();
        assert_eq!(wide.width, Some(PageWidth::Wide));
        // 标准 picked on purpose is written, so 较宽 as the default doesn't widen it.
        let std = Meta { width: Some(PageWidth::Standard), ..none.clone() };
        assert!(serde_json::to_string(&std).unwrap().contains("\"width\":\"standard\""));
    }

    /// #510: preferences from before the sidebar was remembered open it; a hidden one is read back.
    #[test]
    fn sidebar_closed_is_remembered() {
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert!(!old.sidebar_closed);
        let mut p = old.clone();
        p.sidebar_closed = true;
        let back: Preferences = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert!(back.sidebar_closed);
    }

    /// #558: older preferences keep the theme's title; the three choices read back.
    #[test]
    fn title_size_choices() {
        let old: Preferences = serde_json::from_str("{\"theme\":\"craft\"}").unwrap();
        assert_eq!(super::title_mode_of(&old.title_size), 0);
        assert_eq!(["", "small", "hidden", "huge"].map(super::title_mode_of), [0, 1, 2, 0]);
    }
}
