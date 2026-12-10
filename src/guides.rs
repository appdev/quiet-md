//! Bundled first-launch library; existing libraries are never reseeded.
use fdl_core::vfs::PathExt as _;
use std::path::Path;
use fdl_core::vfs as fs;

// The bundle is core's (`quiet guide import` brings it too).
use fdl_core::guides::{Language, files};
#[cfg(test)]
use fdl_core::guides::{FILES, zh, zh_tw};

pub fn language(lang: crate::settings::Lang) -> Language {
    Language::from_code(lang.code()).unwrap_or(Language::En)
}

/// Any entry but the lock file means an existing library, even if all
/// documents were deleted (`.quiet/` keeps its index); a pending directory is
/// a first launch to finish. Other hidden files (`.DS_Store`) are not a library.
pub(crate) fn seeded(root: &Path) -> std::io::Result<bool> {
    if root.join(".guides-pending").fs_exists() { return Ok(false); }
    let quiet = root.join(crate::store::INTERNAL);
    let internal = quiet.fs_is_dir() && fs::read_dir(&quiet)?.any(|e| e.map_or(true, |e| e.file_name() != ".lock"));
    Ok(internal || fs::read_dir(root)?.any(|e| e.map_or(true, |e| { let n = e.file_name().to_string_lossy().into_owned(); !n.starts_with('.') || n == crate::store::ASSETS })))
}

/// Whether `root` holds the guides as this build seeds them and nothing else: every file
/// outside `.quiet/` is one of the bundle's (English or Chinese) byte for byte as `seed` writes it
/// on this system, and `.quiet/trash` holds nothing. A guide deleted doesn't count against it, a
/// file added or edited does; so do the app's own caches not (`.assets/thumbs/`, `.DS_Store`).
/// `.quiet/`'s records are the guides' order and pins, not anything written.
pub(crate) fn pristine(root: &Path) -> bool {
    let mut bundle: std::collections::HashMap<&str, Vec<std::borrow::Cow<'static, [u8]>>> = Default::default();
    for (n, b) in Language::ALL.into_iter().flat_map(import_files) { bundle.entry(n).or_default().push(b) }
    fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, std::path::PathBuf)>) -> std::io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            if r == crate::store::INTERNAL || r == ".assets/thumbs" || matches!(name.as_str(), ".DS_Store" | "Thumbs.db" | "desktop.ini") { continue }
            if e.path().fs_is_dir() { walk(&e.path(), &r, out)? } else { out.push((r, e.path())) }
        }
        Ok(())
    }
    let trash = root.join(crate::store::INTERNAL).join("trash");
    if trash.fs_is_dir() && fs::read_dir(&trash).map_or(true, |mut d| d.next().is_some()) { return false }
    let mut found = vec![];
    if walk(root, "", &mut found).is_err() || found.is_empty() { return false }
    found.iter().all(|(rel, path)| bundle.get(rel.as_str()).is_some_and(|v| fs::read(path).is_ok_and(|b| v.iter().any(|g| **g == *b))))
}

/// Puts the folder `pristine` found (or one the cloud's copy holds all of, `cloud::twins`) out of
/// the way, where it can be had back, for a cloud folder of its name to come in its place: the
/// Trash on the Mac, elsewhere the app's own `removed/<date> <time> <name>` beside its settings (on
/// a phone the Files app doesn't reach it, nor another app). An error leaves it where it was.
/// `QUIET_REMOVED_DIR` (test runs) names another folder to put it in, the Trash left alone.
pub(crate) fn put_away(root: &Path) -> std::io::Result<()> {
    // A watch's handle on it would stop the move on Windows (`disk_watch::let_go`).
    crate::disk_watch::let_go(root);
    let moved = put_away_now(root);
    crate::disk_watch::look_again();
    moved
}

fn put_away_now(root: &Path) -> std::io::Result<()> {
    #[cfg(not(target_family = "wasm"))]
    if let Some(dir) = std::env::var_os("QUIET_REMOVED_DIR").filter(|d| !d.is_empty()) { return move_into(root, Path::new(&dir)) }
    #[cfg(target_os = "macos")]
    {
        use objc::runtime::{BOOL, NO, Object};
        use objc::{class, msg_send, sel, sel_impl};
        let path = root.to_string_lossy().into_owned();
        let ok: BOOL = unsafe {
            let ns: *mut Object = msg_send![class!(NSString), alloc];
            let ns: *mut Object = msg_send![ns, initWithBytes:path.as_ptr() length:path.len() encoding:4usize];
            let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath:ns];
            let fm: *mut Object = msg_send![class!(NSFileManager), defaultManager];
            let ok: BOOL = msg_send![fm, trashItemAtURL:url resultingItemURL:std::ptr::null_mut::<*mut Object>() error:std::ptr::null_mut::<*mut Object>()];
            let _: () = msg_send![ns, release];
            ok
        };
        if ok == NO || root.fs_exists() { return Err(std::io::Error::other("not moved to the Trash")) }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_family = "wasm")))]
    { move_into(root, &dirs::data_local_dir().unwrap_or_else(fs::temp_dir).join("quiet-md").join("removed")) }
    #[cfg(target_family = "wasm")]
    { let _ = root; Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no Trash to put it in")) }
}

