use gpui::*;
use gpui::prelude::FluentBuilder;
use std::collections::BTreeMap;
use crate::{app::Workspace, settings::tr, theme::Theme};

pub struct Shortcuts { base: Vec<KeyBinding>, custom: BTreeMap<String, String> }
impl Global for Shortcuts {}
fn path() -> std::path::PathBuf { crate::store::Store::settings_dir().join("shortcuts.json") }
/// The system-wide quick note hotkey unless the user picked another.
pub const GLOBAL_DEFAULT: &str = "alt-space";
pub fn global_key() -> String { saved("global").unwrap_or_else(|| GLOBAL_DEFAULT.into()) }
/// 打开上次使用的文档 from anywhere: its id in the shortcuts file, and its default. Empty: off.
pub const LAST_ID: &str = "global-last";
pub const LAST_DEFAULT: &str = "cmd-alt-space";
pub fn last_key() -> String { saved(LAST_ID).unwrap_or_else(|| LAST_DEFAULT.into()) }
/// 显示 / 隐藏 Quiet from anywhere (#408): its id in the shortcuts file; no key until one is set.
pub const TOGGLE_ID: &str = "global-toggle";
pub const TOGGLE_DEFAULT: &str = "";
pub fn toggle_key() -> String { saved(TOGGLE_ID).unwrap_or_else(|| TOGGLE_DEFAULT.into()) }
fn saved(id: &str) -> Option<String> {
    fdl_core::vfs::read(path()).ok().and_then(|b| serde_json::from_slice::<BTreeMap<String,String>>(&b).ok()).and_then(|m| m.get(id).cloned())
}
/// The system-wide hotkeys: one stroke, kept apart from the app's.
fn is_global(id: &str) -> bool { id == "global" || id == LAST_ID || id == TOGGLE_ID }
/// The host OS, the way GPUI spells keystrokes for it ("cmd-", "win-", "super-").
pub const HOST_OS: OperatingSystem = if cfg!(target_os = "macos") { OperatingSystem::Mac } else if cfg!(target_os = "windows") { OperatingSystem::Windows } else { OperatingSystem::Linux };
pub fn parse_key(stroke: &str) -> Result<Keystroke, InvalidKeystrokeError> { Keystroke::parse_with_os(stroke, HOST_OS) }
fn unparse(k: &impl AsKeystroke) -> String { k.as_keystroke().unparse(HOST_OS) }
/// Mac key conventions (⌘ bindings and hints): macOS, or the web build in a
/// Mac browser.
pub fn mac() -> bool {
    #[cfg(target_family = "wasm")] {
        static MAC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *MAC.get_or_init(|| web_sys::window().map(|w| w.navigator()).is_some_and(|n| n.platform().is_ok_and(|p| p.starts_with("Mac")) || n.user_agent().is_ok_and(|a| a.contains("Mac OS X") && !a.contains("Mobile"))))
    }
    #[cfg(not(target_family = "wasm"))] { cfg!(target_vendor = "apple") }
}

/// The ⌘ of a ⌘-click as the hints write it (`keys`): ⌘ on the Mac, Ctrl elsewhere.
pub fn secondary(m: &gpui::Modifiers) -> bool { if mac() { m.platform } else { m.control } }

pub fn init(cx: &mut App) {
    // First launch runs this twice (its pages, then `main::start`): by then the
    // bound keys are PC-mapped and customized, and mapping ctrl-a again would
    // drop 全选 as Cocoa's line start. Keep the built-in keys read the first time.
    #[cfg(not(target_os = "macos"))]
    let again = cx.has_global::<Shortcuts>();
    let base = match cx.try_global::<Shortcuts>() { Some(s) => s.base.clone(), None => cx.key_bindings().borrow().bindings().cloned().collect::<Vec<_>>() };
    #[cfg(not(target_os = "macos"))]
    let base = if mac() || again { base } else { base.into_iter().filter_map(pc_binding).collect() };
    let mut custom = fdl_core::vfs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Older builds' 快速新建笔记 switch, left off: its key cleared instead, once.
    let mut p = crate::settings::prefs();
    if migrate_quick_switch(&mut custom, p.quick_hotkey) && write(&custom).is_ok() { p.quick_hotkey = true; let _ = crate::settings::save(&p); }
    let custom = yield_to_custom(&base, custom);
    cx.set_global(Shortcuts { base, custom });
    rebuild(cx);
}

/// The user's keys are kept by action name, so a new default never replaces
/// them; but a default that now lands on one of them (⌘⌥B taken for
/// 展开 / 收起侧栏 after the user gave it to another action) goes unset, as
/// 设置 does when it records a taken key. Only in memory: shortcuts.json is
/// left as the user wrote it.
fn yield_to_custom(base: &[KeyBinding], mut custom: BTreeMap<String, String>) -> BTreeMap<String, String> {
    let taken: Vec<(String, Vec<Keystroke>)> = custom.iter().filter(|(_, k)| !k.is_empty()).filter_map(|(id, k)| Some((id.clone(), sequence(k).ok()?))).collect();
    for b in base {
        let name = b.action().name();
        if label(name).is_none() || custom.contains_key(name) { continue; }
        let keys = b.keystrokes().iter().map(AsKeystroke::as_keystroke).cloned().collect::<Vec<_>>();
        if taken.iter().any(|(id, k)| id != name && overlaps(&keys, k)) { custom.insert(name.into(), String::new()); }
    }
    custom
}

#[cfg(any(test, not(target_os = "macos")))]
fn pc_binding(binding: KeyBinding) -> Option<KeyBinding> {
    // Vim's Ctrl keys (and its Ctrl+[ Esc) are Vim's on every platform.
    if binding.predicate().is_some_and(|p| p.to_string().contains("EditorVim")) && !binding.keystrokes().iter().any(|k| k.modifiers().platform) { return Some(binding) }
    let keys = binding.keystrokes().iter().map(|k| unparse(k).replace("win-", "cmd-").replace("super-", "cmd-")).collect::<Vec<_>>().join(" ");
    // Cocoa's control-key navigation conflicts with PC editing shortcuts.
    if matches!(keys.as_str(), "ctrl-a" | "ctrl-b" | "ctrl-d" | "ctrl-e" | "ctrl-f" | "ctrl-h" | "ctrl-n" | "ctrl-p" | "ctrl-backspace") { return None; }
    // Ctrl+Backspace deletes a word on PC platforms; do not override it with macOS line deletion.
    if keys == "cmd-backspace" { return None; }
    // Ctrl+Shift+C is 行内代码 there, so 复制为 Markdown takes M. Not Ctrl+Alt:
    // Windows reads Ctrl+Alt as AltGr, which types a letter on many layouts (#290).
    // 后退 / 前进 also take Alt+← / Alt+→ there, as in browsers and Explorer:
    // kept as written (Alt with an arrow is otherwise Ctrl, the word moves).
    if binding.action().name().contains("nav_history::") && matches!(keys.as_str(), "alt-left" | "alt-right") { return load(&keys, &binding); }
    let keys = if binding.action().name().ends_with("::InlineCode") { "ctrl-shift-c".to_string() } else if binding.action().name().ends_with("::CopyMarkdown") { "ctrl-shift-m".to_string() }
        // 复制路径 / 复制相对路径: Shift+Alt+C / R, VS Code's Windows Copy Path, not Ctrl+Alt (AltGr)
        else if binding.action().name().ends_with("::CopyPath") { "shift-alt-c".to_string() } else if binding.action().name().ends_with("::CopyRelativePath") { "shift-alt-r".to_string() } else { keys.split(' ').map(|key| match key {
        "cmd-left" => "home".into(), "cmd-right" => "end".into(),
        "cmd-shift-left" => "shift-home".into(), "cmd-shift-right" => "shift-end".into(),
        "cmd-up" => "ctrl-home".into(), "cmd-down" => "ctrl-end".into(),
        "cmd-shift-up" => "ctrl-shift-home".into(), "cmd-shift-down" => "ctrl-shift-end".into(),
        "alt-left" | "alt-right" | "alt-shift-left" | "alt-shift-right" | "alt-backspace" | "alt-delete" => key.replacen("alt-", "ctrl-", 1),
        _ => key.replace("cmd-", "ctrl-"),
    }).collect::<Vec<String>>().join(" ") };
    load(&keys, &binding)
}

