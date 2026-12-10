//! What the app's menus do, from the command line (docs/design/CLI.md, "GUI 操作 → CLI 命令"):
//! each test drives the `quiet` binary against libraries in temporary folders.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use fdl_core::model::{Document, RichText};
use fdl_core::store::Store;
use serde_json::Value;

static N: AtomicU32 = AtomicU32::new(0);

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quiet-parity-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A fresh library holding `docs` (title, Markdown body).
fn library(docs: &[(&str, &str)]) -> PathBuf {
    let dir = temp("lib");
    let mut store = Store::open_at(dir.clone()).unwrap();
    for (title, md) in docs {
        let blocks = fdl_core::paste::markdown_to_blocks(md, fdl_core::paste::Off { file: true, ..Default::default() });
        store.create_from(&Document { title: RichText::plain(*title), blocks, ..Default::default() }).unwrap();
    }
    dir
}

fn quiet(lib: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_qingyu")).env("QUIET_NO_TELEMETRY", "1").env("QUIET_MD_OPEN_LOG", lib.with_extension("open.log")).arg("--library").arg(lib).args(args).output().unwrap()
}

fn ok(lib: &Path, args: &[&str]) -> String {
    let o = quiet(lib, args);
    assert!(o.status.success(), "quiet {args:?} failed: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

fn json(lib: &Path, args: &[&str]) -> Value {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    serde_json::from_str(&ok(lib, &a)).unwrap()
}

/// The failure's code (from `--json`'s error on stderr) and exit status.
fn fails(lib: &Path, args: &[&str]) -> (String, i32) {
    let mut a = vec!["--json"];
    a.extend_from_slice(args);
    let o = quiet(lib, &a);
    assert!(!o.status.success(), "quiet {args:?} should fail: {}", String::from_utf8_lossy(&o.stdout));
    let e: Value = serde_json::from_slice(&o.stderr).unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&o.stderr)));
    (e["error"]["code"].as_str().unwrap_or_default().to_string(), o.status.code().unwrap_or(-1))
}

fn paths(lib: &Path, args: &[&str]) -> Vec<String> {
    json(lib, args).as_array().unwrap().iter().filter(|e| e["top"] != true).map(|e| e["path"].as_str().unwrap().to_string()).collect()
}

/// Top-level folders named as given, in that order, and their `folders.json`.
fn top_folders(names: &[&str]) -> (Vec<PathBuf>, PathBuf) {
    let base = temp("tops");
    let dirs: Vec<PathBuf> = names.iter().map(|n| { let d = base.join(n); Store::open_at(d.clone()).unwrap(); d }).collect();
    let list = serde_json::json!({ "v": 1, "folders": dirs.iter().enumerate().map(|(i, d)| serde_json::json!({ "key": format!("k{i}"), "path": d })).collect::<Vec<_>>() });
    let file = base.join("folders.json");
    std::fs::write(&file, list.to_string()).unwrap();
    (dirs, file)
}

fn tops(file: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_qingyu")).env("QUIET_NO_TELEMETRY", "1").env_remove("QUIET_MD_HOME").env("QUIET_MD_FOLDERS", file).args(args).output().unwrap()
}