/// `root` moved into `dir` as `<date> <time> <name>`.
#[cfg(not(target_family = "wasm"))]
fn move_into(root: &Path, dir: &Path) -> std::io::Result<()> {
    let (y, mo, d, h, mi) = fdl_core::time::civil(fdl_core::time::now());
    let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    fs::create_dir_all(dir)?;
    let to = (1..).map(|n| dir.join(if n == 1 { format!("{y:04}-{mo:02}-{d:02} {h:02}{mi:02} {name}") } else { format!("{y:04}-{mo:02}-{d:02} {h:02}{mi:02} {name} ({n})") })).find(|p| !p.exists()).unwrap();
    fs::rename(root, to)
}

/// The device folder build.py writes the guides' metadata under (its
/// `DEVICE`); seeding makes it this computer's.
const BUNDLED_DEVICE: &str = "guides";

/// A guide document (not an asset or the index).
fn is_doc(name: &str) -> bool { !name.starts_with('.') && name.ends_with(".xml") }
/// A page of the guides: a document, the Markdown example, the 画板 or the 数据库.
#[cfg(test)]
fn is_page(name: &str) -> bool { !name.starts_with('.') && fdl_core::store::DocKind::of_name(name).is_some() }

/// Mac-only passages of the guides and what Windows reads instead; key
/// combinations go through `shortcuts::windows_keys` afterwards.
const WINDOWS_TEXT: &[(&str, &str)] = &[
    ("every document is a file on your Mac", "every document is a file on your computer"),
    ("Back up the whole folder with Time Machine or copy it to another Mac.", "Back up the whole folder with your backup tool or copy it to another computer."),
    ("On macOS, <code>⌘ ⌃ ⇧ 4</code> captures a selection to the clipboard.", "<code>Win+Shift+S</code> captures a selection to the clipboard."),
    ("Drag an image from Finder into the document.", "Drag an image from File Explorer into the document."),
    ("In the Finder, use Open With › QingYu.", "In File Explorer, use Open with › QingYu."),
    ("show the file in the Finder,", "show the file in File Explorer,"),
    ("you put into the folder in the Finder show up", "you put into the folder in File Explorer show up"),
    ("a project banner from your Mac.", "a project banner from your computer."),
    ("<h2>Move to another Mac</h2><ol><li>Quit QingYu on the old Mac with", "<h2>Move to another computer</h2><ol><li>Quit QingYu on the old computer with"),
    ("Copy the complete documents folder into Documents on the new Mac.", "Copy the complete documents folder into Documents on the new computer."),
    ("Press a new combination containing Command, Control or Option.", "Press a new combination containing Ctrl or Alt."),
    ("Hold <code>⌥</code> to do the same for every folder inside.", "Hold <code>Alt</code> to do the same for every folder inside."),
    // ⌃⌘D is Ctrl+Shift+D there (Ctrl+Alt reads as AltGr, #290); this entry serves the Chinese guides too
    ("<code>⌃ ⌘ D</code>", "<code>Ctrl+Shift+D</code>"),
    ("<code>⌃ ⌘ T</code>", "<code>Alt+Shift+T</code>"),
    // 专注模式 is Ctrl+Shift+Enter off the Mac (focus.rs: Ctrl+. is the input method's); for the Chinese guides too
    ("<code>⌘ .</code>", "<code>Ctrl+Shift+Enter</code>"),
    // The system-wide quick-note shortcut exists on macOS only.
    ("<p>A global shortcut can open a small note window while you are using another app. Write the thought down, then close the window; it is saved with your documents.</p><ul><li>The global shortcut is on from the start: <code>⌥ Space</code>. If another app already uses it, choose another combination in Settings › Shortcuts, such as <code>⌥ ⇧ Space</code>, or clear it there to turn it off. Registration failures are shown in settings.</li>",
     "<p>A note window is a small window of its own for writing a thought down. Close it when you are done; the note is saved with your documents.</p><ul>"),
];