/// `keys` for `like`'s action and context, parsed as written: no keyboard
/// layout mapping.
fn load(keys: &str, like: &KeyBinding) -> Option<KeyBinding> {
    KeyBinding::load_unmapped(keys, like.action().boxed_clone(), like.predicate(), like.action_input(), HOST_OS).ok()
}

#[cfg(test)]
mod tests {
    use super::{migrate_quick_switch, pc_binding, store, stored, unparse};
    use std::collections::BTreeMap;
    /// #408: 显示 / 隐藏 Quiet is a global key of one stroke with none by default; a key set is kept.
    #[test]
    fn show_hide_quiet_has_no_key_until_set() {
        use super::{is_global, TOGGLE_DEFAULT, TOGGLE_ID};
        assert!(is_global(TOGGLE_ID) && TOGGLE_DEFAULT.is_empty());
        let mut custom = BTreeMap::new();
        assert_eq!(stored(&custom, TOGGLE_ID, TOGGLE_DEFAULT), "");
        store(&mut custom, TOGGLE_ID, "ctrl-alt-q", TOGGLE_DEFAULT);
        assert_eq!(stored(&custom, TOGGLE_ID, TOGGLE_DEFAULT), "ctrl-alt-q");
        store(&mut custom, TOGGLE_ID, "", TOGGLE_DEFAULT);
        assert!(custom.is_empty());
    }
    #[test]
    fn a_cleared_key_is_off_until_reset() {
        let mut custom = BTreeMap::new();
        assert_eq!(stored(&custom, "global", "alt-space"), "alt-space");
        // 移除: kept as empty, which reads as no key at all (not the default)
        store(&mut custom, "global", "", "alt-space");
        assert_eq!(stored(&custom, "global", "alt-space"), "");
        // 恢复默认: back to the default, nothing kept
        store(&mut custom, "global", "alt-space", "alt-space");
        assert!(custom.is_empty());
        assert_eq!(stored(&custom, "global", "alt-space"), "alt-space");
        // each global key on its own
        store(&mut custom, "global-last", "", "cmd-alt-space");
        assert_eq!((stored(&custom, "global", "alt-space"), stored(&custom, "global-last", "cmd-alt-space")), ("alt-space".into(), String::new()));
    }
    #[test]
    fn the_old_quick_note_switch_off_clears_its_key() {
        let mut custom = BTreeMap::from([("global".to_string(), "ctrl-alt-n".to_string())]);
        assert!(!migrate_quick_switch(&mut custom, true));
        assert_eq!(custom["global"], "ctrl-alt-n");
        assert!(migrate_quick_switch(&mut custom, false));
        assert_eq!(custom["global"], "");
        // once: already cleared, nothing to do
        assert!(!migrate_quick_switch(&mut custom, false));
        let mut fresh = BTreeMap::new();
        assert!(migrate_quick_switch(&mut fresh, false));
        assert_eq!(stored(&fresh, "global", "alt-space"), "");
    }
    use gpui::KeyBinding;
    #[test]
    fn pc_word_deletion_has_no_line_deletion_collision() {
        use crate::editor::keymap::{DeleteWordBack, DeleteWordForward, DeleteToLineStart, Backspace};
        for (binding, expected) in [
            (KeyBinding::new("alt-backspace", DeleteWordBack, Some("Editor")), "ctrl-backspace"),
            (KeyBinding::new("alt-delete", DeleteWordForward, Some("Editor")), "ctrl-delete"),
        ] {
            let mapped = pc_binding(binding).unwrap();
            assert_eq!(unparse(&mapped.keystrokes()[0]), expected);
        }
        assert!(pc_binding(KeyBinding::new("cmd-backspace", DeleteToLineStart, Some("Editor"))).is_none());
        assert!(pc_binding(KeyBinding::new("ctrl-backspace", Backspace, Some("Editor"))).is_none());
    }
    #[test]
    fn copy_and_inline_code_keep_distinct_pc_shortcuts() {
        use crate::editor::keymap::{Copy, InlineCode};
        let copy = pc_binding(KeyBinding::new("cmd-c", Copy, Some("Editor"))).unwrap();
        let code = pc_binding(KeyBinding::new("cmd-ctrl-c", InlineCode, Some("Editor"))).unwrap();
        assert_eq!(copy.keystrokes().iter().map(unparse).collect::<Vec<_>>(), ["ctrl-c"]);
        assert_eq!(code.keystrokes().iter().map(unparse).collect::<Vec<_>>(), ["ctrl-shift-c"]);
        assert_ne!(copy.keystrokes(), code.keystrokes());
        let md = pc_binding(KeyBinding::new("cmd-shift-c", crate::editor::keymap::CopyMarkdown, Some("Editor"))).unwrap();
        assert_eq!(md.keystrokes().iter().map(unparse).collect::<Vec<_>>(), ["ctrl-shift-m"]);
    }
    /// 复制路径 / 复制相对路径 (#549): ⌥⇧⌘C / ⌥⇧⌘R, free of 代码块's and 复制样式's ⌥⌘C; Shift+Alt+C / R
    /// on PCs, never Ctrl+Alt (AltGr), nor Ctrl+Shift+C (行内代码 there).
    #[test]
    fn copy_path_keys() {
        use crate::copy_path::{CopyPath, CopyRelativePath, KEYS};
        let keys = |b: KeyBinding| pc_binding(b).unwrap().keystrokes().iter().map(|k| { let m = k.modifiers(); (m.control, m.alt, m.shift, m.platform, k.key().to_string()) }).collect::<Vec<_>>();
        assert_eq!(keys(KeyBinding::new(KEYS[0], CopyPath, None)), [(false, true, true, false, "c".to_string())]);
        assert_eq!(keys(KeyBinding::new(KEYS[1], CopyRelativePath, None)), [(false, true, true, false, "r".to_string())]);
        assert!(!["cmd-alt-c", "cmd-shift-c", "cmd-ctrl-c"].contains(&KEYS[0]));
    }
    /// Vim 编辑模式's switch: ⌘⇧J, Ctrl+Shift+J on PCs, apart from 复制为 Markdown's Ctrl+Shift+M.
    #[test]
    fn vim_toggle_is_shift_j_on_every_platform() {
        let vim = KeyBinding::new("cmd-shift-j", crate::editor::vim::ToggleVim, None);
        assert_eq!(pc_binding(vim).unwrap().keystrokes().iter().map(unparse).collect::<Vec<_>>(), ["ctrl-shift-j"]);
        let md = pc_binding(KeyBinding::new("cmd-shift-c", crate::editor::keymap::CopyMarkdown, Some("Editor"))).unwrap();
        assert_eq!(md.keystrokes().iter().map(unparse).collect::<Vec<_>>(), ["ctrl-shift-m"]);
        assert_eq!(super::keys("⌘ + Shift + J"), if cfg!(target_os = "macos") { "⌘ + Shift + J" } else { "Ctrl + Shift + J" });
        assert_eq!(super::info("workspace::ToggleVim").map(|i| i.0), Some(2));
    }
    /// 后退 / 前进: Alt+← / Alt+→ on PCs, which no PC-mapped key takes (word
    /// moves become Ctrl+←/→ there).
    #[test]
    fn pc_back_and_forward_are_alt_arrows() {
        use crate::nav_history::{GoBack, GoForward};
        let keys = |b: KeyBinding| pc_binding(b).unwrap().keystrokes().iter().map(unparse).collect::<Vec<_>>();
        assert_eq!(keys(KeyBinding::new("cmd-[", GoBack, None)), ["ctrl-["]);
        assert_eq!(keys(KeyBinding::new("cmd-]", GoForward, None)), ["ctrl-]"]);
        assert_eq!(keys(KeyBinding::new("alt-left", GoBack, None)), ["alt-left"]);
        assert_eq!(keys(KeyBinding::new("alt-right", GoForward, None)), ["alt-right"]);
        assert_eq!(keys(KeyBinding::new("cmd-alt-b", crate::app::ToggleSidebar, None)), ["ctrl-alt-b"]);
        for words in [KeyBinding::new("alt-left", crate::editor::keymap::WordLeft, Some("Editor")), KeyBinding::new("alt-right", crate::input::WordRight, Some("TextField"))] {
            assert_ne!(pc_binding(words).unwrap().keystrokes().iter().map(unparse).collect::<Vec<_>>(), ["alt-left"]);
        }
    }
    /// Vim's Ctrl keys stay Ctrl everywhere (Ctrl+D is not dropped as Cocoa's delete, Ctrl+[ is
    /// not 后退); its ⌘Z becomes the platform's undo key as the editor's does.
    #[test]
    fn vim_ctrl_keys_stay_as_written_on_pcs() {
        use crate::editor::keymap::{Escape, Undo, VimCtrlD, VimCtrlO};
        let v = Some("EditorVim");
        let keys = |b: KeyBinding| pc_binding(b).unwrap().keystrokes().iter().map(unparse).collect::<Vec<_>>();
        assert_eq!(keys(KeyBinding::new("ctrl-d", VimCtrlD, v)), ["ctrl-d"]);
        assert_eq!(keys(KeyBinding::new("ctrl-o", VimCtrlO, v)), ["ctrl-o"]);
        assert_eq!(keys(KeyBinding::new("ctrl-[", Escape, v)), ["ctrl-["]);
        assert_eq!(keys(KeyBinding::new("cmd-z", Undo, v)), ["ctrl-z"]);
        // The Editor's own Ctrl+D (Cocoa's delete) still goes off the Mac.
        assert!(pc_binding(KeyBinding::new("ctrl-d", crate::editor::keymap::Delete, Some("Editor"))).is_none());
    }
    /// Keys the user set are kept by action name: moving 展开 / 收起侧栏 to
    /// ⌘⌥B and giving ⌘[ / ⌘] to 后退 / 前进 leaves them as they were, and a
    /// new default landing on one of them yields.
    #[test]
    fn new_defaults_keep_custom_keys() {
        use super::{Shortcuts, yield_to_custom, default_key};
        use crate::{app::{ToggleSidebar, FocusSearch}, nav_history::{GoBack, GoForward}};
        let base = vec![KeyBinding::new("cmd-alt-b", ToggleSidebar, None), KeyBinding::new("cmd-\\", ToggleSidebar, None), KeyBinding::new("cmd-[", GoBack, None), KeyBinding::new("cmd-]", GoForward, None), KeyBinding::new("cmd-j", FocusSearch, None)];
        let custom = |pairs: &[(&str, &str)]| pairs.iter().map(|(a, k)| (a.to_string(), k.to_string())).collect::<std::collections::BTreeMap<_, _>>();
        // A sidebar key of the user's own, and 搜索文档 unset: both kept.
        let mine = custom(&[("workspace::ToggleSidebar", "cmd-shift-s"), ("workspace::FocusSearch", "")]);
        let s = Shortcuts { custom: yield_to_custom(&base, mine.clone()), base: base.clone() };
        assert_eq!(s.custom, mine);
        // default_key renders in the host's notation (gpui unparse for
        // HOST_OS): cmd on macOS, win on Windows, super on Linux.
        let host = |mac_key: &str| if cfg!(target_os = "macos") { mac_key.to_string() } else if cfg!(target_os = "windows") { mac_key.replace("cmd", "win") } else { mac_key.replace("cmd", "super") };
        assert_eq!(default_key(&s, "workspace::ToggleSidebar"), host("alt-cmd-b"));
        assert_eq!(default_key(&s, "nav_history::GoBack"), host("cmd-["));
        // 搜索文档 moved by the user to ⌘[: 后退 gives it up, 前进 keeps ⌘].
        let mine = custom(&[("workspace::FocusSearch", "cmd-[")]);
        let s = Shortcuts { custom: yield_to_custom(&base, mine), base };
        assert_eq!(s.custom, custom(&[("workspace::FocusSearch", "cmd-["), ("nav_history::GoBack", "")]));
    }
    #[test]
    fn json_shortcuts_stay_clear_of_add_comment_and_altgr() {
        use crate::editor::keymap::{AddComment, CompactJson, FormatJson};
        let keys = |b: KeyBinding| pc_binding(b).unwrap().keystrokes().iter().map(unparse).collect::<Vec<_>>();
        let fmt = keys(KeyBinding::new("alt-shift-m", FormatJson, Some("Editor")));
        let cmp = keys(KeyBinding::new("alt-shift-n", CompactJson, Some("Editor")));
        let comment = keys(KeyBinding::new("cmd-alt-m", AddComment, Some("Editor")));
        assert_eq!(fmt, ["alt-shift-m"]);
        assert_eq!(cmp, ["alt-shift-n"]);
        assert_ne!(fmt, comment);
        assert_ne!(cmp, comment);
    }
}
/// Mac key notation (⌘ ⌥ ⇧ ⌃, "⌘ + Shift + 7") as Windows writes it, the way
/// `pc_binding` maps the keys: ⌘ is Ctrl, ⌘ ⌃ C (inline code) is
/// Ctrl+Shift+C, ⌘ with an arrow is Home / End. "⌘ + B" stays spaced
/// ("Ctrl + B"), "⌘ B" becomes "Ctrl+B". A combination Windows has no twin
/// for (⌘ ⌃ ⇧ 4, the macOS screenshot) is left as written.
pub fn windows_keys(s: &str) -> String {
    const SYMBOLS: [(&str, usize); 4] = [("⌘", 0), ("⌃", 1), ("⌥", 2), ("⇧", 3)];
    let modifier = |t: &str, first: bool| -> Option<(usize, usize)> {
        SYMBOLS.iter().find(|(m, _)| t.starts_with(m)).map(|(m, i)| (*i, m.len()))
            .or_else(|| if first { None } else { [("Control", 1), ("Shift", 3)].iter().find(|(w, _)| t.starts_with(w) && !t[w.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())).map(|(w, i)| (*i, w.len())) })
    };
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        let Some(_) = modifier(&s[i..], true) else {
            let c = s[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
            continue;
        };
        let (start, mut j, mut held, mut spaced) = (i, i, [false; 4], false);
        while let Some((m, n)) = modifier(&s[j..], j == start) {
            held[m] = true;
            j += n;
            let rest = &s[j..];
            let gap = rest.len() - rest.trim_start_matches(' ').len();
            // "⌘ + B" separates with " + "; in "⌘ +" the plus is the key.
            if rest[gap..].starts_with("+ ") { spaced = true; j += gap + 1; j += s[j..].len() - s[j..].trim_start_matches(' ').len(); } else { j += gap; }
        }
        let rest = &s[j..];
        let key_len = if rest.starts_with('&') { rest.find(';').map_or(0, |e| e + 1) } else {
            rest.chars().next().filter(|c| !c.is_whitespace() && *c != '<').map_or(0, |c| c.len_utf8() + rest[c.len_utf8()..].chars().take_while(|c| c.is_ascii_alphanumeric()).map(char::len_utf8).sum::<usize>())
        };
        let mut key = rest[..key_len].to_string();
        let [cmd, mut ctrl, alt, mut shift] = held;
        if key.is_empty() || cmd && ctrl && !(key.eq_ignore_ascii_case("c") && !alt && !shift) {
            out.push_str(&s[start..j + key_len]);
            i = j + key_len;
            continue;
        }
        if cmd && ctrl { shift = true; }
        else if cmd { match key.as_str() {
            "←" => key = "Home".into(), "→" => key = "End".into(),
            "↑" => { key = "Home".into(); ctrl = true; } "↓" => { key = "End".into(); ctrl = true; }
            _ => ctrl = true,
        } }
        let parts: Vec<&str> = [(ctrl, "Ctrl"), (alt, "Alt"), (shift, "Shift")].into_iter().filter(|(on, _)| *on).map(|(_, n)| n).chain(Some(key.as_str())).collect();
        out.push_str(&parts.join(if spaced { " + " } else { "+" }));
        i = j + key_len;
    }
    out
}

