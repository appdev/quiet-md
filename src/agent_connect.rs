//! 设置 › Agent: how to let an AI agent (Claude Code, Codex, …)
//! read and write the library: the skill and the `qingyu` CLI it drives, a
//! pair. First the line that installs the skill (`npx skills add`, pasted to
//! the agent), then a sentence that has the agent set up both by following
//! docs/AGENT_INSTALL.md, then the CLI.

use crate::app::Workspace;
use crate::design::{Badge, Button, color, geo};
use crate::settings::tr;
use crate::ui::ToastKind;
use gpui::{prelude::FluentBuilder, *};
// Only macOS installs the CLI from this page.
#[cfg(target_os = "macos")]
use {crate::design::ButtonSize, std::path::PathBuf};

/// What the agent follows to install the skill and the CLI (`docs/AGENT_INSTALL.md`).
const GUIDE: &str = "https://github.com/s1dashu/quiet-md/blob/main/docs/AGENT_INSTALL.md";

/// The sentence to paste to the agent.
fn prompt() -> String {
    crate::localized_format!("按照 {} 安装轻羽的 skill 和 CLI。", "Install the QingYu skill and CLI by following {}", GUIDE)
}

/// The skill's install line (Vercel's `skills` CLI, the agents' common installer).
const SKILL_ADD: &str = "npx skills add s1dashu/quiet-md";

/// The `qingyu` command beside the app's own binary in the macOS bundle.
#[cfg(target_os = "macos")]
fn bundled_cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("qingyu");
    p.is_file().then_some(p)
}

/// macOS: the link 安装命令行工具 makes, in a folder of the user's own (no
/// administrator password).
#[cfg(target_os = "macos")]
fn link_path() -> Option<PathBuf> { dirs::home_dir().map(|h| h.join(".local/bin/qingyu")) }

/// Whether `qingyu` in the link folder is this app's.
#[cfg(target_os = "macos")]
fn linked() -> bool {
    match (link_path().and_then(|l| std::fs::canonicalize(l).ok()), bundled_cli().and_then(|b| std::fs::canonicalize(b).ok())) { (Some(a), Some(b)) => a == b, _ => false }
}

#[cfg(target_os = "macos")]
fn install_link() -> std::io::Result<PathBuf> {
    let (link, cli) = (link_path().ok_or(std::io::ErrorKind::NotFound)?, bundled_cli().ok_or(std::io::ErrorKind::NotFound)?);
    std::fs::create_dir_all(link.parent().unwrap())?;
    // Only a link (an older one, or one to another copy of the app) is replaced, never a file.
    if std::fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) { std::fs::remove_file(&link)?; }
    std::os::unix::fs::symlink(&cli, &link)?;
    Ok(link)
}

/// Text in the monospace face on the muted fill, with its copy button.
fn code(id: &'static str, text: String, cx: &mut Context<Workspace>) -> Div { snippet(id, text, true, cx) }

/// `code` for a sentence: the interface's own face.
fn prose(id: &'static str, text: String, cx: &mut Context<Workspace>) -> Div { snippet(id, text, false, cx) }

fn snippet(id: &'static str, text: String, mono: bool, cx: &mut Context<Workspace>) -> Div {
    let g = geo();
    let copied = text.clone();
    div().w_full().flex().items_start().gap(px(8.)).pl(px(12.)).pr(px(4.)).py(px(4.)).rounded(px(g.field_r)).bg(color::muted())
        .child(div().flex_1().min_w_0().py(px(4.)).when(mono, |d| d.font_family(crate::theme::MONO_FONT).text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.6))).when(!mono, |d| d.text_size(px(g.text)).line_height(px(g.text * 1.5))).text_color(color::foreground()).child(text))
        .child(Button::ghost(id).icon("copy").on_click(cx.listener(move |w, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            w.show_toast_kind(ToastKind::Success, tr("已复制", "Copied"), cx);
        })))
}

/// A block of the section: title (with a badge), a short line, then what to copy.
fn part(title: &'static str, badge: Option<&'static str>, line: &'static str, body: Vec<AnyElement>) -> AnyElement {
    let g = geo();
    div().w_full().px(px(g.item_px)).py(px(g.item_py)).flex().flex_col().gap(px(10.))
        .child(div().flex().flex_col().gap(px(4.))
            .child(div().flex().items_center().gap(px(8.)).text_size(px(g.text)).line_height(px(g.text * 1.375)).text_color(color::foreground()).child(title).when_some(badge, |d, b| d.child(Badge::new(b))))
            .child(div().text_size(px(g.text)).line_height(px(g.text * 1.5)).text_color(color::muted_foreground()).child(line)))
        .children(body)
        .into_any_element()
}