/// `WINDOWS_TEXT` for the Chinese guides.
const WINDOWS_TEXT_ZH: &[(&str, &str)] = &[
    ("每篇文档都是 Mac 上的一个文件", "每篇文档都是电脑上的一个文件"),
    ("用时间机器备份整个文件夹，或者把它拷到另一台 Mac 上即可。", "用你的备份工具备份整个文件夹，或者把它拷到另一台电脑上即可。"),
    ("在 macOS 上，按 <code>⌘ ⌃ ⇧ 4</code> 可以把框选的区域截图到剪贴板。", "按 <code>Win+Shift+S</code> 可以把框选的区域截图到剪贴板。"),
    ("从访达把图片拖进文档。", "从文件资源管理器把图片拖进文档。"),
    ("在访达中，也可以用“打开方式 › 轻羽”打开。", "在文件资源管理器中，也可以用“打开方式 › 轻羽”打开。"),
    ("在访达中显示该文件，", "在文件资源管理器中显示该文件，"),
    ("在访达中放进这个文件夹", "在文件资源管理器中放进这个文件夹"),
    ("可以使用 Mac 里的照片、插画或项目横幅。", "可以使用电脑里的照片、插画或项目横幅。"),
    ("<h2>迁移到另一台 Mac</h2><ol><li>在旧 Mac 上按", "<h2>迁移到另一台电脑</h2><ol><li>在旧电脑上按"),
    ("把完整的文档文件夹拷贝到新 Mac 的“文稿”文件夹中。", "把完整的文档文件夹复制到新电脑的“文档”文件夹中。"),
    ("只要“文稿”文件夹在时间机器的备份范围内，它也会一并受到保护。", "只要“文档”文件夹在你的备份范围内，它也会一并受到保护。"),
    ("按下新的组合键，需包含 Command、Control 或 Option。", "按下新的组合键，需包含 Ctrl 或 Alt。"),
    ("按住 <code>⌥</code> 点击，可以一并展开或收起里面的所有文件夹。", "按住 <code>Alt</code> 点击，可以一并展开或收起里面的所有文件夹。"),
    // The system-wide quick-note shortcut exists on macOS only.
    ("<p>使用全局快捷键，即使正在用别的应用，也能随时打开一个小笔记窗口。记下想法后关闭窗口即可，笔记会和你的文档保存在一起。</p><ul><li>全局快捷键默认就开着：<code>⌥ Space</code>。如果已被其他应用占用，可以在 设置 › 快捷键 中换一个组合，比如 <code>⌥ ⇧ Space</code>；不需要时也可以在那里清除。注册失败时，设置中会显示提示。</li>", "<p>笔记窗口是一个独立的小窗口，用来随手记下想法。写完关闭即可，笔记会和你的文档保存在一起。</p><ul>"),
];

// Traditional Chinese wording from the same ICU conversion as build.py.
const WINDOWS_TEXT_ZH_TW: &[(&str, &str)] = &[
    ("每篇文檔都是 Mac 上的一個文件", "每篇文檔都是電腦上的一個文件"),
    ("用時間機器備份整個文件夾，或者把它拷到另一台 Mac 上即可。", "用你的備份工具備份整個文件夾，或者把它拷到另一台電腦上即可。"),
    ("在 macOS 上，按 <code>⌘ ⌃ ⇧ 4</code> 可以把框選的區域截圖到剪貼板。", "按 <code>Win+Shift+S</code> 可以把框選的區域截圖到剪貼板。"),
    ("從訪達把圖片拖進文檔。", "從文件資源管理器把圖片拖進文檔。"),
    ("在訪達中，也可以用“打開方式 › 輕羽”打開。", "在文件資源管理器中，也可以用“打開方式 › 輕羽”打開。"),
    ("在訪達中顯示該文件，", "在文件資源管理器中顯示該文件，"),
    ("在訪達中放進這個文件夾", "在文件資源管理器中放進這個文件夾"),
    ("可以使用 Mac 里的照片、插畫或項目橫幅。", "可以使用電腦里的照片、插畫或項目橫幅。"),
    ("<h2>遷移到另一台 Mac</h2><ol><li>在舊 Mac 上按", "<h2>遷移到另一台電腦</h2><ol><li>在舊電腦上按"),
    ("把完整的文檔文件夾拷貝到新 Mac 的“文稿”文件夾中。", "把完整的文檔文件夾複製到新電腦的“文檔”文件夾中。"),
    ("只要“文稿”文件夾在時間機器的備份範圍內，它也會一並受到保護。", "只要“文檔”文件夾在你的備份範圍內，它也會一並受到保護。"),
    ("按下新的組合鍵，需包含 Command、Control 或 Option。", "按下新的組合鍵，需包含 Ctrl 或 Alt。"),
    ("按住 <code>⌥</code> 點擊，可以一並展開或收起裡面的所有文件夾。", "按住 <code>Alt</code> 點擊，可以一並展開或收起裡面的所有文件夾。"),
    ("<p>使用全局快捷鍵，即使正在用別的應用，也能隨時打開一個小筆記窗口。記下想法後關閉窗口即可，筆記會和你的文檔保存在一起。</p><ul><li>全局快捷鍵默認就開著：<code>⌥ Space</code>。如果已被其他應用佔用，可以在 設置 › 快捷鍵 中換一個組合，比如 <code>⌥ ⇧ Space</code>；不需要時也可以在那裡清除。注冊失敗時，設置中會顯示提示。</li>", "<p>筆記窗口是一個獨立的小窗口，用來隨手記下想法。寫完關閉即可，筆記會和你的文檔保存在一起。</p><ul>"),
];

