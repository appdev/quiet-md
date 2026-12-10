//! 导入 / 导出: 下载为 → PDF / Markdown (with the 导出 Markdown 设置
//! dialog), 打印, and 导入为文档 (the app menu): local Markdown
//! or DocxXML files picked straight away. The Word / PDF settings and
//! 打印选项 only choose what happens to comments, so they are left out.

use fdl_core::vfs::{PathExt as _, KindExt as _};
use crate::app::Workspace;
use crate::settings::display_title;
use crate::model::{Block, BlockKind, Document, RichText};
use crate::printing::{self, Job};
use crate::design::{Button, Dialog, scrim};
use crate::design::Pointer;
use crate::ui::ToastKind;
use gpui::*;
use std::path::{Path, PathBuf};

/// The open 导出 Markdown 设置 dialog: the page, and 所有内容 picked.
pub struct ExportMd {
    pub id: String,
    pub all: bool,
}

const MARKDOWN_EXTS: [&str; 6] = ["md", "markdown", "mdown", "mdx", "mark", "txt"];

/// What the header's 导入 menu picks.
#[derive(Clone, Copy)]
pub(crate) enum ImportKind { Markdown, Folder, SiYuan, DocxXml, Csv }

/// What a 导入 row does: a kind of file to pick, or the 从其他应用导入… panel.
#[derive(Clone, Copy)]
pub(crate) enum ImportPick { Kind(ImportKind), Apps }

/// The 导入 rows, in order: id, glyph, label, a second line, what it does.
pub(crate) fn import_list() -> Vec<(&'static str, &'static str, &'static str, Option<&'static str>, ImportPick)> {
    use crate::settings::tr;
    vec![
        // Everything here copies in; only the header's 添加文件夹 uses a folder where it is.
        ("import-md", "doc-md", tr("导入 Markdown 文件…", "Import Markdown Files…"), None, ImportPick::Kind(ImportKind::Markdown)),
        // 导入 and 添加文件夹 are easily taken for each other: this one says it copies
        ("import-folder", "folder", tr("导入文件夹…", "Import Folder…"), Some(tr("复制一份进来，原文件夹保持原样", "Copies it in; the original stays put")), ImportPick::Kind(ImportKind::Folder)),
        ("import-apps", "import", tr("从其他应用导入…", "Import from Another App…"), None, ImportPick::Apps),
        ("import-xml", "doc", tr("导入 DocxXML…", "Import DocxXML…"), None, ImportPick::Kind(ImportKind::DocxXml)),
        ("import-csv", "table-import", tr("从 CSV 新建数据库…", "New Database from CSV…"), None, ImportPick::Kind(ImportKind::Csv)),
    ]
}

/// 导入文件夹 refuses folders with more documents than this.
pub(crate) const IMPORT_FOLDER_LIMIT: usize = 2000;
/// Bigger files are not documents.
const IMPORT_FILE_LIMIT: u64 = 32 * 1024 * 1024;

/// What to do with a folder 导入文件夹 brought in (a drop puts it in its slot).
pub(crate) type AfterImport = Box<dyn FnOnce(&mut Workspace, &str)>;

/// The 从其他应用导入… panel while open: where its imports go (`import_items`' parent), and the
/// folders of other apps found on this computer (None while still looking).
pub(crate) struct ImportApps { parent: Option<String>, found: Option<Vec<crate::import_sources::Found>>, choose: Option<Choice> }

/// An Obsidian vault is still Obsidian's: the panel asks whether to use it where it is or copy it
/// (`Pick`: the vault is yet to be picked; `At`: this vault, found or picked through 导入文件夹…).
#[derive(Clone, PartialEq)]
pub(crate) enum Choice { Pick, At(PathBuf, String) }

/// What a background 导入文件夹 did.
/// `cloud`: what was skipped as only in iCloud (`Scanned::cloud`).
enum Imported { Empty { cloud: usize }, TooMany(usize), Done { top: Option<String>, failed: usize, cloud: usize, saved: anyhow::Result<()>, changes: Vec<crate::store::FileDelta>, listed: Listed } }

/// An import's writer once it is done, with its library listed there too (`Workspace::take_import`).
pub(crate) struct Listed { key: String, writer: crate::store::Store, entries: Vec<crate::store::Entry> }
impl Listed {
    fn of(key: String, mut writer: crate::store::Store) -> Self { let entries = writer.list(); Listed { key, writer, entries } }
}
struct ImportedFiles { brought: Brought, changes: Vec<crate::store::FileDelta> }

/// What `import_all` brought in: `made`, each file or folder made at the place, in order (`folder`:
/// made from a folder); `last`, the last document; `done`, documents in all; `bad`, a loose file
/// that could not be read; `failed`, documents inside folders that could not; `cloud`, those left
/// in iCloud; `empty`, folders with nothing to import; `too_many`, the documents when over the limit.
#[derive(Default)]
pub(crate) struct Brought { made: Vec<(String, bool)>, last: Option<String>, done: usize, bad: bool, failed: usize, cloud: usize, empty: usize, too_many: Option<usize> }

/// Files and folders dropped together into `parent`, as one import: a folder
/// with all it holds, as 导入文件夹 brings it (`scan_folder`), a file as
/// `import_file`. Imported one by one, the folders would wait behind the
/// files' file task and be lost, as was a level's contents dropped. Needs no window.
pub(crate) fn import_all(store: &mut crate::store::Store, paths: &[PathBuf], parent: Option<&str>) -> Brought {
    let mut b = Brought::default();
    let trees: Vec<Option<Option<Scanned>>> = paths.iter().map(|p| p.fs_is_dir().then(|| scan_folder(p, 0))).collect();
    let total = trees.iter().map(|t| match t { Some(t) => t.as_ref().map_or(0, |t| t.files), None => 1 }).sum::<usize>();
    if total > IMPORT_FOLDER_LIMIT { b.too_many = Some(total); return b; }
    for (p, t) in paths.iter().zip(trees) {
        match t {
            Some(Some(t)) if t.files > 0 => {
                b.cloud += t.cloud;
                let before = b.failed;
                if let Some(id) = import_tree(store, &t, parent, &mut b.failed) { b.made.push((id, true)); }
                b.done += t.files.saturating_sub(b.failed - before);
            }
            Some(t) => { b.cloud += t.map_or(0, |t| t.cloud); b.empty += 1; }
            None => match import_file(store, p, parent) { Ok(id) => { b.made.push((id.clone(), false)); b.last = Some(id); b.done += 1 } Err(_) => b.bad = true },
        }
    }
    b
}

/// What `import_paths_then` does with what it made, once it is in (a drop puts it in its slot).
pub(crate) type AfterImports = Box<dyn FnOnce(&mut Workspace, &[String])>;

/// A folder to import: its documents and the sub-folders that hold some;
/// `cloud`: the documents and folders under it left out as only in iCloud.
pub(crate) struct Scanned { pub(crate) name: String, dir: PathBuf, dirs: Vec<Scanned>, docs: Vec<PathBuf>, pub(crate) files: usize, pub(crate) cloud: usize }

/// Markdown and DocxXML files under `dir`, by name; hidden folders,
/// dependency folders and symlinks are skipped, and so is what is only in
/// iCloud (`cloud_only`), without starting its download.
pub(crate) fn scan_folder(dir: &Path, depth: usize) -> Option<Scanned> {
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let mut t = Scanned { name, dir: dir.to_path_buf(), dirs: vec![], docs: vec![], files: 0, cloud: 0 };
    if cloud_only(dir) { t.cloud = 1; return Some(t); }
    if depth > 32 { return Some(t); }
    let mut items: Vec<_> = fdl_core::vfs::read_dir(dir).ok()?.flatten().collect();
    items.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in items {
        let p = e.path();
        let n = e.file_name().to_string_lossy().into_owned();
        let Ok(ft) = e.file_type() else { continue };
        if n.starts_with('.') || ft.is_symlink() {
            // An older macOS's stand-in for a note left in iCloud: `.Note.md.icloud`.
            if n.strip_prefix('.').and_then(|n| n.strip_suffix(".icloud")).is_some_and(|n| importable(Path::new(n))) { t.cloud += 1; }
            continue;
        }
        if ft.fs_is_dir() {
            if matches!(n.as_str(), "node_modules" | "target") { continue; }
            if let Some(sub) = scan_folder(&p, depth + 1) {
                t.cloud += sub.cloud;
                if sub.files > 0 { t.files += sub.files; t.dirs.push(sub); }
            }
        } else if importable(&p) {
            if cloud_only(&p) { t.cloud += 1; continue; }
            t.docs.push(p);
            t.files += 1;
        }
        if t.files > IMPORT_FOLDER_LIMIT { break; }
    }
    Some(t)
}

fn importable(p: &Path) -> bool { crate::local_files::is_markdown_path(p) || p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) }

/// Kept only in iCloud (or another File Provider): 优化存储 took the file or
/// folder off this Mac (#352) and reading it would start a download, which
/// can take hours. SF_DATALESS (<sys/stat.h>) says so without reading.
#[cfg(target_os = "macos")]
fn cloud_only(p: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.st_flags() & 0x4000_0000 != 0)
}
#[cfg(not(target_os = "macos"))]
fn cloud_only(_: &Path) -> bool { false }