fn first_group_hint() -> &'static str {
    if cfg!(not(target_os = "macos")) { tr("第一组请包含 Ctrl 或 Alt", "Start with Ctrl or Alt") } else { tr("第一组请包含 ⌘、⌃ 或 ⌥", "Start with ⌘, ⌃ or ⌥") }
}

/// A UI label's keys for this platform: `windows_keys` on non-macOS platforms (cached,
/// labels are `'static`), the text itself elsewhere.
pub fn keys(s: &'static str) -> &'static str {
    if mac() { return s }
    static CACHE: std::sync::Mutex<BTreeMap<&'static str, &'static str>> = std::sync::Mutex::new(BTreeMap::new());
    let mut cache = CACHE.lock().unwrap();
    cache.entry(s).or_insert_with(|| Box::leak(windows_keys(s).into_boxed_str()))
}

/// 新建文档's key: ⌘N, but ⌥⌘N on the web, where the browser keeps ⌘N (a new window) for itself.
pub const NEW_DOC: &str = if cfg!(target_family = "wasm") { "alt-cmd-n" } else { "cmd-n" };

/// The user's keys, for `hint` (which runs where no `App` is at hand).
static CUSTOM: std::sync::RwLock<BTreeMap<String, String>> = std::sync::RwLock::new(BTreeMap::new());
static HINTS: std::sync::Mutex<BTreeMap<String, &'static str>> = std::sync::Mutex::new(BTreeMap::new());

/// The key hint the UI shows for `action`: `default` (its built-in key,
/// written as the UI writes it) unless the user changed it in 设置.
pub fn hint(action: &str, default: &'static str) -> &'static str {
    // the web's 新建文档 is ⌥⌘N (`NEW_DOC`)
    let default = if !cfg!(target_family = "wasm") || action != "workspace::NewDoc" { default } else { match default { "⌘N" => "⌥⌘N", "⌘ N" => "⌥⌘ N", "⌘ + N" => "⌘ + ⌥ + N", d => d } };
    let Some(key) = CUSTOM.read().unwrap().get(action).cloned() else { return keys(default) };
    let mut cache = HINTS.lock().unwrap();
    if let Some(h) = cache.get(&key) { return h }
    let text = key.split(' ').map(|stroke| {
        let Ok(k) = parse_key(stroke) else { return stroke.to_string() };
        let m = k.modifiers;
        let names = if !mac() { [(m.control, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift"), (m.platform, if cfg!(target_os = "windows") { "Win" } else { "Super" })] } else { [(m.platform, "⌘"), (m.alt, "⌥"), (m.shift, "Shift"), (m.control, "Control")] };
        let mut parts: Vec<String> = names.into_iter().filter(|(on, _)| *on).map(|(_, s)| s.to_string()).collect();
        parts.push(match k.key.as_str() { "space" => "Space".into(), "enter" => "Enter".into(), k if k.chars().count() == 1 => k.to_uppercase(), k => { let mut c = k.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() } });
        parts.join(" + ")
    }).collect::<Vec<_>>().join(", ");
    let leaked: &'static str = Box::leak(text.into_boxed_str());
    cache.insert(key, leaked);
    leaked
}

pub fn rebuild(cx: &mut App) {
    *CUSTOM.write().unwrap() = cx.global::<Shortcuts>().custom.clone();
    let s = cx.global::<Shortcuts>();
    let bindings: Vec<_> = s.base.iter().filter(|b| !s.custom.get(b.action().name()).is_some_and(|key| key.is_empty())).map(|b| {
        s.custom.get(b.action().name()).and_then(|key| load(key, b)).unwrap_or_else(|| b.clone())
    }).collect();
    cx.clear_key_bindings(); cx.bind_keys(bindings);
}

/// Settings groups, in order.
const GROUPS: [(&str, &str); 5] = [("应用与窗口", "App & windows"), ("文档", "Documents"), ("编辑", "Editing"), ("文字样式", "Text styles"), ("段落与块", "Paragraphs & blocks")];

/// (group, 中文, English) of the actions shown in Settings.
fn info(name: &str) -> Option<(usize, &'static str, &'static str)> {
    Some(match name.rsplit("::").next().unwrap_or(name) {
        "NewDoc" => (0, "新建文档", "New document"),
        "QuickNew" => (0, "新建笔记窗口", "New note window"),
        "CloseWindow" => (0, "关闭窗口", "Close window"),
        "NewTab" => (0, "新建标签页", "New tab"),
        "CloseTab" => (0, "关闭标签页", "Close tab"),
        "ReopenClosedTab" => (0, "重新打开关闭的标签页", "Reopen closed tab"),
        "NextTab" => (0, "显示下一个标签页", "Show next tab"),
        "PreviousTab" => (0, "显示上一个标签页", "Show previous tab"),
        "SelectTab1" => (0, "第 1 个标签页", "Tab 1"),
        "SelectTab2" => (0, "第 2 个标签页", "Tab 2"),
        "SelectTab3" => (0, "第 3 个标签页", "Tab 3"),
        "SelectTab4" => (0, "第 4 个标签页", "Tab 4"),
        "SelectTab5" => (0, "第 5 个标签页", "Tab 5"),
        "SelectTab6" => (0, "第 6 个标签页", "Tab 6"),
        "SelectTab7" => (0, "第 7 个标签页", "Tab 7"),
        "SelectTab8" => (0, "第 8 个标签页", "Tab 8"),
        "SelectLastTab" => (0, "最后一个标签页", "Last tab"),
        "HideApp" => (0, "隐藏轻羽", "Hide QingYu"),
        "Minimize" => (0, "最小化窗口", "Minimize window"),
        "ToggleFullScreen" => (0, "进入 / 退出全屏", "Enter / exit full screen"),
        "OpenSettings" => (0, "打开设置", "Open Settings"),
        "ToggleSidebar" => (0, "展开 / 收起侧栏", "Show / hide sidebar"),
        "RevealInSidebar" => (0, "在侧栏中显示", "Reveal in sidebar"),
        "CopyPath" => (1, "复制路径", "Copy path"),
        "CopyRelativePath" => (1, "复制相对路径", "Copy relative path"),
        "ToggleFocus" => (1, "进入 / 退出专注模式", "Enter / exit Focus Mode"),
        "ToggleDarkMode" => (0, "切换深色 / 浅色", "Toggle dark mode"),
        "GoBack" => (0, "后退", "Back"),
        "GoForward" => (0, "前进", "Forward"),
        "FocusSearch" => (0, "搜索文档", "Search documents"),
        "ToggleShortcuts" => (0, "查看快捷键", "Show shortcuts"),
        "FocusNextPart" => (0, "焦点移到下一个区域", "Focus next part"),
        "FocusPrevPart" => (0, "焦点移到上一个区域", "Focus previous part"),
        "OpenFile" => (1, "打开 Markdown 文件", "Open Markdown file"),
        "OpenFolder" => (1, "添加文件夹", "Add folder"),
        "ImportDoc" => (1, "导入文档", "Import documents"),
        "Save" => (1, "保存文档", "Save document"),
        "EditMode" => (1, "编辑模式", "Edit mode"),
        "ReadMode" => (1, "阅读模式", "Reading mode"),
        "ToggleTypewriter" => (1, "打字机模式", "Typewriter mode"),
        "ZoomInText" => (1, "放大正文", "Zoom in"),
        "ZoomOutText" => (1, "缩小正文", "Zoom out"),
        "ResetTextZoom" => (1, "正文实际大小", "Actual size"),
        "ToggleParagraphFocus" => (1, "段落聚焦", "Paragraph focus"),
        "FindInDoc" => (1, "文档内查找", "Find in document"),
        "ReplaceInDoc" => (1, "查找和替换", "Find and replace"),
        "Undo" => (2, "撤销", "Undo"),
        "Redo" => (2, "重做", "Redo"),
        "Copy" => (2, "复制", "Copy"),
        "CopyMarkdown" => (2, "复制为 Markdown", "Copy as Markdown"),
        "ToggleVim" => (2, "Vim 编辑模式", "Vim mode"),
        "Cut" => (2, "剪切", "Cut"),
        "Paste" => (2, "粘贴", "Paste"),
        "SelectAll" => (2, "全选", "Select all"),
        "PastePlain" => (2, "粘贴为纯文本", "Paste as plain text"),
        "FormatJson" => (2, "格式化 JSON", "Format JSON"),
        "CompactJson" => (2, "压缩 JSON", "Compact JSON"),
        "Link" => (2, "插入链接", "Insert link"),
        "InsertReminder" => (2, "插入提醒", "Insert reminder"),
        "MoveBlockUp" => (2, "上移当前块", "Move block up"),
        "MoveBlockDown" => (2, "下移当前块", "Move block down"),
        "ToggleTodo" => (2, "切换任务完成状态", "Check / uncheck to-do"),
        "AddComment" => (2, "评论", "Comment"),
        "Bold" => (3, "加粗", "Bold"),
        "Italic" => (3, "斜体", "Italic"),
        "Underline" => (3, "下划线", "Underline"),
        "Strike" => (3, "删除线", "Strikethrough"),
        "InlineCode" => (3, "行内代码", "Inline code"),
        "ApplyLastColor" => (3, "应用上次的文字色和背景色", "Apply last colors"),
        "TurnText" => (4, "正文", "Text"),
        "TurnH1" => (4, "1 级标题", "Heading 1"),
        "TurnH2" => (4, "2 级标题", "Heading 2"),
        "TurnH3" => (4, "3 级标题", "Heading 3"),
        "TurnH4" => (4, "4 级标题", "Heading 4"),
        "TurnH5" => (4, "5 级标题", "Heading 5"),
        "TurnH6" => (4, "6 级标题", "Heading 6"),
        "TurnH7" => (4, "7 级标题", "Heading 7"),
        "TurnH8" => (4, "8 级标题", "Heading 8"),
        "TurnH9" => (4, "9 级标题", "Heading 9"),
        "TurnOrdered" => (4, "有序列表", "Numbered list"),
        "TurnBullet" => (4, "无序列表", "Bulleted list"),
        "TurnTodo" => (4, "任务列表", "To-do list"),
        "TurnCode" => (4, "代码块", "Code block"),
        "TurnQuote" => (4, "引用", "Quote"),
        "InsertDivider" => (4, "分隔线", "Divider"),
        "InsertTable" => (4, "插入表格", "Insert table"),
        "AlignLeft" => (4, "左对齐", "Align left"),
        "AlignCenter" => (4, "居中对齐", "Align center"),
        "AlignRight" => (4, "右对齐", "Align right"),
        "AlignJustify" => (4, "两端对齐", "Justify"),
        _ => return None,
    })
}
pub fn label(name: &str) -> Option<&'static str> { info(name).map(|(_, zh, en)| tr(zh, en)) }
/// Keeps `id` on `key` in the shortcuts file: nothing at its default, else the key; an empty
/// key is cleared, which turns the shortcut off (a global one isn't registered).
fn store(custom: &mut BTreeMap<String, String>, id: &str, key: &str, default: &str) {
    if key == default { custom.remove(id); } else { custom.insert(id.into(), key.into()); }
}
/// The key `id` runs on: its own ("" when cleared), else `default`.
fn stored(custom: &BTreeMap<String, String>, id: &str, default: &str) -> String { custom.get(id).cloned().unwrap_or_else(|| default.into()) }
/// Older builds turned 快速新建笔记 off with a switch (`Preferences::quick_hotkey`); now a
/// cleared key is off. Whether `custom` changed.
fn migrate_quick_switch(custom: &mut BTreeMap<String, String>, quick_hotkey: bool) -> bool {
    if quick_hotkey || custom.get("global").is_some_and(String::is_empty) { return false }
    custom.insert("global".into(), String::new());
    true
}
fn default_key(s: &Shortcuts, id: &str) -> String {
    if id == "global" { return GLOBAL_DEFAULT.into(); }
    if id == LAST_ID { return LAST_DEFAULT.into(); }
    if id == TOGGLE_ID { return TOGGLE_DEFAULT.into(); }
    if id.ends_with("::NewDoc") && !cfg!(target_family = "wasm") { return if cfg!(not(target_os = "macos")) { "ctrl-n" } else { "cmd-n" }.into(); }
    s.base.iter().find(|b| b.action().name() == id).map(|b| b.keystrokes().iter().map(unparse).collect::<Vec<_>>().join(" ")).unwrap_or_default()
}
/// The key an action runs on now.
pub fn key_of(cx: &App, id: &str) -> String {
    cx.try_global::<Shortcuts>().map(|s| stored(&s.custom, id, &default_key(s, id))).unwrap_or_default()
}
/// (action, label, key) of the shortcuts the user can change, in settings order (the global one first).
pub fn rows(cx: &App) -> Vec<(String, String, String)> {
    let Some(s) = cx.try_global::<Shortcuts>() else { return vec![] };
    let mut rows: Vec<(usize, String, String, String)> = vec![];
    // One row per action: the text fields (`input::`) and the board bind their own 复制, 全选…
    // under the same names, so a title already listed by the editor or the app is skipped
    // (theirs first, whatever order the keymap holds them in).
    let mine = |n: &str| n.starts_with("editor::") || n.starts_with("workspace::");
    let mut names: Vec<&str> = s.base.iter().map(|b| b.action().name()).collect();
    names.sort_by_key(|n| !mine(n));
    for name in names {
        if let Some(title) = label(name) {
            if rows.iter().any(|(_, id, t, _)| id == name || t == title) { continue; }
            rows.push((info(name).unwrap().0, name.into(), title.into(), key_of(cx, name)));
        }
    }
    rows.sort_by_key(|r| r.0);
    [("global".to_string(), tr("全局快速新建笔记窗口", "Quick note from anywhere").to_string(), global_key()), (LAST_ID.to_string(), tr("打开上次使用的文档", "Open last used document").to_string(), key_of(cx, LAST_ID)), (TOGGLE_ID.to_string(), tr("显示 / 隐藏轻羽", "Show / hide QingYu").to_string(), key_of(cx, TOGGLE_ID))]
        .into_iter().filter(|_| cfg!(target_os = "macos"))
        .chain(rows.into_iter().map(|(_, id, t, k)| (id, t, k))).collect()
}
/// 移除 on a shortcut's row: a bin before its keys while the row is hovered; cleared, the
/// shortcut is off and its keys read 未设置.
fn clear_button(id: SharedString) -> crate::design::Button {
    use crate::ui::TipExt;
    crate::design::Button::ghost(id).icon("bin").invisible().group_hover("shortcut-row", |s| s.visible()).tip(tr("移除", "Remove"), None)
}
pub fn pretty(key: &str) -> String {
    if key.is_empty() { return tr("未设置", "Not set").into(); }
    strokes(key).into_iter().map(|parts| parts.join(if mac() { " " } else { "+" })).collect::<Vec<_>>().join("  →  ")
}
/// Each stroke of `key` as the names of its keys (⌘, ⇧, K …), one key cap each.
pub fn strokes(key: &str) -> Vec<Vec<String>> {
    key.split(' ').filter(|s| !s.is_empty()).map(|stroke| {
        let Ok(ks) = parse_key(stroke) else { return vec![stroke.to_string()] };
        let m = ks.modifiers;
        let win = !mac();
        let names = if win { [(m.control, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift"), (m.platform, if cfg!(target_os = "windows") { "Win" } else { "Super" })] } else { [(m.control, "⌃"), (m.alt, "⌥"), (m.shift, "⇧"), (m.platform, "⌘")] };
        let mut out: Vec<String> = names.into_iter().filter(|(on, _)| *on).map(|(_, s)| s.to_string()).collect();
        out.push(match ks.key.as_str() {
            "space" => "Space".into(), "escape" => "Esc".into(),
            "enter" | "backspace" | "delete" | "tab" if win => { let k = ks.key.as_str(); k[..1].to_uppercase() + &k[1..] }
            "enter" => "↩".into(), "backspace" => "⌫".into(), "delete" => "⌦".into(), "tab" => "⇥".into(),
            "up" => "↑".into(), "down" => "↓".into(), "left" => "←".into(), "right" => "→".into(),
            k if k.chars().count() == 1 => k.to_uppercase(),
            k => { let mut c = k.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }
        });
        out
    }).collect()
}
fn sequence(key: &str) -> anyhow::Result<Vec<Keystroke>> {
    key.split_whitespace().map(|k| parse_key(k).map_err(Into::into)).collect()
}
fn overlaps(a: &[Keystroke], b: &[Keystroke]) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}
/// Prefix conflicts also need replacing: a single key must not consume a chord.
fn conflicts(s: &Shortcuts, id: &str, key: &str) -> Vec<String> {
    let Ok(parsed) = sequence(key) else { return vec![] };
    let contexts: Vec<_> = s.base.iter().filter(|b| b.action().name() == id).map(|b| b.predicate().map(|p| p.to_string())).collect();
    let mut found = vec![];
    for b in &s.base {
        let name = b.action().name();
        if name == id || found.iter().any(|n| n == name) { continue; }
        let other = s.custom.get(name).cloned().unwrap_or_else(|| b.keystrokes().iter().map(unparse).collect::<Vec<_>>().join(" "));
        let same_context = contexts.contains(&b.predicate().map(|p| p.to_string()));
        if (label(name).is_some() || same_context || is_global(id)) && sequence(&other).is_ok_and(|other| overlaps(&parsed, &other)) {
            found.push(name.to_string());
        }
    }
    found
}
fn change(id: &str, key: Option<String>, cx: &mut App) -> anyhow::Result<()> {
    let s = cx.global::<Shortcuts>();
    let mut custom = s.custom.clone();
    let key = key.unwrap_or_else(|| default_key(s, id));
    let parsed = sequence(&key)?;
    if !parsed.is_empty() {
        anyhow::ensure!(parsed.len() <= if is_global(id) { 1 } else { 4 }, tr("应用快捷键最多四组，全局快捷键只支持一组", "Use up to four strokes, or one for a global shortcut"));
        let m = parsed[0].modifiers;
        anyhow::ensure!(m.platform || m.control || m.alt, first_group_hint());
        let global = s.custom.get("global").map(String::as_str).unwrap_or(GLOBAL_DEFAULT);
        if id != "global" {
            anyhow::ensure!(!overlaps(&parsed, &sequence(global)?), tr("与全局快速新建快捷键冲突，请先修改全局快捷键", "Change the global quick note shortcut first"));
        }
        let last = s.custom.get(LAST_ID).map(String::as_str).unwrap_or(LAST_DEFAULT);
        if id != LAST_ID {
            anyhow::ensure!(!overlaps(&parsed, &sequence(last)?), tr("与全局打开上次文档的快捷键冲突，请先修改那一项", "Change the shortcut for opening the last document first"));
        }
        let toggle = s.custom.get(TOGGLE_ID).map(String::as_str).unwrap_or(TOGGLE_DEFAULT);
        if id != TOGGLE_ID {
            anyhow::ensure!(!overlaps(&parsed, &sequence(toggle)?), tr("与全局显示 / 隐藏轻羽的快捷键冲突，请先修改那一项", "Change the shortcut for showing and hiding QingYu first"));
        }
    }
    for other in conflicts(s, id, &key) { custom.insert(other, String::new()); }
    // Empty means explicitly unbound, rather than falling back to the default.
    store(&mut custom, id, &key, &default_key(s, id));
    let old = stored(&s.custom, id, &default_key(s, id));
    let set = |key: &str, cx: &mut App| match id { "global" => crate::quick_note::set_hotkey(key, cx), LAST_ID => crate::quick_note::set_last_hotkey(key, cx), TOGGLE_ID => crate::quick_note::set_toggle_hotkey(key, cx), _ => Ok(()) };
    // a global key is registered while it has one, let go when cleared
    set(&key, cx)?;
    if let Err(e) = write(&custom) { let _ = set(&old, cx); return Err(e); }
    cx.global_mut::<Shortcuts>().custom = custom;
    rebuild(cx); cx.refresh_windows(); Ok(())
}
fn write(custom: &BTreeMap<String, String>) -> anyhow::Result<()> {
    use std::io::Write;
    let tmp = path().with_extension("json.tmp");
    let mut f = fdl_core::vfs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(custom)?)?;
    f.sync_all()?;
    fdl_core::vfs::rename(tmp, path())?;
    Ok(())
}
impl Workspace {
    pub(crate) fn cancel_shortcut_recording(&mut self, cx: &mut Context<Self>) {
        self.shortcut_strokes.clear();
        if self.shortcut_recording.take().is_some() {
            rebuild(cx);
            crate::quick_note::register(cx);
        }
    }

    pub(crate) fn start_recording(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.shortcut_recording = Some(id.to_string());
        self.shortcut_error = None;
        crate::quick_note::suspend_hotkey();
        window.focus(&self.focus, cx);
        cx.clear_key_bindings();
        cx.notify();
    }

    pub(crate) fn reset_shortcut(&mut self, id: &str, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.shortcut_error = change(id, None, cx).err().map(|e| (id.to_string(), e.to_string()));
        rebuild(cx);
        cx.notify();
    }

    fn reset_all_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        let mut custom: BTreeMap<String, String> = cx.global::<Shortcuts>().custom.iter().filter(|(k, _)| is_global(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        // Keep the separately configured global key usable after resetting app keys.
        let defaults = Shortcuts { base: cx.global::<Shortcuts>().base.clone(), custom: custom.clone() };
        let global_key = custom.get("global").map(String::as_str).unwrap_or(GLOBAL_DEFAULT).to_string();
        for other in conflicts(&defaults, "global", &global_key) { custom.insert(other, String::new()); }
        let last_key = custom.get(LAST_ID).map(String::as_str).unwrap_or(LAST_DEFAULT).to_string();
        for other in conflicts(&defaults, LAST_ID, &last_key) { custom.insert(other, String::new()); }
        let toggle_key = custom.get(TOGGLE_ID).map(String::as_str).unwrap_or(TOGGLE_DEFAULT).to_string();
        for other in conflicts(&defaults, TOGGLE_ID, &toggle_key) { custom.insert(other, String::new()); }
        match write(&custom) {
            Ok(()) => { cx.global_mut::<Shortcuts>().custom = custom; self.shortcut_error = None; }
            Err(e) => self.shortcut_error = Some((String::new(), e.to_string())),
        }
        rebuild(cx);
        cx.refresh_windows();
        cx.notify();
    }

    fn save_recorded_shortcut(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.shortcut_recording.clone() else { return };
        if self.shortcut_strokes.is_empty() { return; }
        match change(&id, Some(self.shortcut_strokes.join(" ")), cx) {
            Ok(()) => { self.cancel_shortcut_recording(cx); self.shortcut_error = None; }
            Err(e) => { self.shortcut_error = Some((id, e.to_string())); cx.clear_key_bindings(); }
        }
        cx.notify();
    }

    fn clear_shortcut(&mut self, id: &str, cx: &mut Context<Self>) {
        self.cancel_shortcut_recording(cx);
        self.shortcut_error = change(id, Some(String::new()), cx).err().map(|e| (id.to_string(), e.to_string()));
        cx.notify();
    }

    pub(crate) fn record_shortcut(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.shortcut_recording.clone() else { return false };
        cx.stop_propagation();
        if ev.is_held { return true; }
        let plain = ev.keystroke.modifiers == Modifiers::default();
        if plain && ev.keystroke.key == "escape" { self.cancel_shortcut_recording(cx); cx.notify(); return true; }
        if plain && ev.keystroke.key == "enter" { self.save_recorded_shortcut(cx); return true; }
        if plain && ev.keystroke.key == "backspace" { self.shortcut_strokes.pop(); self.shortcut_error = None; cx.notify(); return true; }
        if matches!(ev.keystroke.key.as_str(), "shift" | "alt" | "ctrl" | "cmd" | "fn" | "control" | "platform" | "function") { return true; }
        self.shortcut_error = None;
        let m = ev.keystroke.modifiers;
        if self.shortcut_strokes.is_empty() && !(m.platform || m.control || m.alt) {
            self.shortcut_error = Some((id, first_group_hint().into()));
        } else if self.shortcut_strokes.len() >= if is_global(&id) { 1 } else { 4 } {
            self.shortcut_error = Some((id, tr("已达到组合键上限，请保存或按退格修改", "Save or press Backspace to edit the sequence").into()));
        } else { self.shortcut_strokes.push(unparse(&ev.keystroke)); }
        cx.notify(); true
    }

    fn shortcut_recorder(&self, cx: &mut Context<Self>) -> AnyElement {
        let key = self.shortcut_strokes.join(" ");
        let id = self.shortcut_recording.as_deref().unwrap_or("");
        let replaced = conflicts(cx.global::<Shortcuts>(), id, &key).iter().map(|n| label(n).unwrap_or(n).to_string()).collect::<Vec<_>>();
        div().flex().flex_col().gap(px(6.)).py(px(6.))
            .child(div().text_size(px(12.)).text_color(Theme::text_caption()).child(if is_global(id) {
                tr("按下组合键，回车保存 · Esc 取消 · 退格重录", "Press a shortcut, Enter to save · Esc to cancel · Backspace to edit")
            } else { tr("连续输入最多四组，回车保存 · Esc 取消 · 退格修改", "Record up to four strokes, Enter to save · Esc to cancel · Backspace to edit") }))
            .when(!replaced.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(Theme::text_caption()).child(format!("{}{}", tr("保存后将取消以下快捷键绑定：", "Saving will unbind: "), replaced.join("、")))))
            .child(div().flex().gap(px(8.))
                .when(!key.is_empty(), |d| d.child(crate::settings::link_button("shortcut-save", tr("保存", "Save")).on_click(cx.listener(|w, _, _, cx| w.save_recorded_shortcut(cx)))))
                .child(crate::settings::link_button("shortcut-cancel", tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| { w.cancel_shortcut_recording(cx); cx.notify(); }))))
            .into_any_element()
    }

    /// 快捷键's controls on the page title's line: 全部恢复默认 (once something
    /// is changed) and a compact search field, like a toolbar search.
    pub(crate) fn shortcut_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let customized = cx.try_global::<Shortcuts>().is_some_and(|s| s.custom.keys().any(|k| !is_global(k)));
        div().flex_none().flex().items_center().gap(px(8.))
            .when(customized, |d| d.child(crate::settings::link_button("shortcuts-reset-all", tr("全部恢复默认", "Reset all")).on_click(cx.listener(|w, _, _, cx| w.reset_all_shortcuts(cx)))))
            .child(crate::design::Field::new("shortcuts-search").sized(crate::design::FieldSize::Sm).w(px(200.))
                .child(crate::design::icon("search", 14., crate::design::color::muted_foreground()))
                .child(div().flex_1().min_w_0().child(self.settings_filter.clone())))
            .into_any_element()
    }

    pub(crate) fn shortcut_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let q = self.settings_filter.read(cx).query().trim().to_lowercase();
        let customized = cx.try_global::<Shortcuts>().map(|s| s.custom.keys().filter(|k| !is_global(k)).cloned().collect::<Vec<_>>()).unwrap_or_default();
        let mut groups: Vec<Vec<AnyElement>> = (0..GROUPS.len()).map(|_| vec![]).collect();
        for (id, title, key) in rows(cx).into_iter().filter(|(id, _, _)| !is_global(id)) {
            let Some((g, zh, en)) = info(&id) else { continue };
            if !q.is_empty() && ![zh.to_lowercase(), en.to_lowercase(), pretty(&key).to_lowercase(), key.to_lowercase()].iter().any(|s| s.contains(&q)) && !fdl_core::spell::matches(zh, &q) { continue; }
            let recording = self.shortcut_recording.as_ref() == Some(&id);
            let error = self.shortcut_error.as_ref().filter(|(e, _)| *e == id).map(|(_, m)| m.clone());
            let is_custom = customized.contains(&id);
            let (rec, reset, clear) = (id.clone(), id.clone(), id.clone());
            let shown_key = if recording { self.shortcut_strokes.join(" ") } else { key.clone() };
            groups[g].push(div().group("shortcut-row").w_full().px(px(16.)).py(px(7.)).flex().flex_col().gap(px(2.))
                .child(div().w_full().min_h(px(28.)).flex().items_center().gap(px(12.))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(20.)).child(title))
                    .when(is_custom && !recording, |d| d.child(crate::settings::link_button(SharedString::from(format!("reset-{reset}")), tr("恢复默认", "Reset"))
                        .on_click(cx.listener(move |w, _, _, cx| w.reset_shortcut(&reset, cx)))))
                    .when(!recording && !key.is_empty(), |d| d.child(clear_button(SharedString::from(format!("clear-{clear}"))).on_click(cx.listener(move |w, _, _, cx| w.clear_shortcut(&clear, cx)))))
                    .child(crate::settings::keycap(SharedString::from(id.clone()), &shown_key, recording)
                        .on_click(cx.listener(move |w, _, window, cx| w.start_recording(&rec, window, cx)))))
                .when(recording, |d| d.child(self.shortcut_recorder(cx)))
                .children(error.map(|e| div().text_size(px(12.)).line_height(px(17.)).text_color(Theme::danger()).child(e)))
                .into_any_element());
        }
        let empty = groups.iter().all(|g| g.is_empty());
        let general_error = self.shortcut_error.as_ref().filter(|(id, _)| id.is_empty()).map(|(_, e)| e.clone());
        // The system-wide shortcuts, laid out as the rest: a cleared key is off (not registered).
        let global = global_key();
        let last = key_of(cx, LAST_ID);
        let toggle = key_of(cx, TOGGLE_ID);
        let matches = |zh: &str, en: &str, key: &str| q.is_empty() || [zh.to_lowercase(), en.to_lowercase(), key.to_lowercase()].iter().any(|s| s.contains(&q)) || fdl_core::spell::matches(zh, &q);
        let show_global = cfg!(target_os = "macos") && (matches("快速新建笔记", "Quick note", &pretty(&global)) || matches("打开上次使用的文档", "Open last used document", &pretty(&last)) || matches("显示 / 隐藏轻羽", "Show / hide QingYu", &pretty(&toggle)));
        let empty = empty && !show_global;
        let global_row = |id: &'static str, n: u32, title: &'static str, key: String, default: &'static str, cx: &mut Context<Self>| {
            let recording = self.shortcut_recording.as_deref() == Some(id);
            // its own failure under it: a refused change, or a key the system wouldn't take
            let error = self.shortcut_error.as_ref().filter(|(e, _)| e == id).map(|(_, e)| e.clone())
                .or_else(|| (!key.is_empty()).then(|| crate::quick_note::hotkey_error(n)).flatten());
            div().group("shortcut-row").w_full().px(px(16.)).py(px(7.)).flex().flex_col().gap(px(2.))
                .child(div().w_full().min_h(px(28.)).flex().items_center().gap(px(12.))
                    .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(20.)).child(title))
                    .when(key != default && !recording, |d| d.child(crate::settings::link_button(SharedString::from(format!("{id}-reset")), tr("恢复默认", "Reset")).on_click(cx.listener(move |w, _, _, cx| w.reset_shortcut(id, cx)))))
                    .when(!recording && !key.is_empty(), |d| d.child(clear_button(SharedString::from(format!("{id}-clear"))).on_click(cx.listener(move |w, _, _, cx| w.clear_shortcut(id, cx)))))
                    .child(crate::settings::keycap(SharedString::from(format!("{id}-key")), &if recording { self.shortcut_strokes.join(" ") } else { key }, recording).on_click(cx.listener(move |w, _, window, cx| w.start_recording(id, window, cx)))))
                .when(recording, |d| d.child(self.shortcut_recorder(cx)))
                .children(error.map(|e| div().text_size(px(12.)).line_height(px(17.)).text_color(Theme::danger()).child(e)))
                .into_any_element()
        };
        let global_group = crate::settings::group("shortcuts-global", Some(tr("全局", "Global")), vec![
            global_row("global", 1, tr("快速新建笔记", "Quick note"), global, GLOBAL_DEFAULT, cx),
            global_row(LAST_ID, 2, tr("打开上次使用的文档", "Open last used document"), last, LAST_DEFAULT, cx),
            // #408: brings Quiet to the front, or hides it when it is in front; no key by default.
            global_row(TOGGLE_ID, 3, tr("显示 / 隐藏轻羽", "Show / hide QingYu"), toggle, TOGGLE_DEFAULT, cx),
        ]);
        div().w_full().flex().flex_col().gap(px(crate::design::geo().section_gap))
            .children(general_error.map(|e| div().px(px(4.)).text_size(px(12.)).line_height(px(18.)).text_color(Theme::danger()).child(e)))
            .when(show_global, |d| d.child(global_group))
            .when(empty, |d| d.child(div().py(px(40.)).flex().justify_center().text_size(px(13.)).text_color(Theme::text_caption()).child(tr("没有匹配的快捷键", "No matching shortcuts"))))
            .children(groups.into_iter().enumerate().filter(|(_, rows)| !rows.is_empty()).map(|(g, rows)| crate::settings::group(("shortcuts-group", g), Some(tr(GROUPS[g].0, GROUPS[g].1)), rows)))
            .into_any_element()
    }
}