const LINUX_TEXT_ZH_TW: &[(&str, &str)] = &[
    ("按 <code>Win+Shift+S</code> 可以把框選的區域截圖到剪貼板。", "用系統自帶的截圖工具可以把框選的區域截圖到剪貼板。"),
    ("文件資源管理器", "文件管理器"),
    ("<li>用中文輸入法時，可以打開下方的“自動切換輸入法”：離開插入模式時切到英文輸入，回到插入模式時切回來。</li>", ""),
];

/// A guide document as the Windows build seeds it: Ctrl / Alt keys, no Mac-only steps.
pub fn for_windows(xml: &str) -> String {
    let text = WINDOWS_TEXT.iter().chain(WINDOWS_TEXT_ZH).chain(WINDOWS_TEXT_ZH_TW).fold(xml.to_string(), |s, (mac, win)| s.replace(mac, win));
    crate::shortcuts::windows_keys(&text)
}

/// What Linux reads where `for_windows` names Windows itself: its keys are the
/// same (Ctrl, Alt), its file manager and screenshot keys are the desktop's own.
const LINUX_TEXT: &[(&str, &str)] = &[
    ("<code>Win+Shift+S</code> captures a selection to the clipboard.", "Your desktop's screenshot tool can capture a selection to the clipboard."),
    ("In File Explorer", "In the file manager"), ("File Explorer", "the file manager"),
    ("按 <code>Win+Shift+S</code> 可以把框选的区域截图到剪贴板。", "用系统自带的截图工具可以把框选的区域截图到剪贴板。"),
    ("文件资源管理器", "文件管理器"),
    // Vim 编辑模式's 自动切换输入法 isn't offered on Linux (settings.rs).
    ("<li>If you type with an input method, turn on Switch input method automatically below it: outside Insert mode the keyboard switches to English input, and back when you insert.</li>", ""),
    ("<li>用中文输入法时，可以打开下方的“自动切换输入法”：离开插入模式时切到英文输入，回到插入模式时切回来。</li>", ""),
];

/// A guide document as the Linux build seeds it: `for_windows`, Windows' names made general.
pub fn for_linux(xml: &str) -> String { LINUX_TEXT.iter().chain(LINUX_TEXT_ZH_TW).fold(for_windows(xml), |s, (win, linux)| s.replace(win, linux)) }

/// A guide document for this system: the bundle's Mac text on the Mac (and the
/// web demo, framed as a Mac), Ctrl / Alt keys on Windows and Linux.
fn for_system(xml: &str) -> Option<String> {
    if cfg!(target_os = "windows") { Some(for_windows(xml)) } else if cfg!(target_os = "linux") { Some(for_linux(xml)) } else { None }
}

/// The guides for 导入最新的开始指南 (`Store::import_guides`), in Chinese or else
/// English: the documents as `seed` writes them on this system.
pub fn import_files(language: Language) -> Vec<(&'static str, std::borrow::Cow<'static, [u8]>)> {
    files(language).into_iter().map(|(n, b)| match std::str::from_utf8(b).ok().filter(|_| is_doc(n)).and_then(for_system) {
        Some(xml) => (n, std::borrow::Cow::Owned(xml.into_bytes())),
        None => (n, std::borrow::Cow::Borrowed(b)),
    }).collect()
}

/// The guides into a new library at `root`, in Chinese or else English.
pub fn initialize(root: &Path, language: Language) -> anyhow::Result<()> { seed(root, language) }

