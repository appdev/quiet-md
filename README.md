<h1 align="center">QingYu</h1>

<p align="center">
  <b>Fast, quiet notes that live on your computer.</b><br>
  A native notes app built with Rust + GPUI: real folders, Markdown that formats itself, and a whiteboard inside your notes. Free and open source.
</p>

<p align="center">
  English · <a href="README.zh-CN.md">简体中文</a> · <a href="docs/readme/README.zh-TW.md">繁體中文</a> · <a href="docs/readme/README.ja.md">日本語</a> · <a href="docs/readme/README.ko.md">한국어</a> · <a href="docs/readme/README.es.md">Español</a> · <a href="docs/readme/README.fr.md">Français</a>
</p>

<p align="center">
  <a href="https://github.com/appdev/QingYu/releases/latest"><img src="https://img.shields.io/github/v/release/appdev/QingYu?label=release&color=2f6feb" alt="Latest release"></a>
  <a href="https://github.com/s1dashu/quiet-md/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/s1dashu/quiet-md/ci.yml?branch=main&event=schedule&label=CI" alt="CI status"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey" alt="macOS, Windows and Linux">
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="Built with Rust and GPUI">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/s1dashu/quiet-md?color=green" alt="MIT license"></a>
  <img src="https://img.shields.io/badge/status-beta-orange" alt="Beta">
</p>

<p align="center">
  <a href="https://qynotes.com/#download"><img src="docs/images/download-macos.svg" height="56" alt="Download for macOS"></a>
  &nbsp;
  <a href="https://qynotes.com/#download"><img src="docs/images/download-windows.svg" height="56" alt="Download for Windows"></a>
  &nbsp;
  <a href="https://qynotes.com/#download"><img src="docs/images/download-linux.svg" height="56" alt="Download for Linux"></a>
</p>

<p align="center">
  <a href="https://qynotes.com/en/"><b>Website</b></a> ·
  <a href="#download"><b>Download</b></a> ·
  <a href="#features">Features</a> ·
  <a href="#performance">Performance</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <img src="docs/images/readme-home.webp" width="100%" alt="QingYu on a pixel-art meadow: the sidebar lists folders, and the top-level folder's page shows each folder as a stack of note cards with pictures.">
</p>