/// While alive, files only in iCloud fail to read on this thread instead of
/// downloading: around reading what a folder import brings in (a note's
/// pictures, the vault's settings), never around the library's own files.
struct NoCloudDownloads { #[cfg(target_os = "macos")] was: i32 }

// <sys/resource.h>: IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF.
#[cfg(target_os = "macos")]
const DATALESS: i32 = 3;
#[cfg(target_os = "macos")]
const THREAD: i32 = 1;
#[cfg(target_os = "macos")]
const OFF: i32 = 1;
#[cfg(target_os = "macos")]
unsafe extern "C" { fn getiopolicy_np(iotype: i32, scope: i32) -> i32; fn setiopolicy_np(iotype: i32, scope: i32, policy: i32) -> i32; }

impl NoCloudDownloads {
    #[cfg(target_os = "macos")]
    fn new() -> Self {
        let was = unsafe { getiopolicy_np(DATALESS, THREAD) };
        unsafe { setiopolicy_np(DATALESS, THREAD, OFF) };
        Self { was }
    }
    #[cfg(not(target_os = "macos"))]
    fn new() -> Self { Self {} }
}

#[cfg(target_os = "macos")]
impl Drop for NoCloudDownloads {
    fn drop(&mut self) { if self.was >= 0 { unsafe { setiopolicy_np(DATALESS, THREAD, self.was) }; } }
}

/// A Markdown file as a new Markdown document inside `parent`; `root`: the
/// folder being imported, where `![[picture.png]]` embeds are also looked up.
pub(crate) fn import_markdown(store: &mut crate::store::Store, path: &Path, root: Option<&Path>, parent: Option<&str>) -> anyhow::Result<String> {
    let (doc, front) = read_markdown(path, root, &crate::store::Store::assets_in(store.top_dir()))?;
    store.create_markdown_in(&doc, &front, parent)
}

/// `import_markdown`'s document and front matter, its pictures copied into
/// `assets` (the importing library's: not whichever is in front meanwhile).
fn read_markdown(path: &Path, root: Option<&Path>, assets: &Path) -> anyhow::Result<(Document, String)> {
    let bytes = crate::store::read_bounded(path, IMPORT_FILE_LIMIT)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    // Markdown 思源 exported: its attribute lists, references, tags and embeds become plain Markdown.
    let siyuan = fdl_core::siyuan::markdown_text(text);
    let text = siyuan.as_deref().unwrap_or(text);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().trim().to_string();
    let mut doc = crate::markdown::parse_file(text, &stem, path.parent());
    if let Some(dir) = path.parent() { crate::markdown::wiki_images(&mut doc.blocks, dir, root); assets_above(&mut doc.blocks, dir, root); }
    crate::editor::image::localize_images_in(assets, &mut doc.blocks);
    if doc.blocks.is_empty() { doc.blocks.push(Block::text("")); }
    Ok((doc, crate::markdown::front_matter(text).0.to_string()))
}

/// Pictures at `assets/…` that are not beside the file: 思源 exports a
/// notebook's pages in folders and its pictures once, in `assets/` at the
/// top. Looked up in the folders above, up to `root` (the folder being
/// imported; one level for a lone file).
fn assets_above(blocks: &mut [Block], dir: &Path, root: Option<&Path>) {
    for b in blocks.iter_mut() {
        assets_above(&mut b.children, dir, root);
        if let BlockKind::Table(t) = &mut b.kind { for c in t.rows.iter_mut().flatten() { assets_above(&mut c.blocks, dir, root); } }
        let BlockKind::Image { src, .. } = &mut b.kind else { continue };
        let Some(rest) = Path::new(src.as_str()).strip_prefix(dir.join("assets")).ok().map(Path::to_path_buf) else { continue };
        if Path::new(src.as_str()).fs_exists() { continue }
        let top = root.unwrap_or_else(|| dir.parent().unwrap_or(dir));
        if let Some(found) = dir.ancestors().skip(1).take_while(|d| d.starts_with(top)).map(|d| d.join("assets").join(&rest)).find(|p| p.fs_is_file()) {
            *src = found.to_string_lossy().to_string();
        }
    }
}

/// One scanned folder as a library folder under `parent`; its id. Needs no
/// window, so it can run on a background thread.
pub(crate) fn import_tree(store: &mut crate::store::Store, t: &Scanned, parent: Option<&str>, failed: &mut usize) -> Option<String> {
    tree(store, t, &t.dir, parent, failed)
}

fn tree(store: &mut crate::store::Store, t: &Scanned, root: &Path, parent: Option<&str>, failed: &mut usize) -> Option<String> {
    let id = match store.create_folder(&t.name, parent) {
        Ok(id) => id,
        Err(_) => { *failed += t.files; return None; }
    };
    // In the folder's order, as its documents are: made together, unplaced
    // folders would fall back to random ids.
    if parent.is_some() { let _ = store.set_parent(&id, parent); }
    // Made when the folder was, else when the first file in it was.
    if let Some(made) = fdl_core::vfs::made_time(&t.dir).or_else(|| first_made(t)) { let _ = store.update_meta(&id, |m| m.created = made); }
    for sub in &t.dirs { tree(store, sub, root, Some(&id), failed); }
    for p in &t.docs {
        let made = if crate::local_files::is_markdown_path(p) {
            let read = { let _local = NoCloudDownloads::new(); read_markdown(p, Some(root), &crate::store::Store::assets_in(store.top_dir())) };
            read.and_then(|(doc, front)| store.create_markdown_in(&doc, &front, Some(&id)))
        } else { store.import_into(p, Some(&id)) };
        match made { Ok(doc) => keep_times(store, &doc, p), Err(_) => *failed += 1 }
    }
    Some(id)
}

/// One file (导入, a drop) as a new document in folder `parent`, with the file's times.
pub(crate) fn import_file(store: &mut crate::store::Store, p: &Path, parent: Option<&str>) -> anyhow::Result<String> {
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
    let id = match ext.as_str() {
        _ if crate::local_files::is_markdown_path(p) => import_markdown(store, p, None, parent),
        e if MARKDOWN_EXTS.contains(&e) => markdown_document(p, &crate::store::Store::assets_in(store.top_dir())).map_err(anyhow::Error::from).and_then(|doc| store.create_from_in(&doc, parent)),
        "xml" => store.import_into(p, parent),
        "csv" | "tsv" => import_csv(store, p, parent),
        _ => Err(anyhow::anyhow!("文件格式不支持")),
    }?;
    keep_times(store, &id, p);
    Ok(id)
}

/// The document `id` just made from file `src` keeps its times: those its
/// Markdown front matter gives (`markdown::front_matter_times`), else the
/// file's (`vfs::file_times`); its own file is changed then too. With
/// neither it keeps the import's time.
pub(crate) fn keep_times(store: &mut crate::store::Store, id: &str, src: &Path) {
    let front = if store.is_markdown(id) { crate::markdown::front_matter_times(&store.front_matter_of(id)) } else { (None, None) };
    // A page 思源 exported keeps its times in its own attribute list, which the import took out.
    let front = match front {
        (None, None) if crate::local_files::is_markdown_path(src) => crate::store::read_bounded(src, IMPORT_FILE_LIMIT).map(|b| fdl_core::siyuan::markdown_times(&String::from_utf8_lossy(&b))).unwrap_or_default(),
        f => f,
    };
    let Some((made, changed)) = times(fdl_core::vfs::file_times(src), front) else { return };
    if let Some(p) = store.file_path(id) { let _ = fdl_core::vfs::set_modified(&p, changed); }
    let _ = store.update_meta(id, |m| { m.created = made; m.modified = changed; });
}

/// Made and changed from the file's times and the front matter's, which
/// win where they parse. Never changed before made: a file made after its
/// last change (a copy) was made then; a page whose front matter says it
/// was made later than its file or front matter says it changed, changed then.
fn times(file: Option<(u64, u64)>, (made, changed): (Option<u64>, Option<u64>)) -> Option<(u64, u64)> {
    if file.is_none() && made.is_none() && changed.is_none() { return None; }
    let now = fdl_core::time::now();
    let (file_made, file_changed) = file.unwrap_or((now, now));
    let changed = changed.unwrap_or(file_changed);
    let made = made.unwrap_or(file_made.min(changed));
    Some((made, changed.max(made)))
}

/// When the first file a scanned folder holds was made, at any depth.
fn first_made(t: &Scanned) -> Option<u64> {
    t.docs.iter().filter_map(|p| fdl_core::vfs::file_times(p).map(|(made, _)| made)).chain(t.dirs.iter().filter_map(first_made)).min()
}

/// What a folder import left behind, for its toast.
pub(crate) fn import_problems(failed: usize, cloud: usize) -> Option<String> {
    let failed = (failed > 0).then(|| crate::localized_count!(failed, "{failed} 个文件导入失败", "{failed} file failed to import", "{failed} files failed to import"));
    let parts: Vec<String> = failed.into_iter().chain((cloud > 0).then(|| cloud_skipped(cloud))).collect();
    (!parts.is_empty()).then(|| parts.join(crate::settings::tr("；", "; ")))
}

fn cloud_skipped(cloud: usize) -> String {
    crate::localized_count!(cloud, "已跳过 {cloud} 个仅在 iCloud 中的项目，在访达中下载后可再导入",
        "Skipped {cloud} item kept only in iCloud; download it in Finder to import it",
        "Skipped {cloud} items kept only in iCloud; download them in Finder to import them")
}

fn downloads() -> PathBuf {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default()
}

/// Where to save `name`: the system save panel (Downloads first), or a
/// scripted answer.
pub(crate) fn save_path(name: &str, cx: &mut App) -> impl std::future::Future<Output = Option<PathBuf>> + use<> {
    let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
    let prompt = picked.is_none().then(|| cx.prompt_for_new_path(&downloads(), Some(name)));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

/// Markdown and DocxXML files to import: the system open panel, or a
/// scripted answer.
fn open_paths(cx: &mut App) -> impl std::future::Future<Output = Option<Vec<PathBuf>>> + use<> {
    let picked = crate::devtools::take_pick();
    let extensions = Some(MARKDOWN_EXTS.iter().chain(&["xml", "csv", "tsv"]).map(|e| SharedString::from(*e)).collect());
    let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(crate::settings::text("导入").into()), extensions }));
    async move {
        match prompt {
            Some(p) => p.await.ok().and_then(Result::ok).flatten(),
            None => picked,
        }
    }
}

/// A CSV or TSV file, imported as a 数据库 (only while they are offered).
/// A 思源笔记 export (`.sy.zip`): a drop brings it in through `import_siyuan`, as a workspace or notebook folder.
pub(crate) fn is_siyuan_zip(p: &Path) -> bool { p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().ends_with(".sy.zip")) }

pub(crate) fn is_csv_path(p: &Path) -> bool { p.extension().is_some_and(|x| x.eq_ignore_ascii_case("csv") || x.eq_ignore_ascii_case("tsv")) }

/// A CSV or TSV file as a new 数据库 file named after it: the first row
/// names the columns, each column's type is guessed from its cells.
pub(crate) fn import_csv(store: &mut crate::store::Store, path: &Path, parent: Option<&str>) -> anyhow::Result<String> {
    let bytes = crate::store::read_bounded(path, IMPORT_FILE_LIMIT)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let name = path.file_stem().and_then(|s| s.to_str()).filter(|s| !s.trim().is_empty()).unwrap_or(crate::settings::text("未命名数据库"));
    let mut base = crate::table::Base::default();
    let t = crate::table::csv::import(&mut base, name, text);
    base.tables.push(t);
    // The web build has no 数据表 (no SQLite).
    #[cfg(all(target_family = "wasm", not(feature = "web-library")))]
    { let _ = (store, parent); anyhow::bail!("数据表 isn't available here") }
    #[cfg(any(not(target_family = "wasm"), feature = "web-library"))]
    store.create_table_in(name, &base, parent)
}

/// The page title as a file name.
fn file_name(doc: &Document) -> String {
    display_title(&doc.title.text).replace(['/', ':', '\\'], "_")
}

/// The modal mask (the window dimmed) and its dialog.
fn mask(id: &'static str, dialog: impl IntoElement, close: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static, cx: &mut Context<Workspace>) -> AnyElement {
    deferred(
        scrim()
            .id(id)
            .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, _, cx| close(w, cx)))
            .child(dialog),
    )
    .with_priority(3)
    .into_any_element()
}

/// The radio: `design::Radio`.
pub(crate) fn radio(on: bool) -> crate::design::Radio { crate::design::Radio::new(on) }

/// Percent-escapes in a Markdown link (`%20` and friends).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Relative and `file://` image links of an imported file, made absolute.
fn resolve_images(blocks: &mut [Block], base: &Path) {
    for b in blocks.iter_mut() {
        resolve_images(&mut b.children, base);
        if let BlockKind::Table(t) = &mut b.kind {
            for cell in t.rows.iter_mut().flatten() {
                resolve_images(&mut cell.blocks, base);
            }
        }
        let BlockKind::Image { src, .. } = &mut b.kind else { continue };
        if src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:") {
            continue;
        }
        let path = match crate::markdown::file_url(src) {
            Some(p) => p,
            None => crate::markdown::found_source(src, |s| base.join(percent_decode(s))),
        };
        *src = path.to_string_lossy().to_string();
    }
}