fn seed(root: &Path, language: Language) -> anyhow::Result<()> {
    fs::create_dir_all(root)?;
    if seeded(root)? { return Ok(()); }
    // Copies of the app may share a library: two started together on a new
    // one seed it in turn. Released when `lock` drops.
    let quiet = root.join(crate::store::INTERNAL);
    fs::create_dir_all(&quiet)?;
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(quiet.join(".lock"))?;
    lock.lock()?;
    if seeded(root)? { return Ok(()); }
    let pending = root.join(".guides-pending");
    fs::create_dir_all(&pending)?;
    // Stage complete files before publishing. The pending directory lets a
    // failed first launch resume without mistaking it for an existing library.
    for (name, bytes) in files(language) {
        let path = pending.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        match std::str::from_utf8(bytes).ok().filter(|_| is_doc(name)).and_then(for_system) {
            Some(xml) => fs::write(path, xml)?,
            None => fs::write(path, bytes)?,
        }
    }
    // The bundle is in the current format (build.py), its metadata one
    // device's: this computer's now, as opening an older one would have made
    // it, so the first opening has nothing to upgrade. The library gets its own id.
    let meta = pending.join(crate::store::INTERNAL).join("meta");
    let me = crate::store::device();
    // A first launch resumed: staged again, under the bundle's name.
    if meta.join(&me.id).fs_exists() { fs::remove_dir_all(meta.join(&me.id))?; }
    fs::rename(meta.join(BUNDLED_DEVICE), meta.join(&me.id))?;
    fs::write(meta.join(&me.id).join("device.json"), serde_json::to_vec_pretty(&me)?)?;
    let format = pending.join(crate::store::INTERNAL).join("format.json");
    let mut marker: serde_json::Value = serde_json::from_slice(&fs::read(&format)?)?;
    marker["id"] = uuid::Uuid::new_v4().to_string().into();
    fs::write(&format, serde_json::to_vec_pretty(&marker)?)?;
    // Published top level first, `.quiet/` (the metadata, then the format)
    // last: an interrupted launch is still pending, never a library missing its notes.
    let mut names: Vec<_> = fs::read_dir(&pending)?.collect::<Result<Vec<_>, _>>()?.into_iter().map(|e| e.file_name()).collect();
    names.sort_by_key(|n| *n == *crate::store::INTERNAL);
    for name in names {
        if name == *crate::store::INTERNAL {
            let mut inner: Vec<_> = fs::read_dir(pending.join(&name))?.collect::<Result<Vec<_>, _>>()?.into_iter().map(|e| e.file_name()).collect();
            inner.sort_by_key(|n| n == "format.json");
            for n in inner {
                let dest = quiet.join(&n);
                if !dest.fs_exists() { fs::rename(pending.join(&name).join(&n), dest)?; }
            }
            continue;
        }
        let dest = root.join(&name);
        if !dest.fs_exists() { fs::rename(pending.join(&name), dest)?; }
    }
    fs::remove_dir_all(pending)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Language;
    use fdl_core::vfs::PathExt as _;
    /// Guides go only into an empty folder: an existing library, even one whose
    /// documents were all deleted, is never refilled or overwritten.
    /// The guide documents under `root`, folders included.
    fn docs(root: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = vec![];
        for e in fdl_core::vfs::read_dir(root).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with('.') { continue; }
            if p.fs_is_dir() { out.extend(docs(&p)); } else if super::is_doc(&name) { out.push(p); }
        }
        out
    }

    /// Only the guides as seeded, byte for byte, may give their folder to a cloud folder of its
    /// name: a word changed or a file added keeps it (the cloud folder takes a new name).
    #[test]
    fn only_the_guides_as_seeded_are_pristine() {
        for language in Language::ALL {
            let root = fdl_core::vfs::temp_dir().join(format!("qmd-pristine-{}", uuid::Uuid::new_v4()));
            super::initialize(&root, language).unwrap();
            assert!(super::pristine(&root), "seeded");
            // The app's caches don't count.
            fdl_core::vfs::create_dir_all(root.join(".assets/thumbs/ab")).unwrap();
            fdl_core::vfs::write(root.join(".assets/thumbs/ab/x.png"), b"thumb").unwrap();
            fdl_core::vfs::write(root.join(".DS_Store"), b"finder").unwrap();
            assert!(super::pristine(&root), "caches");
            // A word changed in one guide.
            let doc = docs(&root)[0].clone();
            let was = fdl_core::vfs::read_to_string(&doc).unwrap();
            let at = was.find("</title>").unwrap();
            fdl_core::vfs::write(&doc, format!("{}x{}", &was[..at], &was[at..])).unwrap();
            assert!(!super::pristine(&root), "edited");
            fdl_core::vfs::write(&doc, &was).unwrap();
            assert!(super::pristine(&root));
            // A file of the user's.
            fdl_core::vfs::write(root.join("我的笔记.md"), "mine").unwrap();
            assert!(!super::pristine(&root), "added");
            fdl_core::vfs::remove_file(root.join("我的笔记.md")).unwrap();
            // A page the user wrote and deleted.
            fdl_core::vfs::create_dir_all(root.join(".quiet/trash/x")).unwrap();
            assert!(!super::pristine(&root), "trash");
            fdl_core::vfs::remove_dir_all(&root).unwrap();
        }
        let empty = fdl_core::vfs::temp_dir().join(format!("qmd-pristine-{}", uuid::Uuid::new_v4()));
        fdl_core::vfs::create_dir_all(&empty).unwrap();
        assert!(!super::pristine(&empty), "an empty folder isn't the guides");
        fdl_core::vfs::remove_dir_all(&empty).unwrap();
    }

    #[test]
    fn existing_library_is_never_reseeded() {
        let root = fdl_core::vfs::temp_dir().join(format!("qmd-guides-{}", uuid::Uuid::new_v4()));
        super::initialize(&root, Language::En).unwrap();
        let all = docs(&root);
        let first = all[0].clone();
        fdl_core::vfs::write(&first, "<title>mine</title>").unwrap();
        super::initialize(&root, Language::En).unwrap();
        assert_eq!(fdl_core::vfs::read_to_string(&first).unwrap(), "<title>mine</title>");
        // Every note and folder deleted: `.quiet/` still says it is a library.
        for e in fdl_core::vfs::read_dir(&root).unwrap() {
            let p = e.unwrap().path();
            if p.file_name().unwrap().to_string_lossy().starts_with('.') { continue; }
            if p.fs_is_dir() { fdl_core::vfs::remove_dir_all(p).unwrap(); } else { fdl_core::vfs::remove_file(p).unwrap(); }
        }
        super::initialize(&root, Language::En).unwrap();
        assert_eq!(docs(&root).len(), 0);
        fdl_core::vfs::remove_dir_all(&root).unwrap();
    }

    /// build.py packs the guides in the format the store writes, their
    /// metadata as one device's shards: a new library has nothing to upgrade.
    #[test]
    fn guides_are_in_the_current_format() {
        for files in [super::FILES, super::zh::FILES] {
            let (_, marker) = files.iter().find(|(n, _)| *n == ".quiet/format.json").unwrap();
            let marker: serde_json::Value = serde_json::from_slice(marker).unwrap();
            assert_eq!(marker["format"], fdl_core::store::FORMAT, "rebuild the guides with shared-mock/guides/build.py");
            assert!(marker.get("id").is_none(), "each library gets its own id when seeded");
            let meta: Vec<&str> = files.iter().map(|(n, _)| *n).filter(|n| n.starts_with(".quiet/") && *n != ".quiet/format.json").collect();
            assert!(meta.iter().all(|n| n.starts_with(&format!(".quiet/meta/{}/", super::BUNDLED_DEVICE))), "{meta:?}");
            assert!(meta.len() > 1);
        }
    }

    /// The seeded library opens as it is, nothing upgraded or written again
    /// in its metadata: every guide listed in its folder, in build.py's order,
    /// links resolved to the documents, names following the store's rules.
    #[test]
    fn seeded_library_opens_with_its_folders_and_links() {
        for language in Language::ALL { seeded_library_opens(language); }
    }

    fn seeded_library_opens(language: Language) {
        let root = fdl_core::vfs::temp_dir().join(format!("qmd-guides-open-{}", uuid::Uuid::new_v4()));
        super::seed(&root, language).unwrap();
        let quiet = root.join(crate::store::INTERNAL);
        let me = crate::store::device().id;
        assert_eq!(fdl_core::vfs::read_dir(quiet.join("meta")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect::<Vec<_>>(), std::slice::from_ref(&me));
        let shared = || (tree(&quiet.join("meta")), fdl_core::vfs::read(quiet.join("format.json")).unwrap());
        let before = shared();
        let mut store = crate::store::Store::open_at(root.clone()).unwrap();
        let list = store.list();
        assert!(store.warnings.is_empty(), "{:?}", store.warnings);
        // This computer's caches (`.quiet/local/`) aside.
        assert!(shared() == before, "opening the seeded library rewrote its metadata");
        assert_eq!(store.devices().iter().map(|d| d.device.id.clone()).collect::<Vec<_>>(), [me]);
        // The top level in build.py's TOP order: the first guide, then its folders.
        let top: Vec<_> = { let mut v: Vec<_> = list.iter().filter(|e| e.meta.parent.is_none()).collect(); v.sort_by_key(|e| e.meta.top_order); v.into_iter().map(|e| e.title.clone()).collect() };
        assert_eq!(top[0], match language { Language::En => "Welcome to QingYu", Language::Zh => "欢迎使用轻羽", Language::ZhTw => "歡迎使用輕羽" }, "{top:?}");
        let docs: Vec<_> = list.iter().filter(|e| e.meta.folder.is_none()).collect();
        assert_eq!(docs.len(), super::files(language).iter().filter(|(n, _)| super::is_page(n)).count());
        // The examples beside the guides are files of their own kinds.
        use fdl_core::store::DocKind;
        assert!(docs.iter().any(|e| e.meta.markdown) && docs.iter().any(|e| e.meta.kind == DocKind::Board) && docs.iter().any(|e| e.meta.kind == DocKind::Table));
        assert!(list.iter().filter(|e| e.meta.folder.is_some()).count() >= 2);
        assert!(docs.iter().any(|e| e.meta.parent.is_some()));
        let ids: std::collections::HashSet<&str> = list.iter().map(|e| e.id.as_str()).collect();
        let links: Vec<_> = docs.iter().flat_map(|e| e.links.iter()).collect();
        assert!(!links.is_empty());
        for l in links { assert!(ids.contains(l.target.as_str()), "unresolved link {}", l.target); }
        // So are the 数据库's 笔记 cells (the guide index's): each one a guide.
        use fdl_core::table::{field, FieldType, Value};
        let mut notes = 0;
        for e in docs.iter().filter(|e| e.meta.kind == DocKind::Table) {
            let base = fdl_core::table::sqlite::load(&store.file_path(&e.id).unwrap()).unwrap();
            for t in &base.tables { for f in t.fields.iter().filter(|f| f.ty == FieldType::Note) { for r in &t.records {
                let Value::Text(href) = r.get(f.id) else { continue };
                let rel = field::note_rel(&e.meta.rel, href);
                assert!(docs.iter().any(|d| Some(&d.meta.rel) == rel.as_ref() && d.meta.kind == DocKind::Doc), "{}: {href} is no guide", e.meta.rel);
                notes += 1;
            } } }
        }
        assert!(notes >= 10, "{notes} 笔记 cells");
        for e in docs.iter().filter(|e| !e.meta.named_by_file()) {
            let name = store.file_path(&e.id).unwrap().file_stem().unwrap().to_string_lossy().into_owned();
            assert_eq!(name, crate::store::file_name_for(&e.title), "build.py names {} differently", e.title);
        }
        assert!(!root.join("docs").fs_exists() && !root.join("index.json").fs_exists());
        fdl_core::vfs::remove_dir_all(&root).unwrap();
    }

    /// Every file under `dir` with its contents.
    fn tree(dir: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
        let mut out = std::collections::BTreeMap::new();
        for e in fdl_core::vfs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.fs_is_dir() { out.extend(tree(&p)); } else if p.file_name().unwrap() != ".lock" { out.insert(p.clone(), fdl_core::vfs::read(&p).unwrap()); }
        }
        out
    }

    /// Every Mac-only passage still exists, and the Windows guides keep no Mac
    /// key, in English and in Chinese.
    #[test]
    fn windows_guides_use_windows_keys() {
        for (language, table) in [(Language::En, super::WINDOWS_TEXT), (Language::Zh, super::WINDOWS_TEXT_ZH), (Language::ZhTw, super::WINDOWS_TEXT_ZH_TW)] {
            let files = super::files(language);
            let docs: Vec<&str> = files.iter().filter(|(n, _)| super::is_doc(n)).map(|(_, b)| std::str::from_utf8(b).unwrap()).collect();
            for (mac, _) in table { assert!(docs.iter().any(|d| d.contains(mac)), "stale WINDOWS_TEXT entry: {mac}"); }
            let all: String = docs.iter().map(|d| super::for_windows(d)).collect();
            assert!(all.contains("<code>Ctrl+B</code>") && all.contains("<code>Ctrl+Alt+1</code>") && all.contains("<code>Ctrl+Shift+C</code>"));
            let mac = |l: &&str| l.contains(['⌘', '⌥', '⇧', '⌃']);
            assert!(!all.lines().any(|l| mac(&l)), "{}", all.lines().find(mac).unwrap_or_default());
            for finder in ["Finder", "访达", "訪達"] { assert!(!all.contains(finder), "{}", all.lines().find(|l| l.contains(finder)).unwrap_or_default()); }
            // Linux: the same keys, no Windows names.
            for (win, _) in super::LINUX_TEXT.iter().filter(|(w, _)| w.is_ascii() == (language == Language::En) && language != Language::ZhTw).chain(super::LINUX_TEXT_ZH_TW.iter().filter(|_| language == Language::ZhTw)) { assert!(all.contains(win), "stale LINUX_TEXT entry: {win}"); }
            let linux: String = docs.iter().map(|d| super::for_linux(d)).collect();
            assert!(!linux.lines().any(|l| mac(&l)) && linux.contains("<code>Ctrl+B</code>"));
            for windows in ["File Explorer", "文件资源管理器", "文件資源管理器", "Win+"] { assert!(!linux.contains(windows), "{}", linux.lines().find(|l| l.contains(windows)).unwrap_or_default()); }
        }
    }

    /// The Chinese guides are the English ones in other words: the same
    /// documents and folders (places, order), and only images the English
    /// library brings along; but ids of their own, since both sets can be open
    /// as two top-level folders (no id in two, `TopFolders::separate`).
    #[test]
    fn chinese_guides_match_the_english_ones() {
        chinese_bundle_matches(super::zh::FILES);
        chinese_bundle_matches(super::zh_tw::FILES);
    }

    fn chinese_bundle_matches(bundle: &[(&str, &[u8])]) {
        // Each item's fields from the shards, but its path, times and the stamps.
        let index = |files: &[(&str, &[u8])]| -> Vec<(String, String)> {
            let mut v = vec![];
            for (_, json) in files.iter().filter(|(n, _)| n.starts_with(".quiet/meta/") && !n.ends_with("/device.json")) {
                let shard: serde_json::Value = serde_json::from_slice(json).unwrap();
                for (id, fields) in shard["items"].as_object().unwrap() {
                    let f: serde_json::Map<_, _> = fields.as_object().unwrap().iter().filter(|(k, _)| !matches!(k.as_str(), "created" | "modified" | "path")).map(|(k, w)| (k.clone(), w[0].clone())).collect();
                    v.push((id.clone(), serde_json::Value::from(f).to_string()));
                }
            }
            v
        };
        let fields = |v: Vec<(String, String)>| { let mut f: Vec<String> = v.into_iter().map(|(_, f)| f).collect(); f.sort(); f };
        assert_eq!(fields(index(bundle)), fields(index(super::FILES)));
        let en: std::collections::HashSet<String> = index(super::FILES).into_iter().map(|(id, _)| id).collect();
        assert!(index(bundle).iter().all(|(id, _)| !en.contains(id)), "the Chinese guides' ids are their own");
        let names = |files: &[(&str, &[u8])]| files.iter().filter(|(n, _)| super::is_doc(n)).count();
        assert_eq!(names(bundle), names(super::FILES));
        assert!(bundle.iter().all(|(n, _)| !n.starts_with(".assets/")));
        let assets: std::collections::HashSet<&str> = super::FILES.iter().map(|(n, _)| *n).filter(|n| n.starts_with(".assets/")).collect();
        for (n, b) in bundle.iter().filter(|(n, _)| super::is_doc(n)) {
            let xml = std::str::from_utf8(b).unwrap();
            for part in xml.split("=\".assets/").skip(1) {
                let path = format!(".assets/{}", &part[..part.find('"').unwrap()]);
                assert!(assets.contains(path.as_str()), "{n}: {path} is not in the English library");
            }
        }
    }

    /// Copies launched together on a new library: one seeds it, none fails.
    #[test]
    fn simultaneous_first_launches() {
        let root = fdl_core::vfs::temp_dir().join(format!("fdl-guides-{}", uuid::Uuid::new_v4()));
        let runs: Vec<_> = (0..4).map(|_| { let root = root.clone(); std::thread::spawn(move || super::initialize(&root, Language::En)) }).collect();
        for r in runs { r.join().unwrap().unwrap(); }
        let count = super::FILES.iter().filter(|(n, _)| super::is_doc(n)).count();
        assert!(count > 0);
        assert_eq!(docs(&root).len(), count);
        assert!(!root.join(".guides-pending").fs_exists());
        // A library with content is never reseeded.
        for p in docs(&root) { fdl_core::vfs::remove_file(p).unwrap(); }
        super::initialize(&root, Language::En).unwrap();
        assert_eq!(docs(&root).len(), 0);
        let _ = fdl_core::vfs::remove_dir_all(&root);
    }
}