> [!NOTE]
> QingYu is in **beta** and changing quickly. If you hit a bug or have an idea, please [open an issue](https://github.com/s1dashu/quiet-md/issues). For now we prefer issues over pull requests: our bandwidth for reviewing PRs is limited.

## Why QingYu

**📁 Your notes are just files.** No account, no cloud, and nothing goes over the network by default, apart from the optional update check, anonymous daily usage counts from the app and the `qingyu` command line tool (only counts such as how often the app was opened; turn them off in Settings › Network & Privacy › Anonymous usage statistics), and font downloads you cause: the handwriting font for Chinese, Japanese and Korean the first time a whiteboard needs it, and a downloadable document font when you pick one. Every folder in the sidebar is a real folder on your disk, and every note is a file named after its title: `.md` for Markdown, `.xml` for rich documents. Sync them with iCloud, Git or anything you like. If you ever stop using QingYu, your files stay right where they are.

The desktop app and CLI send anonymous daily counts to QingYu's TelemetryDeck app. Each report includes the UTC date, app version, platform, architecture and a hash of the random installation ID. The CLI also includes counts by command name and the number of failed runs.

**⚡ Native, and fast.** The whole interface is drawn on the GPU by Rust and [GPUI](https://www.gpui.rs/). No Electron, no WebView. In a one-million-character note, typing takes about 5 ms a frame, and a 120 Hz display allows 8.3.

**✍️ Write and draw in one place.** Type `#`, `-`, `[]` or `>` and Markdown formats itself. When words are not enough, put a whiteboard right in the note. Rich notes are stored in the Feishu (Lark) DocxXML format, so pasting from Feishu or a web page keeps its structure.

## Features

### Write

<p align="center">
  <img src="docs/images/readme-write.webp" width="100%" alt="A long note open in QingYu, with headings, inline math and a table of ion concentrations.">
</p>

Headings, lists, to-dos, quotes, callouts, columns, tables with merged cells, code with syntax highlighting, LaTeX math, images, files and covers. Markdown shortcuts work as you type, and the `/` menu has everything else. Mention another note to link it; the other note lists its backlinks. Databases keep records with select, date, number, formula, lookup and link fields, in views you filter, sort and group; each cell of a Notes column is a real note. The … menu has Focus Mode and Typewriter Mode, ⌘⇧F turns on Paragraph Focus, and View › Zoom In enlarges the text alone.

### Draw

<p align="center">
  <img src="docs/images/readme-board.webp" width="100%" alt="A board in QingYu: pictures and maps laid out with handwritten labels, boxes and connecting arrows.">
</p>

Boards are a whiteboard ported from Excalidraw: shapes, arrows that stay attached, freehand, text, sticky notes, frames and pictures. Put one inside a note, or keep it as an `.excalidraw` file that excalidraw.com opens. Zoom with a trackpad pinch; a board with 10,000 shapes stays smooth.

### Organize in real folders

The desktop sidebar shows one note library at a time. Switch to another folder in **Settings → Storage & Sync → Storage**. QingYu opens its files where they are. Folder pages show subfolders as stacks of their pages, and the list view sorts by any column. Hold a note over a folder to open it while dragging. Notes and folders can be moved within the library, and every move can be undone. Pin notes to the top of the sidebar, search every title and line from the search icon or `⌘ J`, and find and replace within a note, with regular expressions if you like. Deleted notes wait in the Trash for as many days as you choose. A Markdown file opened on its own is edited in its own window, right where it is.

### Bring your notes

Import from Another App… (in the File menu) finds your Obsidian, Logseq, iA Writer and Typora libraries and SiYuan workspaces on this computer and copies them in, leaving the originals alone. Obsidian `[[wikilinks]]` keep working: click one to open the note it points to. Later, drag Markdown files and folders onto a folder's page or straight into a sidebar folder. Notes go out again as Markdown or PDF, or straight to the printer.

### Work with agents

The `qingyu` command line tool lets an AI agent (Claude Code, Codex and others) read, search and edit the same library you write in. It finds blocks by outline, edits through the same engine as the app, rewrites links when notes move, adds rows to databases and draws on boards, and refuses to overwrite what you changed since it read. A note you have open takes in the agent's edit as it lands, every save keeps the previous text as a version, and `qingyu run` takes a whole JavaScript script as one change that is written in full or not at all. Settings › Agent gives your agent one line to paste and, on macOS, installs the command. The [QingYu agent skill](#use-with-ai-agents) teaches Claude Code, Codex and other agents to reach for `qingyu` whenever you ask about your notes. `qingyu` counts which of its commands run each day, under a random id and never with your notes, and sends the counts once a day; `qingyu telemetry off`, `DO_NOT_TRACK=1` or turning off Settings › Network & Privacy › Anonymous usage statistics stops it.

`qingyu` ships inside the app. On macOS, put it on your PATH with `ln -s /Applications/Quiet.app/Contents/MacOS/qingyu /usr/local/bin/qingyu`; on Windows it sits beside `quiet_md.exe` in the install folder. See [docs/design/CLI.md](docs/design/CLI.md).

### And more

- **Version history**: every note keeps snapshots as it saves (20 by default, up to 30). Open one to see what changed in place, restore it in one click, or give it a name.
- **Quick notes**: on macOS, a global shortcut (`⌥ Space` by default) opens a small note window over any app.
- **Your look**: four built-in styles — Craft, Feishu, Notion and Obsidian — each with a dark look worked out from its colours, or your own CSS ([docs/THEMES.md](docs/THEMES.md)). Choose the interface and document fonts.
- **Your keys**: press `⌘ /` to see every shortcut, and rebind or clear any of them. On Windows and Linux, Ctrl stands in for ⌘ and Alt for ⌥.
- **Your language**: English, Simplified Chinese, Traditional Chinese, Japanese, Korean, Spanish, French, Arabic and Turkish. Arabic text joins its letters and runs right to left.
- **Housekeeping**: Each folder’s ⋯ in Settings › Storage & Sync finds images and files no note uses any more and moves them out once you confirm.
- **Updates**: new versions install from inside the app after their signature is verified. Automatic checks can be turned off.

## Roadmap

- [x] Rich documents: headings, lists, callouts, tables, columns, code, math, images and files
- [x] Markdown files, opened and edited in place
- [x] Boards: hand-drawn diagrams and sketches, inside notes or on their own
- [x] Open a local folder in place as the note library
- [x] Import from Obsidian, Logseq, SiYuan (its databases as data tables), Typora, iA Writer and any Markdown folder
- [x] Writing modes: focus, typewriter and paragraph focus
- [x] Themes, dark mode and nine languages
- [x] A `qingyu` CLI and skill for AI agents
- [ ] Databases (in progress)
- [ ] Mermaid diagrams (in progress)
- [ ] Mobile support: iPhone, iPad and Android (in progress)
- [ ] Sync across devices (in progress)
- [x] Document properties
- [ ] Web clipper

## Download

<p align="center">
  <a href="https://qynotes.com/#download"><img src="docs/images/download-macos.svg" height="56" alt="Download for macOS"></a>
  &nbsp;
  <a href="https://qynotes.com/#download"><img src="docs/images/download-windows.svg" height="56" alt="Download for Windows"></a>
  &nbsp;
  <a href="https://qynotes.com/#download"><img src="docs/images/download-linux.svg" height="56" alt="Download for Linux"></a>
</p>

| Platform | Package | Requirements |
|---|---|---|
| **macOS** (Apple Silicon) | [quiet-md-macos-arm64.dmg](https://qynotes.com/#download) | macOS 13 or later |
| **Windows** (x64) | [quiet-md-windows-x64-setup.exe](https://qynotes.com/#download) | Windows 10 version 1809 or later |
| **Linux** (x86_64, experimental) | [quiet-md-x86_64.AppImage](https://qynotes.com/#download) | glibc 2.35 or later (Ubuntu 22.04 and newer) |
| **macOS** (Intel) | [quiet-md-macos-x86_64.dmg](https://qynotes.com/#download) | macOS 13 or later |

- **macOS**: open the `.dmg` and drag QingYu onto the Applications shortcut beside it, then open it from Applications. The app and the disk image are signed and notarized by Apple. The `.zip` on the Releases page holds the same app; it is what in-app updates download. Or install it with Homebrew: `brew install --cask quiet-md` (this also puts `qingyu` on your PATH).
- **Windows**: run the installer. By default it installs for the current user only, and uninstalling never deletes your notes. If SmartScreen appears on first launch, click **More info → Run anyway**.
- **Linux** (experimental): `chmod +x quiet-md-*.AppImage` and run it; without FUSE, add `--appimage-extract-and-run`. AppImage 0.1.10 and later support in-app updates; older Linux versions need a one-time manual install. Interactive testing so far covers Omarchy on Wayland; see the [Linux notes](CONTRIBUTING.md#linux-experimental).

You can also download from [quiet.md](https://qynotes.com/en/). Every release and its SHA-256 checksums are on [GitHub Releases](https://github.com/appdev/QingYu/releases).

On first launch, QingYu opens straight into a **Quiet Notes** folder in your Documents (or the `Quiet.md` folder an earlier version made there) with a **Getting started** guide — a ten-minute tour of the main features. Existing notes are never overwritten. Add other folders or bring notes from other apps whenever you like, from the File menu.

## Use with AI agents

> **Requires QingYu 0.2.0 or later.** The Agent settings page and the `qingyu` commands the skill relies on arrive in 0.2.0; earlier versions may not have `qingyu` at all. If `qingyu` isn't found, a command is unknown, or Settings has no Agent, update to the latest QingYu from [quiet.md](https://qynotes.com).

Two pieces: the `qingyu` command line tool, which ships inside the QingYu app, and the agent skill in [`skills/quiet-md`](skills/quiet-md/SKILL.md), which teaches the agent to use it.

1. **Install the skill** with the [skills](https://github.com/vercel-labs/skills) CLI (needs Node.js):

   ```sh
   npx skills add s1dashu/quiet-md -g -y -a claude-code   # or -a codex, …; leave out -a to choose
   ```

2. **Put `qingyu` on your PATH.** macOS: Settings › Agent › Install Command (设置 › Agent › 安装命令行工具) links `qingyu` into `~/.local/bin`. You can also use `ln -sf /Applications/Quiet.app/Contents/MacOS/qingyu ~/.local/bin/qingyu`. Windows: the installer adds it to your PATH (open a new terminal). Linux: `bin/qingyu` in the `.tar.gz`, or a link named `qingyu` to the AppImage.

3. **Check:** `qingyu ls` lists the folders QingYu has open.

An agent can do all of this for you. Tell it: *Install the QingYu skill and CLI by following https://github.com/s1dashu/quiet-md/blob/main/docs/AGENT_INSTALL.md*. That page gives each agent (Claude Code, Codex, others) the exact commands.

## Sync with custom S3

Open **Settings › Storage & Sync › Custom S3 Server** and enter your S3-compatible endpoint, bucket, region, prefix and access keys. Connect, then set an encryption key for a new vault or unlock an existing vault with its key. Bind the local note library to sync Markdown notes and images. Use the same prefix and encryption key on other devices.

## Performance

Frame processing time over 100 consecutive operations in a mixed document of **1 million characters** and 549 chapters:

| Operation | P50 | P95 |
|---|---:|---:|
| ⌨️ Typing | **5.06 ms** | 5.78 ms |
| ⌫ Backspace | **4.99 ms** | 5.55 ms |
| 🖱️ Scrolling | **2.08 ms** | 4.14 ms |

A 120 Hz display gives each frame 8.3 ms. Even at P95 on a million-character document, there is headroom left.

| | |
|---|---|
| macOS download | ~18 MB |
| Windows installer | ~14 MB |
| Runtime | No WebView, no Electron, no background services |

<sub>Apple M5 Pro / 48 GiB, macOS 26.5, release build. Methodology and scripts to reproduce: [docs/PERFORMANCE.md](docs/PERFORMANCE.md).</sub>

## Contributors

Thanks to everyone who has helped build QingYu. Issues are welcome; for now we prefer them over pull requests. Building, testing and code conventions are in [CONTRIBUTING.md](CONTRIBUTING.md).

[![Contributors](https://raw.githubusercontent.com/s1dashu/quiet-md/contributors-assets/docs/images/contributors.svg?v=1)](https://github.com/s1dashu/quiet-md/graphs/contributors)

## Community

WeChat users can scan the code below to join our user group. A Discord server is coming soon.

<img src="docs/images/wechat-group.webp" alt="WeChat user group" width="200">

## Recent updates

- **0.2.4** (Dec 9): tabs and split panes, comments, spell checking, a document info row, Markdown properties and a masonry view for pictures; a first sync several times faster, sign-in by email code or Apple, and many sync fixes.
  - **Tabs and split panes**: ⌘T opens a tab, ⌘W closes it, ⇧⌘T reopens one; drag a tab or a sidebar page to a pane's edge to split side by side or stacked; ⌘-click or middle-click opens a tab behind. The page header's + opens the New menu, and Typewriter mode moves to ⌃⌘T.
  - **Comments**: on text, a block or the whole page (⌘⌥M), in a column beside the text; reply, react, @-mention and resolve; a folder's Comments lists them all. Markdown files stay as written, and comments sync.
  - **Sync**: 1,000 notes go up in about 20 s instead of 70 and come down in about 10; sign in with an emailed code or with Apple; Manage Storage frees cloud space; works behind PAC and SOCKS proxies (Settings › Network & Privacy › Proxy); pictures and PDFs anywhere in a folder, empty folders and renamed top-level folders sync.
  - **Writing**: spelling and grammar checking with the system's checker; a row under the title with when a note was created and modified; front matter as a properties panel; Markdown reference links (#598).
  - **Folders and tables**: a masonry view for folders of pictures; turn off Wrap lines per table column or data table field; cells copied from WPS or Excel paste as a table; SiYuan databases import as data tables.
  - **Also**: adding a code project no longer asks first; a green update button in the header; Copy Path in the document menu; fixes for Windows attachments (#596) and right-to-left titles (#597).
  - **Android (beta)**: a signed arm64 APK to download from the release page for the first time; it syncs with the same account.
- **0.2.3** (Dec 5): fixes signing in to sync with Google on the desktop, which failed in 0.2.2.
- **0.2.2** (Dec 5): Sync across devices (beta), Vim mode, pinyin search, justified text and first-line indent, a sort of its own for each folder, full keyboard control, and Mermaid diagrams are back; almost no CPU at rest; Markdown files and Obsidian vaults kept far more faithfully.
- **0.2.1** (Dec 1): the app is now called Quiet, large libraries use far less memory and feel smoother, and many fixes for what people reported after 0.2.0.
- **0.2.0** (Nov 28): folders became the top level, with no separate Home; one design system after shadcn/ui; databases for everyone; Focus, Typewriter and Paragraph Focus writing modes; the `qingyu` command line for AI agents; clearer dark mode; libraries upgrade to FORMAT 6.
- **0.1.14** (Nov 22): regular-expression find and replace; Obsidian `[[wikilinks]]` open their note; Turkish and right-to-left Arabic interfaces; choose interface and document fonts; clean up unused images and files; faster search and bulk delete in large libraries.
- **0.1.13** (Nov 17): boards, a whiteboard ported from Excalidraw, inside a note or as a `.excalidraw` file; version history for every note; French and Arabic interfaces; Copy as Markdown; pasted web images are saved into the library.
- **0.1.12** (Nov 14): drag files from Finder straight into sidebar folders; squircle Home cards; Open in Finder; a minimum window width that keeps room for the note.
- **0.1.11** (Nov 13): the library became real folders with files named by title, migrated automatically with a backup; a new first launch with Obsidian import; Japanese, Spanish and Korean interfaces; display math in Markdown; faster launch and less memory.
- **0.1.10** (Nov 10): pick a document type from the New menu; wide tables scroll sideways; Markdown keeps column alignment.
- **0.1.9** (Nov 8): fixes for Cmd+Q on macOS, window buttons on Windows and selections hidden by highlights.
- **0.1.8** (Nov 9): edit local Markdown files in place; nested folders with drag and undo; lower image memory; an experimental Linux AppImage.
- **0.1.7** (Nov 6): safer multi-window saving and conflict recovery; Markdown exports keep inline attachments.
- **0.1.6** (Nov 6): smoother typing and window switching, wider tables, ⌥ Space for quick notes on macOS; image paste, PDF export and printing on Windows.
- **0.1.5** (Nov 5): renamed to Quiet.md; manage several documents at once; empty the Trash in one step.
- **0.1.4** (Nov 5): in-app updates, verified by signature; dark mode for every theme.
- **0.1.3** (Nov 4): readable sidebar text when macOS is in dark mode.
- **0.1.2** (Nov 4): the standard macOS menus and shortcuts; the Dock icon reopens a window.
- **0.1.1** (Nov 3): first Windows x64 release.

Full notes for each version are on [Releases](https://github.com/appdev/QingYu/releases).

## License

The code is licensed under [MIT](LICENSE). Third-party code, fonts and assets are listed in [THIRD_PARTY.md](THIRD_PARTY.md).

The following are not covered by the MIT license and should be replaced in forks:

- The Nucleo icons in `assets/icons/` (82) and `assets/editor-icons/` (24) are under a commercial Nucleo license. Do not extract or redistribute them on their own.
- The name "Quiet" and the app icon.

## Star History

<a href="https://www.star-history.com/#s1dashu/quiet-md&type=date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=s1dashu/quiet-md&type=date&theme=dark" />
    <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=s1dashu/quiet-md&type=date" />
  </picture>
</a>