#[cfg(test)]
mod key_text_tests {
    use super::windows_keys as w;
    #[test]
    fn mac_key_text_reads_as_windows_keys() {
        assert_eq!(w("<code>⌘ ⌥ 1</code>"), "<code>Ctrl+Alt+1</code>");
        assert_eq!(w("<code>⌘ +</code> / <code>⌘ -</code>"), "<code>Ctrl++</code> / <code>Ctrl+-</code>");
        assert_eq!(w("<code>⌘ ⇧ &gt;</code>"), "<code>Ctrl+Shift+&gt;</code>");
        assert_eq!(w("<code>⌃ ⇧ ↑</code>, <code>⇧ Tab</code>, <code>⌘ Enter</code>"), "<code>Ctrl+Shift+↑</code>, <code>Shift+Tab</code>, <code>Ctrl+Enter</code>");
        assert_eq!(w("⌘ + Shift + 7"), "Ctrl + Shift + 7");
        assert_eq!(w("⌘ + Control + C"), "Ctrl + Shift + C");
        assert_eq!(w("⌘ ⌃ C"), "Ctrl+Shift+C");
        assert_eq!(w("搜索(⌘ + J)"), "搜索(Ctrl + J)");
        assert_eq!(w("⌘ + click"), "Ctrl + click");
        assert_eq!(w("⌘ + 点击"), "Ctrl + 点击");
        assert_eq!(w("⌘ + ⌥ + Home"), "Ctrl + Alt + Home");
        assert_eq!(w("⌘C / ⌘X / ⌘V"), "Ctrl+C / Ctrl+X / Ctrl+V");
        assert_eq!(w("⌘⇧← / ⌘⇧↓"), "Shift+Home / Ctrl+Shift+End");
        assert_eq!(w("按 ⌘ N 新建，⌘ ,"), "按 Ctrl+N 新建，Ctrl+,");
        assert_eq!(w("Quick new (⌘N)"), "Quick new (Ctrl+N)");
        assert_eq!(w("On macOS, <code>⌘ ⌃ ⇧ 4</code>"), "On macOS, <code>⌘ ⌃ ⇧ 4</code>");
        assert_eq!(w("Shift + Tab and Control"), "Shift + Tab and Control");
    }
}