/// A Markdown / TXT file as a page: titled after the file, its leading
/// `# 标题` dropped when it repeats the name; its pictures copied into `assets`.
pub fn markdown_document(path: &Path, assets: &Path) -> std::io::Result<Document> {
    let bytes = fdl_core::vfs::read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}');
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().trim().to_string();
    let off = crate::paste::Off { file: true, ..Default::default() };
    let mut blocks = crate::paste::markdown_to_blocks(text, off);
    if blocks.first().is_some_and(|b| matches!(b.kind, BlockKind::Heading { level: 1, .. }) && b.text.text.trim() == stem) {
        blocks.remove(0);
    }
    if let Some(dir) = path.parent() {
        resolve_images(&mut blocks, dir);
        crate::markdown::wiki_images(&mut blocks, dir, None);
    }
    crate::editor::image::localize_images_in(assets, &mut blocks);
    if blocks.is_empty() {
        blocks.push(Block::text(""));
    }
    Ok(Document { title: RichText::plain(stem), icon: None, cover: None, blocks, props: None, comments: vec![] })
}

impl Workspace {
    fn close_menus(&mut self) {
        self.doc_menu = false;
        self.doc_sub = None;
        self.row_menu = None;
    }

    /// Titles of `id`'s child pages, for its 子页面列表 blocks.
    fn sub_page_titles(&self, id: &str) -> Vec<String> {
        crate::tree::Tree::new(&self.entries).children(Some(id)).iter().map(|e| e.title.clone()).collect()
    }

    /// 下载为 → Markdown: the 导出 Markdown 设置 first.
    pub fn open_export_md(&mut self, id: &str, cx: &mut Context<Self>) {
        self.close_menus();
        self.export_md = Some(ExportMd { id: id.to_string(), all: false });
        cx.notify();
    }