// the desktop's CLI lines and the 改动记录 card's (every platform with Git, the phones too)
#[cfg(not(target_family = "wasm"))]
fn small(s: &'static str) -> Div { div().text_size(px(geo().text_xs)).line_height(px(geo().text_xs * 1.5)).text_color(color::muted_foreground()).child(s) }

/// 设置 › Agent: the skill's install line, a prompt for the agent, the CLI.
pub(crate) fn page(cx: &mut Context<Workspace>) -> AnyElement {
    let skill = part(tr("安装 Skill", "Install the skill"), Some(tr("推荐", "Recommended")), tr("把这行粘贴给你的 Agent，它会自己装好，之后就知道怎么用轻羽。", "Paste this line to your agent. It installs itself and learns how to use QingYu."), vec![
        code("copy-skill", SKILL_ADD.into(), cx).into_any_element(),
    ]);
    let ask = part(tr("让 Agent 帮你安装", "Let your agent set it up"), None, tr("或者把这句话发给你的 Agent。", "Or copy this to your agent."), vec![
        prose("copy-prompt", prompt(), cx).into_any_element(),
    ]);
    // The platform's line: macOS installs the link from here.
    #[cfg(target_os = "macos")]
    let platform = {
        let done = linked();
        Some(div().flex().items_center().gap(px(10.))
            .child(Button::outline("install-cli").sized(ButtonSize::Sm).label(if done { tr("已安装", "Installed") } else { tr("安装命令行工具", "Install Command") }).disabled(done || bundled_cli().is_none())
                .on_click(cx.listener(|w, _, _, cx| match install_link() {
                    Ok(_) => { w.show_toast_kind(ToastKind::Success, tr("已安装到 ~/.local/bin", "Installed in ~/.local/bin"), cx); cx.notify(); }
                    Err(e) => w.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("安装失败", "Install failed")).description(e.to_string()), cx),
                })))
            .child(small(tr("装到 ~/.local/bin，不需要管理员密码", "Goes in ~/.local/bin, no password needed")))
            .into_any_element())
    };
    #[cfg(target_os = "windows")]
    let platform = Some(small(tr("安装程序已把 qingyu 加入 PATH，新开的终端里就能用。", "The installer puts qingyu on your PATH; open a new terminal to use it.")).into_any_element());
    #[cfg(target_os = "linux")]
    let platform = Some(small(tr("qingyu 在安装包的 bin 文件夹里，和轻羽放在一起。", "qingyu is in the package's bin folder, beside QingYu.")).into_any_element());
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let platform: Option<AnyElement> = None;
    let cli_body = platform.into_iter().chain([code("copy-cli", tr("qingyu ls\nqingyu read 文件夹/文档\nqingyu help", "qingyu ls\nqingyu read Folder/Note\nqingyu help").into(), cx).into_any_element()]).collect();
    let cli = part("CLI", None, tr("Skill 配套的命令行工具：在终端里用 qingyu 命令列出、读写、搜索文档和数据库。", "The command the skill uses: list, read, write and search documents and databases with qingyu."), cli_body);
    // 改动记录 (docs/design/agent-safety-net.md): every folder an agent edits starts its history without asking
    #[cfg(not(target_family = "wasm"))]
    let always = fdl_core::git_history::Choices::load().always;
    #[cfg(not(target_family = "wasm"))]
    let history = part(tr("改动记录", "Change history"), None, tr("用 Git 记录 Agent 改过的文件夹，每次改动都能查看和撤回。", "Agents' changes to a folder are recorded with Git, each one easy to look at and undo."), vec![
        div().flex().items_center().justify_between().gap(px(10.))
            .child(small(tr("总是初始化：Agent 第一次改一个文件夹时直接开始记录，不再询问", "Always set up: start recording the first time an agent edits a folder, without asking")))
            .child(crate::settings::switch("history-always", always).on_click(cx.listener(move |w, _, _, cx| {
                if let Err(e) = fdl_core::git_history::Choices::set_always(!always) { w.show_toast_with(crate::design::Toast::new(ToastKind::Error, tr("没能保存", "Couldn't save")).description(e.to_string()), cx); }
                cx.notify();
            })))
            .into_any_element(),
    ]);
    let card = |id: &'static str, part: AnyElement| crate::design::Card::new(id).w_full().overflow_hidden().child(part).into_any_element();
    #[cfg(not(target_family = "wasm"))]
    let history_card = Some(card("agents-history", history));
    #[cfg(target_family = "wasm")]
    let history_card: Option<AnyElement> = None;
    div().w_full().flex().flex_col().gap(px(geo().section_gap))
        .child(card("agents-skill", skill)).child(card("agents-ask", ask)).child(card("agents-cli", cli))
        .children(history_card)
        .into_any_element()
}