fn tops_ok(file: &Path, args: &[&str]) -> String {
    let o = tops(file, args);
    assert!(o.status.success(), "quiet {args:?} failed: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

/// A folder is renamed, copied, pinned, moved and trashed as a document is; a trailing `/`
/// says it is the folder; several at once are one commit.
#[test]
fn folders_take_what_documents_take() {
    let lib = library(&[("Plan", "Ship it."), ("Notes", "Some.")]);
    ok(&lib, &["mkdir", "Work"]);
    ok(&lib, &["mkdir", "Old", "--in", "Work"]);
    ok(&lib, &["mv", "Plan", "Notes", "Work"]);
    assert_eq!(paths(&lib, &["ls", "-r"]), ["Work", "Work/Notes.xml", "Work/Old", "Work/Plan.xml"]);
    ok(&lib, &["rename", "Work/", "Projects"]);
    assert!(lib.join("Projects/Plan.xml").is_file() && !lib.join("Work").exists());
    let v = json(&lib, &["duplicate", "Projects/"]);
    assert_eq!((v["kind"].as_str(), v["duplicate"].as_str()), (Some("folder"), Some("Projects 副本")));
    assert!(lib.join("Projects 副本/Plan.xml").is_file(), "the copy holds what the folder holds");
    ok(&lib, &["pin", "Projects/"]);
    let ls = json(&lib, &["ls"]);
    assert_eq!(ls.as_array().unwrap().iter().find(|e| e["path"] == "Projects").unwrap()["pinned"], true);
    // Several in one go: one commit, a line each.
    let out = ok(&lib, &["rm", "Projects/Old/", "Projects 副本/"]);
    assert_eq!(out.lines().filter(|l| l.starts_with("moved to trash")).count(), 2, "{out}");
    assert_eq!(json(&lib, &["trash"])["items"].as_array().unwrap().len(), 2);
    ok(&lib, &["untrash", "Old", "Projects 副本"]);
    assert!(lib.join("Projects/Old").is_dir() && lib.join("Projects 副本").is_dir());
    // A top-level folder is `quiet folders`' to change.
    assert_eq!(fails(&lib, &["rm", "/"]).0, "bad_args");
    let _ = std::fs::remove_dir_all(&lib);
}

/// The sidebar's order, as a drag sets it: --before/--after a sibling, --start, --end;
/// `ls --sort place` lists in that order.
#[test]
fn items_are_placed_among_their_siblings() {
    let lib = library(&[("A", "a"), ("B", "b"), ("C", "c")]);
    ok(&lib, &["mv", "C", "--before", "A"]);
    let order = |lib: &Path| paths(lib, &["ls", "--sort", "place"]);
    let first = order(&lib);
    assert_eq!(first.iter().position(|p| p == "C.xml").unwrap() + 1, first.iter().position(|p| p == "A.xml").unwrap());
    ok(&lib, &["mv", "A", "--start"]);
    assert_eq!(order(&lib)[0], "A.xml");
    ok(&lib, &["mv", "A", "--after", "B"]);
    let now = order(&lib);
    assert_eq!(now.iter().position(|p| p == "A.xml").unwrap(), now.iter().position(|p| p == "B.xml").unwrap() + 1, "{now:?}");
    ok(&lib, &["mv", "B", "--end"]);
    assert_eq!(order(&lib).last().map(String::as_str), Some("B.xml"));
    // One placed at a time; a sibling from elsewhere is no place.
    assert_eq!(fails(&lib, &["mv", "A", "B", "--start"]).0, "usage");
    ok(&lib, &["mkdir", "F"]);
    assert_eq!(fails(&lib, &["mv", "A", "--in", "F", "--before", "C"]).0, "bad_place");
    let _ = std::fs::remove_dir_all(&lib);
}

/// Into another top-level folder: the file goes over with its id, mentions of it keep working.
#[test]
fn moving_across_top_level_folders() {
    let (dirs, file) = top_folders(&["Work", "Home"]);
    tops_ok(&file, &["new", "Target", "--in", "Work"]);
    tops_ok(&file, &["new", "Source", "--in", "Work", "--md", "see [[Target]]"]);
    tops_ok(&file, &["mkdir", "Box", "--in", "Home"]);
    let dry = tops_ok(&file, &["mv", "Work/Target", "Home/Box", "--dry-run"]);
    assert!(dry.contains("would move Work/Target.xml → Home/Box") && dirs[0].join("Target.xml").is_file(), "{dry}");
    let out = tops_ok(&file, &["mv", "Work/Target", "Home/Box"]);
    assert!(out.contains("moved across Home/Box/Target.xml"), "{out}");
    assert!(dirs[1].join("Box/Target.xml").is_file() && !dirs[0].join("Target.xml").exists());
    let links: Value = serde_json::from_slice(&tops(&file, &["--json", "links", "Work/Source"]).stdout).unwrap();
    assert_eq!(links["out"][0]["to"], "Home/Box/Target.xml", "{links}");
    // A folder with what it holds.
    tops_ok(&file, &["mv", "Home/Box/", "Work"]);
    assert!(dirs[0].join("Box/Target.xml").is_file());
}

/// 新建子文档: under a document, which becomes a folder holding it as its 正文.
#[test]
fn child_pages() {
    let lib = library(&[("Plan", "Ship it.")]);
    let out = ok(&lib, &["new", "Step 1", "--child-of", "Plan"]);
    assert!(out.contains("Plan/Step 1.xml"), "{out}");
    assert!(lib.join("Plan/Plan.xml").is_file() && lib.join("Plan/Step 1.xml").is_file());
    ok(&lib, &["new", "Step 2", "--child-of", "Plan"]);
    assert!(lib.join("Plan/Step 2.xml").is_file());
    // A Markdown file holds no child pages.
    ok(&lib, &["new", "Loose", "--kind", "md"]);
    assert_eq!(fails(&lib, &["new", "X", "--child-of", "Loose"]).0, "bad_place");
    assert_eq!(fails(&lib, &["new", "X", "--child-of", "Plan", "--kind", "board"]).0, "bad_args");
    let _ = std::fs::remove_dir_all(&lib);
}

/// The sidebar's top-level folders: renamed on disk, put in order.
#[test]
fn top_level_folders_rename_and_order() {
    let (dirs, file) = top_folders(&["Alpha", "Beta"]);
    let out = tops_ok(&file, &["folders", "rename", "Alpha", "Gamma"]);
    assert!(out.contains("renamed Alpha → Gamma") && dirs[0].with_file_name("Gamma").is_dir() && !dirs[0].exists(), "{out}");
    tops_ok(&file, &["folders", "order", "Beta"]);
    let list: Value = serde_json::from_slice(&tops(&file, &["--json", "folders"]).stdout).unwrap();
    let names: Vec<&str> = list["folders"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Beta", "Gamma"]);
    let o = tops(&file, &["--json", "folders", "rename", "Beta", "Gamma"]);
    assert!(String::from_utf8_lossy(&o.stderr).contains("\"exists\""), "{}", String::from_utf8_lossy(&o.stderr));
}

/// 彻底删除 and 清空回收站 need --force; 自动删除 days and versions kept are settings.
#[test]
fn trash_for_good_and_settings() {
    let lib = library(&[("A", "a"), ("B", "b"), ("C", "c")]);
    ok(&lib, &["rm", "A", "B", "C"]);
    assert_eq!(fails(&lib, &["trash", "purge", "A"]), ("confirm".to_string(), 1));
    let dry = json(&lib, &["trash", "purge", "A", "--dry-run"]);
    assert_eq!(dry["committed"], false);
    assert_eq!(json(&lib, &["trash"])["items"].as_array().unwrap().len(), 3);
    ok(&lib, &["trash", "purge", "A", "--force"]);
    assert_eq!(json(&lib, &["trash"])["items"].as_array().unwrap().len(), 2);
    ok(&lib, &["trash", "empty", "--force"]);
    assert_eq!(json(&lib, &["trash"])["items"].as_array().unwrap().len(), 0);
    ok(&lib, &["settings", "--trash-days", "7", "--history-limit", "5"]);
    let s = json(&lib, &["settings"]);
    assert_eq!((s["folders"][0]["trash_days"].as_u64(), s["folders"][0]["history_limit"].as_u64()), (Some(7), Some(5)));
    assert_eq!(json(&lib, &["trash"])["days"], 7);
    assert_eq!(fails(&lib, &["settings", "--trash-days", "90"]).0, "bad_args");
    let _ = std::fs::remove_dir_all(&lib);
}

/// 版本历史's buttons: 保存当前版本 (named), 重命名, 删除, 另存副本.
#[test]
fn versions_are_saved_named_deleted_and_copied() {
    let lib = library(&[("Plan", "one")]);
    ok(&lib, &["insert", "Plan", "--md", "two"]);
    ok(&lib, &["history", "save", "Plan", "--label", "milestone"]);
    let h = json(&lib, &["history", "Plan"]);
    assert_eq!(h["versions"][0]["label"], "milestone", "{h}");
    let n = h["versions"].as_array().unwrap().len();
    ok(&lib, &["history", "label", "Plan", "milestone", "first cut"]);
    assert_eq!(json(&lib, &["history", "Plan"])["versions"][0]["label"], "first cut");
    let out = ok(&lib, &["history", "copy", "Plan", "first cut"]);
    assert!(out.contains("created from version") && out.contains("Plan（first cut）"), "{out}");
    assert!(ok(&lib, &["read", "Plan（first cut）"]).contains("two"));
    ok(&lib, &["history", "delete", "Plan", "1"]);
    assert_eq!(json(&lib, &["history", "Plan"])["versions"].as_array().unwrap().len(), n - 1);
    assert_eq!(fails(&lib, &["history", "delete", "Plan", "99"]), ("not_found".to_string(), 3));
    let _ = std::fs::remove_dir_all(&lib);
}

/// 文档信息, a document's own settings (图标, 封面, 页宽, 阅读模式 …) and 转换为 Markdown.
#[test]
fn info_props_and_convert() {
    let lib = library(&[("Plan", "你好 world 2025")]);
    let i = json(&lib, &["info", "Plan"]);
    assert_eq!((i["words"].as_u64(), i["kind"].as_str()), (Some(5), Some("doc")), "{i}");
    assert!(i["disk"].as_str().unwrap().ends_with("Plan.xml"));
    let pic = lib.with_extension("png");
    std::fs::write(&pic, [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89]).unwrap();
    ok(&lib, &["props", "Plan", "--icon", "📝", "--cover", pic.to_str().unwrap(), "--width", "wide", "--reading", "on", "--refs", "off"]);
    let p = json(&lib, &["props", "Plan"]);
    assert_eq!((p["icon"].as_str(), p["width"].as_str(), p["reading"].as_bool(), p["refs"].as_bool()), (Some("📝"), Some("wide"), Some(true), Some(false)), "{p}");
    // A loaded page holds its pictures as paths on this system (`\` on Windows); the file writes `.assets/…`, checked below.
    assert!(std::path::Path::new(p["cover"]["src"].as_str().unwrap()).components().any(|c| c.as_os_str() == ".assets"), "{p}");
    let xml = std::fs::read_to_string(lib.join("Plan.xml")).unwrap();
    assert!(xml.contains("icon=\"📝\"") && xml.contains("cover=\".assets/"), "{xml}");
    assert_eq!(fails(&lib, &["props", "Plan", "--icon", "word"]).0, "bad_args");
    // An icon is lost as Markdown: --force says go ahead.
    assert_eq!(fails(&lib, &["convert", "Plan", "--to", "md"]).0, "confirm");
    ok(&lib, &["convert", "Plan", "--to", "md", "--force"]);
    assert!(lib.join("Plan.md").is_file() && !lib.join("Plan.xml").exists());
    ok(&lib, &["convert", "Plan", "--to", "doc"]);
    assert!(lib.join("Plan.xml").is_file());
    ok(&lib, &["mkdir", "F"]);
    assert_eq!(json(&lib, &["info", "F/"])["kind"], "folder");
    let _ = std::fs::remove_dir_all(&lib);
}

/// `--format json` is `--json`, errors included.
#[test]
fn format_json_is_json() {
    let lib = library(&[("Plan", "x")]);
    let o = quiet(&lib, &["--format", "json", "ls"]);
    assert!(serde_json::from_slice::<Value>(&o.stdout).is_ok());
    let o = quiet(&lib, &["--format=json", "read", "Nope"]);
    let e: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!((e["error"]["code"].as_str(), o.status.code()), (Some("not_found"), Some(3)));
    let _ = std::fs::remove_dir_all(&lib);
}

/// 下载为 → Markdown (仅文本 / 所有内容), a 画板 as SVG; never over a file without --force.
#[test]
fn export_markdown_and_svg() {
    let lib = library(&[("Plan", "Ship it.")]);
    let pic = lib.with_extension("png");
    std::fs::write(&pic, [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89]).unwrap();
    ok(&lib, &["insert", "Plan", "--md", &format!("![]({})", pic.display())]);
    let out = temp("out");
    std::fs::create_dir_all(&out).unwrap();
    let md = out.join("Plan.md");
    let v = json(&lib, &["export", "Plan", "--to", md.to_str().unwrap(), "--all"]);
    assert_eq!(v["missing"], 0, "{v}");
    let text = std::fs::read_to_string(&md).unwrap();
    assert!(text.contains("Ship it.") && text.contains("](Plan.assets/"), "{text}");
    assert_eq!(std::fs::read_dir(out.join("Plan.assets")).unwrap().count(), 1);
    assert_eq!(fails(&lib, &["export", "Plan", "--to", md.to_str().unwrap()]).0, "exists");
    ok(&lib, &["export", "Plan", "--to", md.to_str().unwrap(), "--force"]);
    assert!(!std::fs::read_to_string(&md).unwrap().contains("Plan.assets/"), "仅文本 leaves the pictures out");
    ok(&lib, &["new", "Sketch", "--kind", "board"]);
    ok(&lib, &["board", "add", "Sketch", "--elements", r#"[{"type":"rectangle","x":0,"y":0,"width":40,"height":30}]"#]);
    let svg = out.join("s.svg");
    ok(&lib, &["export", "Sketch", "--to", svg.to_str().unwrap()]);
    assert!(std::fs::read_to_string(&svg).unwrap().contains("<svg"));
    assert_eq!(fails(&lib, &["export", "Plan", "--to", out.join("x.pdf").to_str().unwrap()]).0, "bad_args");
    let _ = std::fs::remove_dir_all(&lib);
    let _ = std::fs::remove_dir_all(&out);
}

/// 导入: a folder of notes keeps its folders and its files' times; 思源笔记 reports what changed form.
#[test]
fn imports_folders_and_siyuan() {
    let lib = library(&[]);
    let src = temp("vault");
    std::fs::create_dir_all(src.join("sub/.obsidian")).unwrap();
    std::fs::create_dir_all(src.join("node_modules")).unwrap();
    std::fs::write(src.join("a.md"), "---\ncreated: 2020-01-02\n---\n# A\n\ntext\n").unwrap();
    std::fs::write(src.join("sub/b.md"), "b").unwrap();
    std::fs::write(src.join("node_modules/c.md"), "c").unwrap();
    let v = json(&lib, &["import", src.to_str().unwrap()]);
    assert_eq!((v["import"].as_str(), v["changes"][0]["documents"].as_u64()), (Some("folder"), Some(2)), "{v}");
    let name = src.file_name().unwrap().to_str().unwrap().to_string();
    let all = paths(&lib, &["ls", "-r"]);
    assert!(all.contains(&format!("{name}/a.md")) && all.contains(&format!("{name}/sub/b.md")) && !all.iter().any(|p| p.contains("c.md")), "{all:?}");
    assert!(json(&lib, &["info", &format!("{name}/a")])["created"].as_str().unwrap().starts_with("2020-01-02"));
    let siyuan = Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/fixtures/siyuan/data");
    let v = json(&lib, &["import", siyuan.to_str().unwrap()]);
    let r = &v["changes"][0]["siyuan"];
    assert_eq!((v["import"].as_str(), r["notebooks"].as_u64(), r["documents"].as_u64()), (Some("siyuan"), Some(2), Some(4)), "{v}");
    assert!(r["databases"].as_array().unwrap().is_empty() && r["failed"].as_array().unwrap().is_empty(), "{r}");
    // Each database a 数据表: 书单 alone, 项目 and 成员 together as they relate.
    let tables: Vec<String> = r["tables"].as_array().unwrap().iter().map(|t| t["tables"].to_string()).collect();
    assert_eq!(tables, [r#"["书单"]"#, r#"["项目","成员"]"#], "{r}");
    assert!(r["table_losses"]["view:gallery"].as_u64() == Some(1), "{r}");
    assert!(paths(&lib, &["ls", "-r"]).iter().any(|p| p.ends_with(".sqlite")));
    let _ = std::fs::remove_dir_all(&lib);
    let _ = std::fs::remove_dir_all(&src);
}

/// 查找和替换 › 全部替换, 整理本文空格, and the block menu's 对齐 and 颜色.
#[test]
fn replace_text_spacing_and_block_looks() {
    let lib = library(&[("Plan", "Ship the CLI in 2025.\n\n用Rust写")]);
    assert_eq!(json(&lib, &["replace-text", "Plan", "cli", "app"])["replaced"], 1, "case-insensitive, as the find box");
    assert_eq!(json(&lib, &["replace-text", "Plan", r"(\d+)", "year $1", "--regex"])["replaced"], 1);
    assert_eq!(fails(&lib, &["replace-text", "Plan", "(", "x", "--regex"]).0, "bad_args");
    assert_eq!(json(&lib, &["tidy-spacing", "Plan"])["spaces"], 2);
    let text = ok(&lib, &["read", "Plan"]);
    assert!(text.contains("Ship the app in year 2025.") && text.contains("用 Rust 写"), "{text}");
    ok(&lib, &["set", "Plan", "1", "--align", "center", "--bg", "light-blue", "--color", "red"]);
    ok(&lib, &["set", "Plan", "2", "--highlight", "light-yellow"]);
    let xml = std::fs::read_to_string(lib.join("Plan.xml")).unwrap();
    assert!(xml.contains(r#"align="center" background-color="light-blue""#) && xml.contains(r#"text-color="red""#) && xml.contains(r#"<span background-color="light-yellow">"#), "{xml}");
    assert_eq!(fails(&lib, &["set", "Plan", "1", "--bg", "pink"]).0, "bad_args");
    ok(&lib, &["new", "Notes", "--kind", "md", "--md", "x"]);
    assert_eq!(fails(&lib, &["set", "Notes", "1", "--color", "red"]).0, "bad_kind");
    let _ = std::fs::remove_dir_all(&lib);
}

/// A 数据表's 创建副本 on rows, rows dragged into place, 复制字段.
#[test]
fn table_rows_copied_moved_and_fields_copied() {
    let lib = library(&[]);
    let csv = lib.with_extension("csv");
    std::fs::write(&csv, "Name,N\na,1\nb,2\nc,3\n").unwrap();
    let name = csv.file_stem().unwrap().to_str().unwrap().to_string();
    ok(&lib, &["import", csv.to_str().unwrap()]);
    let rows = |lib: &Path| -> Vec<(String, String)> { json(lib, &["table", &name])["rows"].as_array().unwrap().iter().map(|r| (r["_id"].as_str().unwrap().to_string(), r["Name"].as_str().unwrap().to_string())).collect() };
    let r = rows(&lib);
    let v = json(&lib, &["table", "duplicate", &name, &r[0].0]);
    assert_eq!(v["changes"].as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(rows(&lib).iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["a", "a", "b", "c"], "the copy right below its row");
    ok(&lib, &["table", "move", &name, &r[2].0, "--to", "start"]);
    ok(&lib, &["table", "move", &name, &r[1].0, "--before", &r[2].0]);
    assert_eq!(rows(&lib).iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["b", "c", "a", "a"]);
    ok(&lib, &["table", "field", "duplicate", &name, "N"]);
    let t = json(&lib, &["table", &name]);
    assert_eq!(t["rows"][0]["N 副本"], t["rows"][0]["N"], "{t}");
    let _ = std::fs::remove_dir_all(&lib);
}

/// The 画板 selection menu: 对齐, 分布, 组合, 复制, 锁定 and an element's place and colors.
#[test]
fn board_elements_arranged() {
    let lib = library(&[]);
    ok(&lib, &["new", "Sketch", "--kind", "board"]);
    ok(&lib, &["board", "add", "Sketch", "--elements", r#"[{"type":"rectangle","id":"a","x":0,"y":0,"width":100,"height":50},{"type":"ellipse","id":"b","x":200,"y":40,"width":80,"height":80},{"type":"diamond","id":"c","x":400,"y":90,"width":60,"height":60}]"#]);
    let el = |lib: &Path, id: &str| json(lib, &["board", "Sketch"])["elements"].as_array().unwrap().iter().find(|e| e["id"] == id).cloned().unwrap();
    ok(&lib, &["board", "align", "Sketch", "top", "a", "b", "c"]);
    assert_eq!((el(&lib, "b")["y"].as_i64(), el(&lib, "c")["y"].as_i64()), (Some(0), Some(0)));
    assert_eq!(fails(&lib, &["board", "distribute", "Sketch", "x", "a", "b"]).0, "bad_args");
    ok(&lib, &["board", "group", "Sketch", "a", "b"]);
    let v = json(&lib, &["board", "duplicate", "Sketch", "c"]);
    assert_eq!(v["changes"].as_array().map(Vec::len), Some(1));
    assert_eq!(json(&lib, &["board", "Sketch"])["elements"].as_array().unwrap().len(), 4);
    ok(&lib, &["board", "set", "Sketch", "a", "--x", "10", "--y", "500", "--fill", "#ffc9c9"]);
    let a = el(&lib, "a");
    assert_eq!((a["x"].as_i64(), a["y"].as_i64(), a["fill"].as_str()), (Some(10), Some(500), Some("#ffc9c9")), "{a}");
    assert!(el(&lib, "b").get("fill").is_none(), "only the element named, not the rest of its group");
    ok(&lib, &["board", "lock", "Sketch", "b"]);
    let scene = json(&lib, &["board", "Sketch", "--full"]);
    assert!(scene["scene"]["elements"].as_array().unwrap().iter().any(|e| e["id"] == "b" && e["locked"] == true));
    assert_eq!(fails(&lib, &["board", "front", "Sketch", "nope"]).0, "not_found");
    let _ = std::fs::remove_dir_all(&lib);
}

/// `quiet batch`: several operations, one commit; one failing writes none.
#[test]
fn batch_is_one_commit() {
    let lib = library(&[("Plan", "x")]);
    let run = |lib: &Path, list: &str| Command::new(env!("CARGO_BIN_EXE_qingyu")).env("QUIET_NO_TELEMETRY", "1").arg("--library").arg(lib).args(["--json", "batch", list]).output().unwrap();
    let o = run(&lib, r#"[{"op":"mkdir","args":{"name":"F"}},{"op":"create","args":{"title":"A","md":"hi"}},{"op":"pin","args":{"doc":"Plan"}}]"#);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((v["committed"].as_bool(), v["results"].as_array().map(Vec::len)), (Some(true), Some(3)), "{v}");
    let o = run(&lib, r#"[{"op":"create","args":{"title":"B"}},{"op":"read","args":{"doc":"Nope"}}]"#);
    assert_eq!(o.status.code(), Some(3));
    assert!(!lib.join("B.xml").exists(), "nothing written when one fails");
    assert_eq!(run(&lib, r#"[{"args":{}}]"#).status.code(), Some(2));
    let _ = std::fs::remove_dir_all(&lib);
}