    /// 导出: the .md where the user picks; 所有内容 copies local images into
    /// `<name>.assets` beside it.
    fn export_markdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ExportMd { id, all }) = self.export_md.take() else { return };
        cx.notify();
        let Some(doc) = self.doc_of(&id, cx) else { return };
        let subs = self.sub_page_titles(&id);
        let path = save_path(&format!("{}.md", file_name(&doc)), cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = path.await else { return };
            let written = crate::markdown::export_to(&doc, &path, &subs, all, &crate::store::Store::active_dir());
            let missing = *written.as_ref().unwrap_or(&0);
            if written.is_err() {
                let _ = this.update(cx, |w, cx| w.show_toast_kind(ToastKind::Error, crate::settings::text("导出失败，请重试"), cx));
            } else if missing > 0 {
                let _ = this.update(cx, |w, cx| w.show_toast_kind(ToastKind::Error, &crate::localized_count!(missing, "已导出，{missing} 个图片或附件复制失败", "Exported; {missing} image or attachment failed to copy", "Exported; {missing} images or attachments failed to copy"), cx));
            }
        })
        .detach();
    }

    /// 下载为 → PDF: the page laid out on A4 by WebKit, saved where the user picks.
    pub fn export_pdf(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        if !printing::SUPPORTED {
            self.show_toast_kind(ToastKind::Error, crate::settings::tr("打印和导出 PDF 需要 macOS 或 Windows", "Printing and PDF export need macOS or Windows"), cx);
            return;
        }
        cx.notify();
        let Some(doc) = self.doc_of(id, cx) else { return };
        let subs = self.sub_page_titles(id);
        let name = file_name(&doc);
        let path = save_path(&format!("{name}.pdf"), cx);
        let view = printing::parent_of(window);
        cx.spawn_in(window, async move |this, cx| {
            let Some(mut path) = path.await else { return };
            // The save panel lets the name lose its `.pdf`; add it back, but never
            // replace a file the panel didn't ask about.
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                let mut p = path.into_os_string();
                p.push(".pdf");
                path = PathBuf::from(p);
                if path.fs_exists() {
                    let msg = crate::localized_format!("已有同名文件：{}", "A file with this name already exists: {}", path.display());
                    let _ = this.update(cx, |w, cx| w.show_toast_kind(ToastKind::Error, &msg, cx));
                    return;
                }
            }
            let _ = this.update(cx, |w, cx| w.show_toast_kind(ToastKind::Info, crate::settings::text("正在导出文档"), cx));
            let style = crate::themes::active();
            let html = crate::html::to_html(&doc, &crate::html::Options { sub_pages: &subs, style });
            let _ = fdl_core::vfs::remove_file(&path);
            let res = printing::run(html, name, Job::Pdf(path.clone()), view, cx).await;
            let ok = matches!(res, Ok(true)) && path.fs_is_file();
            let _ = this.update(cx, |w, cx| {
                if ok {
                    w.dismiss_progress(crate::settings::text("正在导出文档"), cx);
                } else {
                    w.show_toast_kind(ToastKind::Error, crate::settings::text("导出失败，请重试"), cx);
                }
            });
        })
        .detach();
    }

    /// 打印: the system print panel over the same A4 layout as PDF.
    pub fn print_doc(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        if !printing::SUPPORTED {
            self.show_toast_kind(ToastKind::Error, crate::settings::tr("打印和导出 PDF 需要 macOS 或 Windows", "Printing and PDF export need macOS or Windows"), cx);
            return;
        }
        let Some(doc) = self.doc_of(id, cx) else { return };
        let subs = self.sub_page_titles(id);
        let name = file_name(&doc);
        let html = crate::html::to_html(&doc, &crate::html::Options { sub_pages: &subs, style: crate::themes::active() });
        let view = printing::parent_of(window);
        self.show_toast_kind(ToastKind::Info, crate::settings::text("文档打印中"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let res = printing::run(html, name, Job::Print, view, cx).await;
            let _ = this.update(cx, |w, cx| match res {
                Ok(_) => w.dismiss_progress(crate::settings::text("文档打印中"), cx),
                Err(e) => w.show_toast_kind(ToastKind::Error, &e, cx),
            });
        })
        .detach();
    }

    /// 上传 / 导入为文档: pick Markdown or DocxXML files, each becoming a
    /// document; the last one opens.
    pub fn open_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        if self.still_loading(cx) { return }
        cx.notify();
        let paths = open_paths(cx);
        cx.spawn_in(window, async move |this, cx| {
            let Some(paths) = paths.await else { return };
            let _ = this.update_in(cx, |w, window, cx| w.import_paths(&paths, None, true, window, cx));
        })
        .detach();
    }

    /// Import files into `parent` (a folder; None: the top of 我的文档); with
    /// `open`, the last one opens (a drop on a list stays on the list).
    pub(crate) fn import_paths(&mut self, paths: &[PathBuf], parent: Option<String>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.import_paths_then(paths, parent, open, None, window, cx)
    }

    /// `import_paths` of files and folders, then `then` with what came in at `parent`.
    /// A lone folder is 导入文件夹's (its own messages); with files beside it, all in one import (`import_all`).
    pub(crate) fn import_paths_then(&mut self, paths: &[PathBuf], parent: Option<String>, open: bool, then: Option<AfterImports>, window: &mut Window, cx: &mut Context<Self>) {
        // 思源笔记 (a workspace, a notebook folder, a .sy.zip): its own import, with its report.
        if let [p] = paths && fdl_core::siyuan::recognizes(p) { return self.import_siyuan(p, parent, window, cx); }
        let paths: Vec<PathBuf> = paths.iter().filter(|p| !is_siyuan_zip(p)).cloned().collect();
        let paths = paths.as_slice();
        if paths.is_empty() { return; }
        if let [dir] = paths && dir.fs_is_dir() {
            let then = then.map(|t| Box::new(move |w: &mut Workspace, id: &str| t(w, &[id.to_string()])) as AfterImport);
            return self.import_folder_then(dir, parent, open, then, window, cx);
        }
        if self.store.file_task_busy() || self.file_history.busy { return; }
        // Behind a rename or move on its way: the folder it goes into may be the one moving.
        if self.tree_writes_pending() {
            let (later, into) = (paths.to_vec(), parent.clone());
            self.after_tree_writes(move |w, window, cx| w.import_paths_then(&later, into, open, then, window, cx));
            return;
        }
        let held = std::rc::Rc::new(std::cell::Cell::new(then));
        let (again, retry, later) = (paths.to_vec(), parent.clone(), held.clone());
        if !self.save_before(cx, move |w, window, cx| w.import_paths_then(&again, retry.clone(), open, later.take(), window, cx)) {
            return;
        }
        let then = held.take();
        let Some((key, mut writer)) = self.store.tree_writer(parent.as_deref()) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let place = self.place_name(parent.as_deref());
        let parent = self.store.real_parent(parent.as_deref()).map(str::to_string);
        let paths = paths.to_vec();
        let task = cx.background_executor().spawn(async move {
            let journal = writer.track_file_changes();
            let batch = writer.begin_batch().is_ok();
            let mut brought = import_all(&mut writer, &paths, parent.as_deref());
            if batch && writer.end_batch().is_err() { brought.bad = true; }
            (ImportedFiles { brought, changes: journal.take() }, Listed::of(key, writer))
        });
        self.show_toast_kind(ToastKind::Info, crate::settings::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let (imported, listed) = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| {
                w.take_import(listed, cx);
                w.remember_file_changes(imported.changes, crate::settings::tr("导入", "Import"));
                let b = imported.brought;
                let made: Vec<String> = b.made.iter().map(|(id, _)| id.clone()).collect();
                if let Some(then) = then { then(w, &made); }
                for (id, _) in b.made.iter().filter(|(_, folder)| *folder) { w.reveal_in_tree(id); }
                // The last document, else the last folder.
                if let Some(id) = b.last.clone().or_else(|| made.last().cloned()).filter(|_| open) { w.reveal_in_tree(&id); w.open(&id, window, cx); }
                if let Some(files) = b.too_many {
                    w.show_toast_kind(ToastKind::Error, &crate::localized_format!("共有 {} 个文件，一次最多导入 {} 个", "There are {} files; up to {} can be imported at once", files, IMPORT_FOLDER_LIMIT), cx);
                } else if b.bad { w.show_toast_kind(ToastKind::Error, crate::settings::text("导入失败，请检查文件格式"), cx); }
                else if let Some(msg) = import_problems(b.failed, b.cloud) { w.show_toast_kind(ToastKind::Error, &msg, cx); }
                else if b.done == 0 && b.empty > 0 { w.show_toast_kind(ToastKind::Error, crate::settings::tr("请选含有 Markdown 或 XML 文件的文件夹", "Pick a folder with Markdown or XML files"), cx); }
                // 导入 copies: say into where, and that the originals stay as they were.
                else { w.show_toast_with(crate::design::Toast::new(ToastKind::Success, crate::localized_count!(b.done, "已复制 {} 个文件到「{}」", "Copied {} file into “{}”", "Copied {} files into “{}”", b.done, place))
                    .description(crate::settings::tr("原文件保持原样", "The originals stay as they were")), cx); }
                cx.notify();
            });
        }).detach();
    }

    /// 导入 (a folder's "+", the app menu): what it imports goes
    /// into the folder shown, or the top of 我的文档.
    pub(crate) fn open_import_kind(&mut self, kind: ImportKind, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_import_kind_asking(kind, parent, true, window, cx)
    }

    /// `open_import_kind`; `ask`: a folder picked that is an Obsidian vault asks first (not when that was just answered).
    fn open_import_kind_asking(&mut self, kind: ImportKind, parent: Option<String>, ask: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        cx.notify();
        let picked = crate::devtools::take_pick();
        let (folders, extensions): (bool, &[&str]) = match kind {
            ImportKind::Markdown => (false, &["md", "markdown", "mdown", "mdx"]),
            ImportKind::Folder => (true, &[]),
            // A workspace or notebook folder, or a `.sy.zip`.
            ImportKind::SiYuan => (true, &["zip"]),
            ImportKind::DocxXml => (false, &["xml"]),
            ImportKind::Csv => (false, &["csv", "tsv"]),
        };
        let options = PathPromptOptions {
            files: !folders || !extensions.is_empty(), directories: folders, multiple: !folders,
            // The confirm button says where the copy goes.
            prompt: Some(crate::localized_format!("导入到「{}」", "Import into “{}”", self.place_name(parent.as_deref())).into()),
            extensions: (!extensions.is_empty()).then(|| extensions.iter().map(|e| SharedString::from(*e)).collect()),
        };
        let prompt = picked.is_none().then(|| cx.prompt_for_paths(options));
        cx.spawn_in(window, async move |this, cx| {
            let paths = match prompt {
                Some(p) => p.await.ok().and_then(Result::ok).flatten(),
                None => picked,
            };
            let Some(paths) = paths.filter(|p| !p.is_empty()) else { return };
            let _ = this.update_in(cx, |w, window, cx| match kind {
                // An Obsidian vault: ask first, open where it is or copy (the 从其他应用导入 panel).
                ImportKind::Folder if ask && paths[0].join(".obsidian").is_dir() => {
                    let name = paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    w.open_import_apps(parent.clone(), window, cx);
                    if let Some(a) = w.import_apps.as_mut() { a.choose = Some(Choice::At(paths[0].clone(), name)); }
                }
                ImportKind::Folder => w.import_folder(&paths[0], parent.clone(), true, window, cx),
                ImportKind::SiYuan => w.import_siyuan(&paths[0], parent.clone(), window, cx),
                _ => w.import_paths(&paths, parent.clone(), true, window, cx),
            });
        })
        .detach();
    }

    /// 从其他应用导入…: the panel listing the apps notes come in from, and their folders found
    /// on this computer, which are looked for meanwhile. What it imports goes into `parent`.
    pub(crate) fn open_import_apps(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        self.import_apps = Some(ImportApps { parent, found: None, choose: None });
        // Never a folder already open here, nor one around or inside it.
        let skip: Vec<PathBuf> = self.store.top_folders().into_iter().map(|(_, _, p, _)| p).collect();
        cx.spawn_in(window, async move |this, cx| {
            let found = cx.background_executor().spawn(async move { crate::import_sources::discover(&skip) }).await;
            let _ = this.update(cx, |w, cx| if let Some(a) = w.import_apps.as_mut() { a.found = Some(found); cx.notify(); });
        }).detach();
        cx.notify();
    }

    fn close_import_apps(&mut self, cx: &mut Context<Self>) { self.import_apps = None; cx.notify(); }

    /// An app picked in the panel: its own file picker, then its import.
    fn import_from_source(&mut self, source: crate::import_sources::Source, window: &mut Window, cx: &mut Context<Self>) {
        // Obsidian: first, where it is or a copy.
        if source == crate::import_sources::Source::Obsidian { return self.toggle_choice(Choice::Pick, cx) }
        let Some(apps) = self.import_apps.take() else { return };
        self.open_import_kind(source.kind(), apps.parent, window, cx);
    }

    /// A found folder picked in the panel: straight in, under the name it showed.
    fn import_found(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = self.import_apps.as_ref().and_then(|a| a.found.as_ref()).and_then(|f| f.get(i)).filter(|f| f.source() == crate::import_sources::Source::Obsidian) {
            return self.toggle_choice(Choice::At(f.path.clone(), f.name.clone()), cx);
        }
        let Some(apps) = self.import_apps.take() else { return };
        let Some(f) = apps.found.and_then(|f| f.into_iter().nth(i)) else { return cx.notify() };
        match f.source().kind() {
            ImportKind::SiYuan => self.import_siyuan(&f.path, apps.parent, window, cx),
            _ => self.import_folder_as(&f.path, Some(f.name), apps.parent, true, None, window, cx),
        }
        cx.notify();
    }

    fn toggle_choice(&mut self, c: Choice, cx: &mut Context<Self>) {
        if let Some(a) = self.import_apps.as_mut() { a.choose = if a.choose.as_ref() == Some(&c) { None } else { Some(c) }; }
        cx.notify();
    }

    /// The vault asked about: used where it is (打开, recommended: Obsidian goes on using it), or copied in (导入).
    fn choose_vault(&mut self, in_place: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(apps) = self.import_apps.take() else { return };
        match (apps.choose, in_place) {
            (Some(Choice::Pick), true) => self.open_folder_dialog(window, cx),
            (Some(Choice::Pick), false) => self.open_import_kind_asking(ImportKind::Folder, apps.parent, false, window, cx),
            (Some(Choice::At(p, _)), true) => self.add_folders(&[p], window, cx),
            (Some(Choice::At(p, name)), false) => self.import_folder_as(&p, Some(name), apps.parent, true, None, window, cx),
            (None, _) => {}
        }
        cx.notify();
    }

    /// What 原位打开 and 导入一份副本 do, as two rows under the vault they are about.
    fn vault_rows(&self, place: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        use crate::design::MenuItem;
        vec![
            MenuItem::new("vault-in-place").icon("folder").label(crate::settings::tr("原位打开（推荐）", "Open where it is (recommended)"))
                .description(crate::settings::tr("和 Obsidian 共用同一份文件", "Shared with Obsidian"))
                .ml(px(24.)).on_click(cx.listener(|w, _, window, cx| w.choose_vault(true, window, cx))).into_any_element(),
            MenuItem::new("vault-copy").icon("copy").label(crate::settings::tr("导入一份副本", "Import a copy"))
                .description(crate::localized_format!("复制到「{}」", "Copies into “{}”", place))
                .ml(px(24.)).on_click(cx.listener(|w, _, window, cx| w.choose_vault(false, window, cx))).into_any_element(),
        ]
    }

    /// Where an import into `parent` lands, by name (None: the top-level folder in front).
    pub(crate) fn place_name(&self, parent: Option<&str>) -> String {
        match parent {
            Some(p) => self.entries.iter().find(|e| e.id == p).map(|e| if crate::shared_store::top_of_row(&e.id).is_some() { self.folder_name(&e.top) } else { crate::settings::display_title(&e.title) }).unwrap_or_default(),
            None => self.front_top_name(),
        }
    }

    /// The 从其他应用导入… panel (`Dialog`): each app with what to pick, then what was found here.
    pub(crate) fn render_import_apps(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::design::{MenuItem, MenuLabel};
        use crate::import_sources::Source;
        let apps = self.import_apps.as_ref()?;
        let chevron = || crate::design::icon("chevron-right", 16., crate::design::color::muted_foreground());
        let place = self.place_name(apps.parent.as_deref());
        let mut sources: Vec<AnyElement> = vec![];
        for s in Source::ALL {
            sources.push(MenuItem::new(SharedString::from(format!("import-app-{}", s.key()))).icon(s.icon()).label(s.name()).description(s.hint())
                .child(chevron()).on_click(cx.listener(move |w, _, window, cx| w.import_from_source(s, window, cx))).into_any_element());
            if s == Source::Obsidian && apps.choose == Some(Choice::Pick) { sources.extend(self.vault_rows(&place, cx)); }
        }
        // A vault picked through 导入文件夹… and not among those found: asked about above the list.
        let asked = match &apps.choose { Some(Choice::At(p, name)) if !apps.found.as_ref().is_some_and(|f| f.iter().any(|f| &f.path == p)) => Some(name.clone()), _ => None };
        let asked = asked.map(|name| crate::table::style::inset_list("import-vault-ask")
            .child(MenuLabel::new(crate::localized_format!("「{}」是一个 Obsidian 库", "“{}” is an Obsidian vault", name)))
            .children(self.vault_rows(&place, cx)));
        let found = apps.found.as_ref().filter(|f| !f.is_empty()).map(|found| {
            // the shared scrollbar in its own lane, as the table's inset lists keep it
            crate::design::scroll::make_room(crate::table::style::inset_list("import-found-list").max_h(px(220.)).overflow_y_scroll().track_scroll(&crate::design::scroll::handle("import-found-list")), "import-found-list", crate::design::menu::PAD)
                .child(MenuLabel::new(crate::settings::tr("在这台电脑上找到", "Found on this computer")))
                .children(found.iter().enumerate().flat_map(|(i, f)| {
                    let row = MenuItem::new(("import-found", i)).icon(f.source().icon()).label(f.title()).description(f.desc())
                        .child(chevron()).on_click(cx.listener(move |w, _, window, cx| w.import_found(i, window, cx))).into_any_element();
                    let open = matches!(&apps.choose, Some(Choice::At(p, _)) if *p == f.path);
                    std::iter::once(row).chain(if open { self.vault_rows(&place, cx) } else { vec![] })
                }).collect::<Vec<_>>())
                .child(crate::design::scroll::bar("import-found-list", &crate::design::scroll::handle("import-found-list"), crate::design::geo().menu_r))
        });
        let ws = cx.entity().downgrade();
        let dialog = Dialog::new("import-apps")
            .keys(&self.dialog_focus, move |_, cx| { let _ = ws.update(cx, |w, cx| w.close_import_apps(cx)); }, None::<fn(&mut Window, &mut App)>)
            .relative()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(crate::settings::tr("从其他应用导入", "Import from Another App"))
            .description(crate::localized_format!("笔记来自哪个应用？导入的是副本，放进「{}」，原来的文件不会被改动。", "Which app are your notes in? Imports are copies, put in “{}”; your files stay as they are.", place))
            .closable(cx.listener(|w, _, _, cx| w.close_import_apps(cx)))
            .children(asked)
            .child(crate::table::style::inset_list("import-app-list").children(sources))
            .children(found);
        Some(deferred(scrim().id("import-apps-mask").on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| w.close_import_apps(cx))).child(dialog))
            .with_priority(3).into_any_element())
    }

    /// The 导入 rows, bringing things into `parent` (None: the top-level folder in front): the 导入 submenu
    /// of every 新建 menu.
    pub(crate) fn import_items(&self, parent: Option<String>, cx: &mut Context<Self>) -> Vec<crate::design::MenuItem> {
        import_list().into_iter().map(|(id, glyph, label, desc, pick)| {
            let parent = parent.clone();
            let row = crate::design::MenuItem::new(id).icon(glyph).label(label);
            match desc { Some(d) => row.description(d), None => row }.on_click(cx.listener(move |w, _, window, cx| w.run_import(pick, parent.clone(), window, cx)))
        }).collect()
    }

    /// What a 导入 row does, into `parent` (from a click or the keyboard).
    pub(crate) fn run_import(&mut self, pick: ImportPick, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_menu = None;
        match pick { ImportPick::Kind(kind) => self.open_import_kind(kind, parent, window, cx), ImportPick::Apps => self.open_import_apps(parent, window, cx) }
    }

    /// 导入文件夹: pick a folder; it lands at the top of 我的文档 as a folder,
    /// its sub-folders as folders, its Markdown and DocxXML files as documents.
    pub fn open_import_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.still_loading(cx) { return }
        self.open_import_kind(ImportKind::Folder, None, window, cx);
    }

    /// Import `dir` as a folder inside `parent` (None: the top of 我的文档).
    pub(crate) fn import_folder(&mut self, dir: &Path, parent: Option<String>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.import_folder_then(dir, parent, open, None, window, cx);
    }

    /// `import_folder`, then `then` with the new folder once it is in.
    pub(crate) fn import_folder_then(&mut self, dir: &Path, parent: Option<String>, open: bool, then: Option<AfterImport>, window: &mut Window, cx: &mut Context<Self>) {
        self.import_folder_as(dir, None, parent, open, then, window, cx);
    }

    /// `import_folder_then` under `name` (None: the folder's own), as an app's
    /// iCloud folder, called Documents, comes in under the app's name.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn import_folder_as(&mut self, dir: &Path, name: Option<String>, parent: Option<String>, open: bool, then: Option<AfterImport>, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        if self.tree_writes_pending() {
            let (later, named, into) = (dir.to_path_buf(), name.clone(), parent.clone());
            self.after_tree_writes(move |w, window, cx| w.import_folder_as(&later, named, into, open, then, window, cx));
            return;
        }
        let held = std::rc::Rc::new(std::cell::Cell::new(then));
        let (again, named, retry, later) = (dir.to_path_buf(), name.clone(), parent.clone(), held.clone());
        if !self.save_before(cx, move |w, window, cx| w.import_folder_as(&again, named.clone(), retry.clone(), open, later.take(), window, cx)) {
            return;
        }
        let then = held.take();
        // Scanning and writing hundreds of files takes seconds (an fsync each),
        // so it runs on its own store off the window's thread; the library
        // lock keeps it one write, as `tree_writer` does for drags.
        let Some((key, mut writer)) = self.store.tree_writer(parent.as_deref()) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let parent = self.store.real_parent(parent.as_deref()).map(str::to_string);
        let dir = dir.to_path_buf();
        let task = cx.background_executor().spawn(async move {
            match scan_folder(&dir, 0) {
                None => Imported::Empty { cloud: 0 },
                Some(tree) if tree.files == 0 => Imported::Empty { cloud: tree.cloud },
                Some(tree) if tree.files > IMPORT_FOLDER_LIMIT => Imported::TooMany(tree.files),
                Some(mut tree) => {
            if let Some(n) = name { tree.name = n; }
            let journal = writer.track_file_changes();
            let mut failed = 0;
            // One write for the whole folder: each file is written where it
            // goes and the index once at the end (120 notes took 7 s one by one).
            // Without the batch each file is still written on its own.
            let batch = writer.begin_batch().is_ok();
            let top = import_tree(&mut writer, &tree, parent.as_deref(), &mut failed);
            let saved = if batch { writer.end_batch() } else { Ok(()) };
            let changes = journal.take();
            Imported::Done { top, failed, cloud: tree.cloud, saved, changes, listed: Listed::of(key, writer) }
                }
            }
        });
        self.show_toast_kind(ToastKind::Info, crate::settings::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let imported = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| w.finish_import_folder(imported, open, then, window, cx));
        }).detach();
    }

    /// 导入思源笔记: a workspace, notebook or `.sy.zip` into `parent`, off the
    /// window's thread on its own store as `import_folder_then` does.
    pub(crate) fn import_siyuan(&mut self, path: &Path, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        let (later, into) = (path.to_path_buf(), parent.clone());
        if self.after_tree_writes(move |w, window, cx| w.import_siyuan(&later, into, window, cx)) { return; }
        if !fdl_core::siyuan::recognizes(path) {
            return self.show_toast_kind(ToastKind::Error, crate::settings::tr("请选择思源笔记的工作空间、笔记本文件夹或 .sy.zip 文件", "Pick a SiYuan workspace, notebook folder or .sy.zip file"), cx);
        }
        let (again, retry) = (path.to_path_buf(), parent.clone());
        if !self.save_before(cx, move |w, window, cx| w.import_siyuan(&again, retry.clone(), window, cx)) { return; }
        let Some((key, mut writer)) = self.store.tree_writer(parent.as_deref()) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let parent = self.store.real_parent(parent.as_deref()).map(str::to_string);
        let path = path.to_path_buf();
        let task = cx.background_executor().spawn(async move {
            let journal = writer.track_file_changes();
            let batch = writer.begin_batch().is_ok();
            let done = crate::siyuan::import(&mut writer, &path, parent.as_deref());
            let saved = if batch { writer.end_batch() } else { Ok(()) };
            let changes = journal.take();
            (done.and_then(|d| saved.map(|_| d)), changes, Listed::of(key, writer))
        });
        self.show_toast_kind(ToastKind::Info, crate::settings::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let (done, changes, listed) = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| {
                w.take_import(listed, cx);
                w.remember_file_changes(changes, crate::settings::tr("导入思源笔记", "Import from SiYuan"));
                match done {
                    Ok((top, report)) => {
                        if let Some(id) = &top { w.reveal_in_tree(id); w.open(id, window, cx); }
                let (error, text) = crate::siyuan::summary(&report);
                        w.show_toast_kind(if error { ToastKind::Error } else { ToastKind::Info }, &text, cx);
                    }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("导入中断", "Import stopped")).description(crate::settings::diagnostic(&e.to_string())), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// 设置 › 关于 › 导入最新的开始指南: this build's guides as a new folder at the top of the
    /// default top-level folder (the one the first launch put them in, `default_folder`), named
    /// for the interface language and numbered when taken; written off the window's thread
    /// on its own store as `import_siyuan` does, then shown in the sidebar with its first page
    /// open. One step of the folders' history: 撤销 takes the whole folder back.
    pub(crate) fn import_guides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy { return; }
        if self.after_tree_writes(move |w, window, cx| w.import_guides(window, cx)) { return; }
        if !self.save_before(cx, move |w, window, cx| w.import_guides(window, cx)) { return; }
        let row = self.default_folder();
        let Some((key, mut writer)) = row.as_deref().and_then(|r| self.store.tree_writer(Some(r))) else { return self.show_toast_kind(ToastKind::Error, &crate::shared_store::no_folder().to_string(), cx) };
        let Some(task_guard) = self.store.begin_file_task() else { return };
        let files = crate::guides::import_files(crate::guides::language(crate::settings::lang()));
        let name = crate::settings::tr("轻羽指南", "QingYu Guide");
        let task = cx.background_executor().spawn(async move {
            let journal = writer.track_file_changes();
            let done = writer.import_guides(&files, name);
            let changes = journal.take();
            (done, changes, Listed::of(key, writer))
        });
        self.show_toast_kind(ToastKind::Info, crate::settings::tr("正在导入…", "Importing…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let (done, changes, listed) = task.await;
            drop(task_guard);
            let _ = this.update_in(cx, |w, window, cx| {
                w.take_import(listed, cx);
                match done {
                    Ok(folder) => {
                        w.remember_file_changes(changes, crate::settings::tr("导入开始指南", "Import the guide"));
                        // Welcome: the folder's first page, as a first launch opens it.
                        let first = w.level_entries(Some(&folder)).iter().find(|e| e.meta.folder.is_none()).map(|e| e.id.clone());
                        w.reveal_in_tree(&folder);
                        if let Some(id) = &first { w.reveal_in_tree(id); w.open(id, window, cx); }
                        let title = w.entries.iter().find(|e| e.id == folder).map(|e| crate::settings::display_title(&e.title)).unwrap_or_else(|| name.to_string());
                        w.show_toast_with(crate::design::Toast::new(ToastKind::Success, crate::localized_format!("已导入「{}」到「{}」", "Imported “{}” into “{}”", title, w.place_name(row.as_deref())))
                            .description(crate::settings::tr("已有的指南和文档保持原样", "Your existing guides and documents stay as they were")), cx);
                    }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("未能导入开始指南", "Couldn’t import the guide")).description(crate::settings::diagnostic(&e.to_string())), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// After an import written off the window's thread, its file task let go (`open` waits while
    /// one runs): the window's library takes over what the writer read and wrote (`Store::adopt`),
    /// so opening a new page finds it, and the list the writer made there. Reading the library
    /// again here instead held the window 90 ms for 2000 notes.
    fn take_import(&mut self, listed: Listed, cx: &mut Context<Self>) {
        let Listed { key, writer, entries } = listed;
        let entries = self.store.adopt_listed(&key, writer, entries);
        self.sync_peers(cx, &entries, None);
        self.entries.set(entries);
        self.sort();
    }

    fn finish_import_folder(&mut self, imported: Imported, open: bool, then: Option<AfterImport>, window: &mut Window, cx: &mut Context<Self>) {
        let (top, failed, cloud, saved, changes) = match imported {
            Imported::Empty { cloud } => {
                let msg = if cloud > 0 { cloud_skipped(cloud) } else { crate::settings::tr("请选含有 Markdown 或 XML 文件的文件夹", "Pick a folder with Markdown or XML files").to_string() };
                self.show_toast_kind(ToastKind::Error, &msg, cx);
                return;
            }
            Imported::TooMany(files) => {
                self.show_toast_kind(ToastKind::Error, &crate::localized_format!("文件夹里有 {} 个文件，一次最多导入 {} 个", "The folder has {} files; up to {} can be imported at once", files, IMPORT_FOLDER_LIMIT), cx);
                return;
            }
            Imported::Done { top, failed, cloud, saved, changes, listed } => { self.take_import(listed, cx); (top, failed, cloud, saved, changes) }
        };
        self.remember_file_changes(changes, crate::settings::tr("导入文件夹", "Import folder"));
        if let Some(id) = top.clone() {
            if let Some(then) = then { then(self, &id); }
            self.reveal_in_tree(&id);
            if open { self.open(&id, window, cx); }
        }
        if let Err(e) = saved {
            self.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::settings::tr("导入中断", "Import stopped")).description(crate::settings::diagnostic(&e.to_string())), cx);
        } else if let Some(msg) = import_problems(failed, cloud) {
            self.show_toast_kind(ToastKind::Error, &msg, cx);
        } else if let Some(e) = top.as_ref().and_then(|id| self.entries.iter().find(|e| &e.id == id)) {
            // 导入 copies: say what went where, and that the original stayed as it was.
            let (name, place) = (crate::settings::display_title(&e.title), self.place_name(e.meta.parent.as_deref()));
            self.show_toast_with(crate::design::Toast::new(ToastKind::Success, crate::localized_format!("已复制「{}」到「{}」", "Copied “{}” into “{}”", name, place))
                .description(crate::settings::tr("原文件夹保持原样", "The original folder stays as it was")), cx);
        } else { self.dismiss_progress(crate::settings::tr("正在导入…", "Importing…"), cx); }
        cx.notify();
    }

    /// 导出 Markdown 设置 as a `Dialog`: its title, the options, the buttons
    /// on the right.
    pub(crate) fn render_export_md(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.export_md.as_ref()?.all;
        let option = |id: &'static str, on: bool, label: &'static str, value: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .cursor_control()
                .child(radio(on))
                .child(div().ml(px(8.)).child(label))
                .on_click(cx.listener(move |w, _, _, cx| {
                    if let Some(e) = w.export_md.as_mut() {
                        e.all = value;
                        cx.notify();
                    }
                }))
        };
        let ws = cx.entity().downgrade();
        let ws2 = ws.clone();
        let dialog = Dialog::new("export-md")
            .keys(&self.dialog_focus, move |_, cx| { let _ = ws.update(cx, |w, cx| { w.export_md = None; cx.notify(); }); },
                Some(move |window: &mut Window, cx: &mut App| { let _ = ws2.update(cx, |w, cx| w.export_markdown(window, cx)); }))
            .relative()
            .w(px(720.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(crate::settings::text("导出 Markdown 设置"))
            .closable(cx.listener(|w, _, _, cx| {
                w.export_md = None;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_y(px(12.))
                    .child(div().mr(px(40.)).text_color(crate::design::color::muted_foreground()).child(crate::settings::text("内容范围")))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(24.))
                            .gap_y(px(12.))
                            .child(option("export-md-text", !all, crate::settings::text("仅文本（不含图片和附件）"), false))
                            .child(option("export-md-all", all, crate::settings::text("所有内容"), true)),
                    ),
            )
            .footer(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Button::outline("export-md-cancel").label(crate::settings::text("取消")).min_w(px(80.)).on_click(cx.listener(|w, _, _, cx| {
                        w.export_md = None;
                        cx.notify();
                    })))
                    .child(Button::primary("export-md-ok").label(crate::settings::text("导出")).min_w(px(80.)).on_click(cx.listener(|w, _, window, cx| w.export_markdown(window, cx)))),
            );
        Some(mask(
            "export-md-mask",
            dialog,
            |w, cx| {
                w.export_md = None;
                cx.notify();
            },
            cx,
        ))
    }
}

#[cfg(feature = "devtools")]
impl Workspace {
    pub(crate) fn check_export_safety(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::model::*;
        let root = crate::store::Store::active_dir();
        assert!(std::env::var_os("FDL_SCRIPT").is_some() && std::env::var_os("QUIET_MD_HOME").is_some());
        fdl_core::vfs::create_dir_all(root.join("assets")).unwrap();
        fdl_core::vfs::write(root.join("assets/report.pdf"), b"attachment-content").unwrap();
        let outside = root.parent().unwrap().join("outside-private.txt");
        fdl_core::vfs::write(&outside, b"PRIVATE-MUST-NOT-EXPORT").unwrap();
        let file = FileBlock { src_kind: "path".into(), src: "assets/report.pdf".into(), name: "Report".into(), view: FileView::Card };
        let mut text = RichText::plain("Attachment: ");
        text.push("\u{fffc}", Marks { inline: Some(crate::docxml::to_inline(InlineKind::File(file))), ..Default::default() });
        let mut doc = Document { title: RichText::plain("Export safety"), blocks: vec![Block::new(BlockKind::Text, text)], ..Default::default() };
        let image = crate::docxml::parse(&format!("<img href=\"{}\"/>", outside.display())).unwrap();
        assert!(image.blocks.iter().any(|b| matches!(b.kind, BlockKind::Image { .. })));
        doc.blocks.extend(image.blocks);
        let html = crate::html::to_html(&doc, &crate::html::Options { sub_pages: &[], style: crate::themes::active() });
        assert!(!html.contains("PRIVATE-MUST-NOT-EXPORT"));
        assert!(!html.contains("UFJJVkFURS1NVVNULU5PVC1FWFBPUlQ="));
        assert!(!html.contains(&*outside.to_string_lossy()));
        let id = self.store.create_from(&doc).unwrap();
        self.entries.set(self.store.list());
        self.open(&id, window, cx);
        self.export_md = Some(ExportMd { id, all: true });
        self.export_markdown(window, cx);
        eprintln!("export-safety: HTML rejected outside file; Markdown export dispatched");
    }
}


#[cfg(test)]
mod tests {
    use super::{BlockKind, markdown_document, percent_decode};

    #[test]
    fn importing_many_small_notes_preserves_the_tree() {
        let tmp = fdl_core::vfs::temp_dir().join(format!("quiet-many-notes-{}", uuid::Uuid::new_v4()));
        let source = tmp.join("input");
        for n in 0..600 {
            let dir = source.join(format!("dir-{}", n % 253));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("note-{n}.md")), format!("body {n}")).unwrap();
        }
        let mut store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        let tree = super::scan_folder(&source, 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let entries = store.list();
        for n in 0..600 {
            let title = format!("note-{n}");
            let entry = entries.iter().find(|e| e.title == title).unwrap();
            let path = store.file_path(&entry.id).unwrap();
            assert!(path.ends_with(std::path::Path::new(&format!("dir-{}", n % 253)).join(format!("{title}.md"))));
            assert_eq!(std::fs::read_to_string(path).unwrap().trim(), format!("body {n}"));
        }
        std::fs::remove_dir_all(tmp).unwrap();
    }

    /// #469 / #464: a Markdown file's pictures however it names them — relative, absolute, with
    /// Windows' `\\` (alone or mixed with `/`), percent-encoded, `file://`, `![[…]]`, `<img>` — are
    /// copied into the library and written relative to the note with `/`; none keeps a path to
    /// where it came from. The same, imported as part of a folder one level down.
    #[test]
    fn imported_pictures_are_copied_in_and_written_relative() {
        let tmp = fdl_core::vfs::temp_dir().join(format!("quiet-import-pics-{}", uuid::Uuid::new_v4()));
        let src = tmp.join("from");
        for d in ["pics/sub", "my pics"] { std::fs::create_dir_all(src.join(d)).unwrap(); }
        let names = ["pics/a.png", "pics/b.png", "pics/c.png", "pics/sub/d.png", "my pics/e f.png", "pics/g.png", "w.png", "pics/h.png", "pics/i.png"];
        for (i, f) in names.iter().enumerate() { image::RgbImage::from_pixel(2, 2, image::Rgb([i as u8 * 20, 0, 0])).save(src.join(f)).unwrap(); }
        let abs = |f: &str| src.join(f).to_string_lossy().into_owned();
        let md = format!("![a](pics/a.png)\n\n![b]({})\n\n![c](pics\\c.png)\n\n![d](pics\\sub/d.png)\n\n![e](my%20pics/e%20f.png)\n\n![g](file://{})\n\n![[w.png]]\n\n<img src=\"pics/h.png\" width=\"120\">\n\n![i](<pics/i.png>)\n",
            abs("pics/b.png"), abs("pics/g.png"));
        std::fs::write(src.join("Note.md"), &md).unwrap();
        let mut store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        let check = |store: &mut crate::store::Store, id: &str| {
            let path = store.file_path(id).unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let up = "../".repeat(path.parent().unwrap().strip_prefix(tmp.join("library")).unwrap().components().count());
            assert_eq!(text.matches(&format!("{up}.assets/")).count(), names.len(), "{text}");
            assert!(!text.contains('\\') && !text.contains(&*tmp.to_string_lossy()) && !text.contains("file:") && !text.contains("pics"), "{text}");
            let doc = store.load(id).unwrap();
            let assets = crate::store::Store::assets_in(&tmp.join("library"));
            let pics: Vec<std::path::PathBuf> = doc.blocks.iter().filter_map(|b| match &b.kind { BlockKind::Image { src, .. } => Some(src.into()), _ => None }).collect();
            assert_eq!(pics.len(), names.len(), "{text}");
            assert!(pics.iter().all(|p| p.starts_with(&assets) && p.is_file()), "{pics:?}");
            // Each its own picture, in order.
            let px: Vec<u8> = pics.iter().map(|p| image::open(p).unwrap().to_rgb8().get_pixel(0, 0)[0]).collect();
            assert_eq!(px, (0..names.len() as u8).map(|i| i * 20).collect::<Vec<_>>());
        };
        let one = super::import_file(&mut store, &src.join("Note.md"), None).unwrap();
        check(&mut store, &one);
        let tree = super::scan_folder(&src, 0).unwrap();
        let mut failed = 0;
        let folder = store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let inner = store.list().iter().find(|e| e.title == "Note" && e.meta.parent.as_deref() == Some(folder.as_str())).cloned().unwrap();
        check(&mut store, &inner.id);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    /// An Obsidian vault imported: its `![[picture.png]]` embeds — in the
    /// attachment folder, by a path, by a name only, with a width — are pictures
    /// copied into the library, written as Markdown writes one; `![[Note]]` stays.
    #[test]
    fn imported_vault_embeds_become_library_pictures() {
        let tmp = fdl_core::vfs::temp_dir().join(format!("quiet-vault-embeds-{}", uuid::Uuid::new_v4()));
        let v = tmp.join("vault");
        for d in [".obsidian", "attachments", "pics", "notes/deep"] { std::fs::create_dir_all(v.join(d)).unwrap(); }
        std::fs::write(v.join(".obsidian/app.json"), r#"{"attachmentFolderPath":"attachments"}"#).unwrap();
        for f in ["attachments/red.png", "pics/green.png", "notes/deep/blue.png"] { image::RgbImage::new(2, 2).save(v.join(f)).unwrap(); }
        std::fs::write(v.join("notes/Embeds.md"), "![[red.png]]\n\n![[red.png|300]]\n\n![[pics/green.png]]\n\n![[blue.png]]\n\n![[Other]]\n").unwrap();
        // Its pictures go to the library it imports into, whichever is in front (none here).
        let mut store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        let tree = super::scan_folder(&v, 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let e = store.list().iter().find(|e| e.title == "Embeds").cloned().unwrap();
        let text = std::fs::read_to_string(store.file_path(&e.id).unwrap()).unwrap();
        let assets = crate::store::Store::assets_in(&tmp.join("library"));
        let doc = store.load(&e.id).unwrap();
        let pics: Vec<(std::path::PathBuf, Option<f32>)> = doc.blocks.iter().filter_map(|b| match &b.kind {
            BlockKind::Image { src, width, .. } => Some((std::path::PathBuf::from(src), *width)),
            _ => None,
        }).collect();
        assert_eq!(pics.iter().map(|p| p.1).collect::<Vec<_>>(), [None, Some(300.), None, None], "{text}");
        assert!(pics.iter().all(|(p, _)| p.starts_with(&assets) && p.is_file()), "{text}");
        assert!(text.contains("width=\"300\"") && text.trim_end().ends_with("![[Other]]") && !text.contains("![[red"), "{text}");
        // Relative to the file, so the library can move: `.assets/…` beside it, or `../.assets/…` from a folder.
        let rel = store.file_path(&e.id).unwrap().parent().unwrap().strip_prefix(tmp.join("library")).unwrap().components().count();
        let up = "../".repeat(rel);
        assert!(!text.contains(&*tmp.to_string_lossy()) && text.matches(&format!("({up}.assets/")).count() == 3 && text.contains(&format!("src=\"{up}.assets/")), "{text}");
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn notes_left_in_icloud_are_counted_not_read() {
        let tmp = fdl_core::vfs::temp_dir().join(format!("quiet-icloud-{}", uuid::Uuid::new_v4()));
        let source = tmp.join("vault");
        std::fs::create_dir_all(source.join("journals")).unwrap();
        std::fs::write(source.join("here.md"), "here").unwrap();
        // An older macOS's stand-ins for notes iCloud kept: a few bytes of plist, not the note.
        std::fs::write(source.join(".gone.md.icloud"), "bplist").unwrap();
        std::fs::write(source.join("journals/.2021_03_01.md.icloud"), "bplist").unwrap();
        std::fs::write(source.join(".photo.png.icloud"), "bplist").unwrap();
        std::fs::write(source.join(".hidden.md"), "hidden").unwrap();
        let tree = super::scan_folder(&source, 0).unwrap();
        assert_eq!((tree.files, tree.cloud), (1, 2));
        // A folder with only such notes adds nothing to import but still counts them.
        let journals = super::scan_folder(&source.join("journals"), 0).unwrap();
        assert_eq!((journals.files, journals.cloud), (0, 1));
        assert!(super::import_problems(0, 0).is_none());
        assert!(super::import_problems(0, 2).is_some_and(|m| m.contains('2')));
        assert!(super::import_problems(3, 2).is_some_and(|m| m.contains('3') && m.contains('2')));
        std::fs::remove_dir_all(tmp).unwrap();
    }

    /// The guard turns iCloud downloads off for its thread only while it lives.
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_skip_icloud_downloads_while_guarded() {
        use super::{getiopolicy_np, DATALESS, OFF, THREAD};
        let before = unsafe { getiopolicy_np(DATALESS, THREAD) };
        assert_ne!(before, OFF);
        {
            let _local = super::NoCloudDownloads::new();
            assert_eq!(unsafe { getiopolicy_np(DATALESS, THREAD) }, OFF);
            std::thread::spawn(move || assert_eq!(unsafe { getiopolicy_np(DATALESS, THREAD) }, before)).join().unwrap();
        }
        assert_eq!(unsafe { getiopolicy_np(DATALESS, THREAD) }, before);
    }

    #[test]
    fn imports_markdown_file() {
        let dir = fdl_core::vfs::temp_dir().join(format!("fdl-import-{}", fdl_core::vfs::process_id()));
        fdl_core::vfs::create_dir_all(&dir).unwrap();
        let path = dir.join("周报.md");
        fdl_core::vfs::write(&path, "\u{feff}# 周报\n\n第一段\n\n- a\n- b\n\n![图](https://e.com/a.png)\n\n## 小结\n").unwrap();
        let doc = markdown_document(&path, &dir.join("assets")).unwrap();
        assert_eq!(doc.title.text, "周报");
        let kinds: Vec<_> = doc.blocks.iter().map(|b| std::mem::discriminant(&b.kind)).collect();
        assert_eq!(kinds.len(), 5);
        assert_eq!(doc.blocks[0].text.text, "第一段");
        assert!(matches!(doc.blocks[1].kind, BlockKind::Bullet));
        assert!(matches!(&doc.blocks[3].kind, BlockKind::Image { src, .. } if src == "https://e.com/a.png"));
        assert!(matches!(doc.blocks[4].kind, BlockKind::Heading { level: 2, .. }));
        assert_eq!(percent_decode("a%20b%E5%9B%BE.png"), "a b图.png");
        let _ = fdl_core::vfs::remove_dir_all(dir);
    }

    /// A three-level folder like the one a user's report described: notes at every level, a level
    /// with only folders in it, `.MD` and `.markdown`, names with spaces and Chinese; relative links
    /// and pictures between the levels.
    fn nested(from: &std::path::Path) -> std::path::PathBuf {
        let n = from.join("Notes");
        for d in ["Top note/层二 文件夹/Level 3", "Only folders/Middle/Deep", "pics"] { std::fs::create_dir_all(n.join(d)).unwrap(); }
        image::RgbImage::new(2, 2).save(n.join("pics/dot.png")).unwrap();
        std::fs::write(n.join("Root.md"), "See [leaf](Top%20note/%E5%B1%82%E4%BA%8C%20%E6%96%87%E4%BB%B6%E5%A4%B9/Level%203/Leaf.md)\n\n![dot](pics/dot.png)\n").unwrap();
        std::fs::write(n.join("Top note/UPPER.MD"), "upper").unwrap();
        std::fs::write(n.join("Top note/层二 文件夹/中文 笔记.markdown"), "中").unwrap();
        std::fs::write(n.join("Top note/层二 文件夹/Level 3/Leaf.md"), "Back to [root](../../../Root.md)\n\n![dot](../../../pics/dot.png)\n").unwrap();
        std::fs::write(n.join("Only folders/Middle/Deep/Deepest.md"), "deep").unwrap();
        n
    }

    /// Each document of `nested` where it went, relative to the folder it was imported into.
    fn landed(store: &mut crate::store::Store, into: &std::path::Path) -> Vec<String> {
        let list = store.list();
        let mut got: Vec<String> = list.iter().filter_map(|e| store.file_path(&e.id)).filter(|p| p.is_file()).filter_map(|p| p.strip_prefix(into).ok().map(|p| p.to_string_lossy().replace('\\', "/"))).collect();
        got.sort();
        got
    }

    const NESTED: [&str; 5] = ["Notes/Only folders/Middle/Deep/Deepest.md", "Notes/Root.md", "Notes/Top note/UPPER.md", "Notes/Top note/层二 文件夹/Level 3/Leaf.md", "Notes/Top note/层二 文件夹/中文 笔记.md"];

    /// 导入文件夹 (and 从其他应用导入, a folder dropped: all `scan_folder` and `import_tree`) keeps
    /// every level, a level holding only folders too; links between the levels still lead to their
    /// notes and pictures are copied in, written relative to each note.
    #[test]
    fn a_nested_folder_keeps_every_level() {
        let (tmp, from, mut store) = places("nested");
        let notes = nested(&from);
        let tree = super::scan_folder(&notes, 0).unwrap();
        assert_eq!(tree.files, 5);
        let only = tree.dirs.iter().find(|d| d.name == "Only folders").unwrap();
        assert!(only.docs.is_empty() && only.dirs[0].docs.is_empty() && only.dirs[0].dirs[0].docs.len() == 1);
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let lib = tmp.join("library");
        assert_eq!(landed(&mut store, &lib), NESTED);
        // The folders are in the library's tree as on disk, the one with only folders in it too.
        let folders: Vec<String> = store.list().iter().filter(|e| store.file_path(&e.id).is_none()).map(|e| e.title.clone()).collect();
        assert_eq!(folders.len(), 7, "{folders:?}");
        for f in ["Notes", "Top note", "层二 文件夹", "Level 3", "Only folders", "Middle", "Deep"] { assert!(folders.contains(&f.to_string()), "{f}: {folders:?}"); }
        for (note, target) in [("Notes/Root.md", "Notes/Top note/层二 文件夹/Level 3/Leaf.md"), ("Notes/Top note/层二 文件夹/Level 3/Leaf.md", "Notes/Root.md")] {
            let file = lib.join(note);
            let text = std::fs::read_to_string(&file).unwrap();
            let link = text.split("](").nth(1).unwrap().split(')').next().unwrap();
            assert_eq!(file.parent().unwrap().join(super::percent_decode(link)).canonicalize().unwrap(), lib.join(target).canonicalize().unwrap(), "{text}");
            let pic = text.rsplit("](").next().unwrap().split(')').next().unwrap();
            assert!(pic.contains(".assets/") && file.parent().unwrap().join(pic).is_file(), "{text}");
        }
        std::fs::remove_dir_all(tmp).unwrap();
    }

    /// A level's contents dropped together, files and folders: every folder comes in with all its
    /// levels beside the files (one import; the folders were lost behind the files' import), a folder
    /// with nothing to import is counted, not made.
    #[test]
    fn files_and_folders_dropped_together_keep_their_levels() {
        let (tmp, from, mut store) = places("dropped");
        let notes = nested(&from);
        let paths: Vec<_> = ["Root.md", "Top note", "Only folders", "pics"].iter().map(|n| notes.join(n)).collect();
        let b = store.batch(|s| super::import_all(s, &paths, None)).unwrap();
        assert_eq!((b.done, b.failed, b.bad, b.empty, b.too_many), (5, 0, false, 1, None));
        assert_eq!(b.made.iter().map(|(_, folder)| *folder).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(b.last.as_ref(), Some(&b.made[0].0));
        let got = landed(&mut store, &tmp.join("library"));
        assert_eq!(got, NESTED.iter().map(|p| p.strip_prefix("Notes/").unwrap()).collect::<Vec<_>>());
        std::fs::remove_dir_all(tmp).unwrap();
    }

    /// A temporary library and a folder of files to import.
    fn places(name: &str) -> (std::path::PathBuf, std::path::PathBuf, crate::store::Store) {
        let tmp = fdl_core::vfs::temp_dir().join(format!("quiet-times-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(tmp.join("from")).unwrap();
        let store = crate::store::Store::open_at(tmp.join("library")).unwrap();
        (tmp.clone(), tmp.join("from"), store)
    }

    /// `text` written at `path`, last changed at unix second `t`.
    fn aged(path: &std::path::Path, text: &str, t: u64) {
        if let Some(d) = path.parent() { std::fs::create_dir_all(d).unwrap(); }
        std::fs::write(path, text).unwrap();
        fdl_core::vfs::set_modified(path, t).unwrap();
    }

    fn mtime(p: &std::path::Path) -> u64 { std::fs::metadata(p).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() }

    const THEN: u64 = 1_600_000_000;

    #[test]
    fn imported_files_keep_their_times() {
        let (tmp, from, mut store) = places("files");
        let mut files = vec![("周报.md", "# 周报\n\nbody\n"), ("notes.markdown", "body"), ("plain.txt", "body"), ("page.xml", "<doc><title>page</title><body><p>body</p></body></doc>")];
        files.push(("rows.csv", "name,n\na,1\n"));
        for (k, (name, text)) in files.iter().enumerate() {
            let src = from.join(name);
            let t = THEN + k as u64 * 1000;
            aged(&src, text, t);
            let id = super::import_file(&mut store, &src, None).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let entry = store.list().iter().find(|e| e.id == id).cloned().unwrap();
            // Made before its last change here: the change time is both.
            assert_eq!((entry.meta.created, entry.meta.modified), (t, t), "{name}");
            assert_eq!(mtime(&store.file_path(&id).unwrap()), t, "{name}: its file too");
        }
        // Read again from disk, as the next launch does.
        let mut again = crate::store::Store::open_at(tmp.join("library")).unwrap();
        assert!(again.list().iter().all(|e| e.meta.folder.is_some() || (THEN..THEN + 5000).contains(&e.meta.created)));
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn made_is_the_creation_time_where_the_system_keeps_one() {
        let (tmp, from, mut store) = places("created");
        let src = from.join("later.md");
        let later = fdl_core::time::now() + 86_400;
        aged(&src, "body", later);
        // macOS and Windows keep when a file was made; Linux may not (statx).
        let made = std::fs::metadata(&src).unwrap().created().ok().map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs());
        let id = super::import_file(&mut store, &src, None).unwrap();
        let m = store.list().iter().find(|e| e.id == id).cloned().unwrap().meta;
        assert_eq!((m.created, m.modified), (made.unwrap_or(later), later));
        if cfg!(any(target_os = "macos", windows)) { assert!(made.is_some() && m.created < later); }
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn a_folder_import_keeps_each_files_times() {
        // 导入文件夹, a dropped folder, and 从其他应用导入's Obsidian / Typora import (import_tree).
        let (tmp, from, mut store) = places("folder");
        aged(&from.join("vault/a.md"), "a", THEN);
        aged(&from.join("vault/sub/b.md"), "b", THEN + 60);
        aged(&from.join("vault/sub/c.xml"), "<doc><title>c</title><body><p>c</p></body></doc>", THEN + 120);
        let tree = super::scan_folder(&from.join("vault"), 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        assert_eq!(failed, 0);
        let entries = store.list();
        for (title, t) in [("a", THEN), ("b", THEN + 60), ("c", THEN + 120)] {
            let e = entries.iter().find(|e| e.title == title).unwrap();
            assert_eq!((e.meta.created, e.meta.modified), (t, t), "{title}");
            assert_eq!(mtime(&store.file_path(&e.id).unwrap()), t);
        }
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn a_copy_of_a_local_file_keeps_its_times() {
        // 导入到文档库 and a 本机文件 row dropped on the tree: a Markdown copy.
        let (tmp, from, mut store) = places("local");
        let src = from.join("本机.md");
        aged(&src, "# 本机\n\nbody\n", THEN);
        let local = store.open_local(&src).unwrap();
        let doc = store.load(&local).unwrap();
        let copy = store.create_markdown(&doc, &store.front_matter_of(&local)).unwrap();
        let path = store.local_path(&local).unwrap();
        super::keep_times(&mut store, &copy, &path);
        let m = store.list().iter().find(|e| e.id == copy).cloned().unwrap().meta;
        assert_eq!((m.created, m.modified), (THEN, THEN));
        assert_eq!(mtime(&src), THEN, "the original is left alone");
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn without_the_files_times_an_import_keeps_its_own() {
        let (tmp, _, mut store) = places("gone");
        let before = fdl_core::time::now();
        let id = store.create_from(&fdl_core::model::Document::default()).unwrap();
        super::keep_times(&mut store, &id, &tmp.join("no such file.md"));
        let m = store.list().iter().find(|e| e.id == id).cloned().unwrap().meta;
        assert!(m.created >= before && m.modified >= before);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn front_matter_times_come_first() {
        let (tmp, from, mut store) = places("front");
        let t = |s| fdl_core::time::parse_date(s).unwrap();
        let import = |store: &mut crate::store::Store, name: &str, text: &str, changed: u64| {
            let src = from.join(name);
            aged(&src, text, changed);
            let id = super::import_file(store, &src, None).unwrap();
            let e = store.list().iter().find(|e| e.id == id).cloned().unwrap();
            let file = store.file_path(&id).unwrap();
            ((e.meta.created, e.meta.modified), mtime(&file), std::fs::read_to_string(file).unwrap())
        };
        // Both given: both used, the library's file changed then too, the front matter kept as written.
        let front = "---\ncreated: 2024-03-05\nupdated: \"2024-03-06T10:00:00+08:00\"\ntags: [a]\n---\n";
        let (times, file_time, text) = import(&mut store, "both.md", &format!("{front}\nbody\n"), THEN);
        assert_eq!(times, (t("2024-03-05"), t("2024-03-06T10:00:00+08:00")));
        assert_eq!(file_time, t("2024-03-06T10:00:00+08:00"));
        assert!(text.starts_with(front), "{text}");
        // Only `date`: made then, changed when the file was …
        let later = t("2025-01-01T00:00:00Z");
        assert_eq!(import(&mut store, "dated.md", "---\ndate: 2024-03-05 14:30\n---\nbody\n", later).0, (t("2024-03-05 14:30"), later));
        // … but not before it was made.
        assert_eq!(import(&mut store, "early.md", "---\ndate: 2024-03-05\n---\nbody\n", THEN).0, (t("2024-03-05"), t("2024-03-05")));
        // Only `lastmod`: made as the file was, no later than that.
        assert_eq!(import(&mut store, "lastmod.md", "---\nlastmod: 2024-03-07\n---\nbody\n", THEN).0, (THEN, t("2024-03-07")));
        // Nothing that parses: the file's times, as before.
        assert_eq!(import(&mut store, "bad.md", "---\ndate: someday\ncreated: {{date}}\n---\nbody\n", THEN).0, (THEN, THEN));
        assert_eq!(import(&mut store, "none.md", "body\n", THEN).0, (THEN, THEN));
        // Not Markdown: no front matter is read.
        assert_eq!(import(&mut store, "plain.txt", "---\ndate: 2024-03-05\n---\nbody\n", THEN).0, (THEN, THEN));
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn a_folder_import_keeps_when_its_folders_were_made() {
        let (tmp, from, mut store) = places("folders");
        aged(&from.join("vault/a.md"), "a", THEN + 500);
        aged(&from.join("vault/sub/b.md"), "b", THEN);
        aged(&from.join("vault/sub/deep/c.md"), "c", THEN + 900);
        // Imported a second later than the folders were made, so the two differ.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let tree = super::scan_folder(&from.join("vault"), 0).unwrap();
        let mut failed = 0;
        store.batch(|s| super::import_tree(s, &tree, None, &mut failed)).unwrap().unwrap();
        let entries = store.list();
        for (name, dir, earliest) in [("vault", "vault", THEN), ("sub", "vault/sub", THEN), ("deep", "vault/sub/deep", THEN + 900)] {
            let e = entries.iter().find(|e| e.meta.folder.is_some() && e.title == name).unwrap();
            // Where the system keeps when a folder was made, that; else its first file's time.
            let want = fdl_core::vfs::made_time(&from.join(dir)).unwrap_or(earliest);
            assert_eq!(e.meta.created, want, "{name}");
            if cfg!(any(target_os = "macos", windows)) { assert!(e.meta.created > earliest, "{name}: the folder was made now"); }
        }
        assert_eq!(super::first_made(&tree), Some(THEN), "the fallback: the first file in it, at any depth");
        assert_eq!(super::first_made(&tree.dirs[0].dirs[0]), Some(THEN + 900));
        // Kept: the next look finds the same.
        let again = crate::store::Store::open_at(tmp.join("library")).unwrap().list();
        let vault = |l: &[crate::store::Entry]| l.iter().find(|e| e.meta.folder.is_some() && e.title == "vault").unwrap().meta.created;
        assert_eq!(vault(&again), vault(&entries));
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn pictures_copied_in_keep_their_change_time() {
        let (tmp, from, _store) = places("pictures");
        // Into this library's assets, never the real library's (nor the global one in front).
        let assets = crate::store::Store::assets_in(&tmp.join("library"));
        let pic = from.join("photo.png");
        image::RgbImage::new(2, 2).save(&pic).unwrap();
        fdl_core::vfs::set_modified(&pic, THEN).unwrap();
        let b = crate::editor::image::image_block_from_file_in(&assets, &pic).unwrap();
        let BlockKind::Image { src, .. } = &b.kind else { panic!() };
        let copy = std::path::Path::new(src);
        assert!(copy.starts_with(&assets) && copy != pic, "{src}");
        assert_eq!((mtime(copy), mtime(&pic)), (THEN, THEN));
        // A Markdown file's picture, imported with it.
        aged(&from.join("page.md"), "![](photo.png)\n", THEN + 60);
        let (doc, _) = super::read_markdown(&from.join("page.md"), None, &assets).unwrap();
        let BlockKind::Image { src, .. } = &doc.blocks[0].kind else { panic!("{:?}", doc.blocks[0].kind) };
        assert_eq!(mtime(std::path::Path::new(src)), THEN);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn siyuan_markdown_comes_in_as_plain_markdown_with_its_times() {
        let (tmp, from, mut store) = places("siyuan-md");
        // 思源's 导出 Markdown of a notebook: pages in folders, pictures once in `assets/` at the top.
        let nb = from.join("笔记本");
        std::fs::create_dir_all(nb.join("assets")).unwrap();
        image::RgbImage::new(2, 2).save(nb.join("assets").join("图-20240101120000-abcdefg.png")).unwrap();
        aged(&nb.join("文档").join("页.md"), "# 标题\n{: id=\"20240101120000-aaaaaaa\"}\n\n见 ((20240101120000-bbbbbbb \"另一篇\"))，#读书#。\n\n![图](assets/图-20240101120000-abcdefg.png)\n\n{{SELECT * FROM blocks WHERE content LIKE '%x%'}}\n\n{: id=\"20240101120000-ccccccc\" title=\"页\" type=\"doc\" updated=\"20240305081500\"}\n", THEN);
        let t = super::scan_folder(&nb, 0).unwrap();
        let mut failed = 0;
        super::import_tree(&mut store, &t, None, &mut failed);
        assert_eq!(failed, 0);
        let page = store.list().iter().find(|e| e.title == "页").cloned().unwrap();
        assert_eq!((page.meta.created, page.meta.modified), (fdl_core::siyuan::time("20240101120000").unwrap(), fdl_core::siyuan::time("20240305081500").unwrap()));
        let doc = store.load(&page.id).unwrap();
        let texts: Vec<&str> = doc.blocks.iter().map(|b| b.text.text.as_str()).collect();
        assert_eq!(&texts[..2], ["标题", "见 另一篇，#读书。"]);
        let BlockKind::Image { src, .. } = &doc.blocks[2].kind else { panic!("{:?}", doc.blocks[2].kind) };
        assert!(std::path::Path::new(src).is_file() && !src.contains("笔记本"), "{src}");
        assert!(matches!(&doc.blocks[3].kind, BlockKind::Code { lang, .. } if lang == "SQL"), "{:?}", doc.blocks[3].kind);
        std::fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn other_markdown_reads_as_before() {
        let (tmp, from, _store) = places("plain-md");
        for (k, text) in ["# Heading\n\n## Two #\n\nC# and F#; issue #12 and #34.\n", "A [link](http://x/#a#b), {curly}, {: not an attribute list}, ((parens)).\n\n- [ ] task\n\n```\n{: id=\"20240101120000-aaaaaaa\"}\n#code#\n```\n", "Text#with#hashes and ![pic](assets/none.png)\n"].iter().enumerate() {
            let path = from.join(format!("{k}.md"));
            aged(&path, text, THEN);
            let (doc, _) = super::read_markdown(&path, None, &crate::store::Store::assets_in(&tmp.join("library"))).unwrap();
            let plain = crate::markdown::parse_file(text, &k.to_string(), Some(&from));
            assert_eq!(crate::docxml::serialize(&doc), crate::docxml::serialize(&plain), "{text}");
        }
        std::fs::remove_dir_all(tmp).unwrap();
    }
}
