# qingyu CLI：设计与路线图

目标：让 Quiet 的文档库成为人和 Agent 共用的知识库。人用应用，Agent 用 `qingyu`。两边读写同一批普通文件，互不打断。实现以 `crates/cli` 的代码为准，和本文对不上时以代码为准。

## 原则

1. **文件是底座，CLI 是上限。** 文档库本身就是 Agent 能直接读的普通文件夹（`.xml`、`.md`、`.excalidraw`、`.sqlite`）。CLI 不替代读文件，它提供的是文件做不到的事：
   - 按结构定位块
   - 改写时保持格式合法
   - 移动时改写链接
   - 并发保护
   - 跨文档一次事务
2. **两层入口，同一套实现。**
   - shell 命令做单步操作。
   - `qingyu run` 在沙箱 QuickJS 里跑脚本，做循环、筛选和多步操作。
   - 两者都是 `Session::call(op, json)`。`qingyu call` 和 `qingyu mcp` 也走它。新能力只加一处。
3. **Agent 能自己纠错。**
   - 错误都带稳定的 code、message 和 hint。
   - 退出码分类：2 用法，3 找不到，4 版本冲突，1 其他。
   - 写操作支持 `--dry-run`（只出 diff）和 `--expect-rev`。
   - 脚本失败就什么都不写。
4. **输出省 token。** 默认输出紧凑文本，`--json` 给全字段。长文档先给大纲，读的时候按章节取。
5. **不和应用抢。**
   - 写入走引擎同一套 `Store`：文档库写锁、原子写、版本历史快照、链接改写。
   - 应用开着时，能自动接收外部改动的就接收。接收不了的，冲突要能看见，不能静默覆盖。
6. **GUI 能做的，CLI 都能做**（用户 2026-11-26 定）。用户在应用里能做的每个操作，CLI 都要能做同样的动作，功能才算闭环：管理侧栏里的文件夹、在应用里打开并定位到某一块，也算在内。新增 GUI 操作时同时想好对应的 CLI 命令；暂时没有的，记在下面「GUI 操作 → CLI 命令」表里。

## 现状

- **文档库在哪：** 和应用一样，是这台电脑上应用打开的全部顶层文件夹，也就是主页（唯一的根）下的文件夹，见 [workspaces.md](workspaces.md)。CLI 用 core 的 `TopFolders::entries()` 读同一份 `folders.json`（设了 `QUIET_MD_HOME` 就只有那一个文件夹，测试用 `QUIET_MD_FOLDERS` 指向临时的列表），顺序也一样；只有 `qingyu folders add|remove` 写它（见下面「和应用联动」）。每个顶层文件夹用 `Store::open_for_tools` 打开：文件夹不在了就标为不可用，不会新建；崩溃留下的副本留给应用恢复。
- **路径从主页算起**（用户 2026-11-24 定：只有主页是根，顶层文件夹就是普通文件夹，所以没有专门挑顶层文件夹的参数）：
  - 路径第一段是顶层文件夹名（不分大小写），如 `Quiet.md/工作/周报`；也接受磁盘上的绝对路径。CLI 输出的所有路径都是这种从主页算起的路径。
  - `qingyu ls` 不带参数列出主页下的顶层文件夹：名字、磁盘位置、key、文档数，或打不开的原因（`--json` 里 `top: true`）。`qingyu ls -r` 列出全部。增删顶层文件夹用 `qingyu folders add|remove`。
  - 两个顶层文件夹重名：第一段报 `ambiguous`，列出两边的磁盘路径和 key；用 key 当第一段就能指定。
  - 只有一个文档的路径或标题，可以不带顶层文件夹；多个文档同名报 `ambiguous`，列出各自从主页算起的路径。按 id 直接定位（id 跨文件夹唯一，W14）。
  - 新建、建文件夹、导入的落点：`--in` 指的文件夹，否则第一个能打开的顶层文件夹（和应用一致）；输出的路径写明落在哪里。`--in` 的第一段不是顶层文件夹名时，按文件夹路径或名字在所有顶层文件夹里找，唯一才用。
  - 回收站、版本历史按顶层文件夹各自处理；`untrash` 放回原处。`mv` 移到另一个顶层文件夹时，和侧栏拖过去一样走 `Store::move_across`：文件搬过去，id 不变，别处对它的提及照样有效（2026-12-03，cli-parity）；移到主页本身报 `bad_args`。
  - `--library DIR`：只操作这一个文件夹，路径从它里面算起，不带名字。
  - 一个顶层文件夹都没有：`no_library`。
  - 写入走各顶层文件夹自己的 `Store`（各自的写锁），CLI 不另加全局锁。
  - **跨文件夹链接**：`[[…]]` 和指向库内文件的链接都经 `Session::find_linked` 解析（`insert`、`replace`、`set`、`new --md`、`links`、`qingyu run`、`qingyu mcp` 共用）：
    - 先按 id 找，在哪个顶层文件夹都行；
    - 再在当前文档所在的顶层文件夹里按路径或标题找（新建文档以落点为准），这一步有多个同名照旧报 `ambiguous`；
    - 当前文件夹里没有，再到其他可用的顶层文件夹里找；`[[顶层文件夹/路径]]` 直接指那一个。每个文件夹各自匹配：只有一个文档匹配就用它；匹配落在多个文件夹里，或一个文件夹里有多个，就报 `ambiguous`，列出每个候选的路径、所在文件夹和 id，提示写成 `[[id]]`。不会替用户挑一个。
    - 按 Markdown 读出时，提及写回 `[[去掉扩展名的路径]]`；从当前文档所在的顶层文件夹解析回去会指向别的文档时，写带扩展名的路径，还不行就写 `[[id]]`。这样读出的内容能原样写回（`Session::wiki_name`）。
- **读：**
  - `ls`、`find`（多词、排序）、`outline`、`read`（md/text/xml/json；可按 ref、章节或去掉标题的章节读；默认上限 40k 字符）
  - `blocks`（按类型、文字、完成状态筛选）、`links`、`check`
- **写：**
  - 文档和文件夹：`new`（文档、Markdown、画板、数据表，`--child-of` 新建子文档）、`mkdir`、`rename`、`mv`（含跨顶层文件夹、`--before/--after/--start/--end` 排序）、`rm`、`duplicate`、`pin|unpin`，文件夹用末尾的 `/` 指明（`工作/`），一次可以给多个
  - 文档本身：`info`（文档信息）、`props`（图标、封面、页宽、阅读模式、引用列表、目录、信息栏）、`convert`（Markdown 和 Quiet 文档互转）、`export`（下载为 Markdown，画板为 SVG）
  - 块：`insert`、`replace`、`delete`、`move`、`set`（含对齐、底色、文字颜色、高亮），整篇的 `replace-text`（全部替换）和 `tidy-spacing`（整理本文空格）
  - 新内容里的 `[[…]]` 会成为 @提及。
- **评论：** `comments`（一篇或一个文件夹里各篇的讨论串，默认只列未解决的）、`comment`（在块上、块里的一段文字上或全文留评论）、`comment reply|edit|solve|reopen|delete`。见下面「评论」一节。
- **数据表：** `table`（按视图、条件、排序、分组读，统计，导出 csv/md），`table add|update|delete|import`，字段 `table field …`，视图 `table view …`，多表 `table new|rename|remove`。见下面「数据表」一节。
- **画板：** `board`，以及 `board add|rm`（Excalidraw 骨架；箭头写两端 id 就能自动连线），`board set`（位置、颜色、透明度、链接）和选中菜单的动作（复制、图层、组合、对齐、分布、翻转、锁定，都走 core 的 `board::actions`）。
- **撤销和导入：** `history`（含 `save|label|delete|copy`）、`restore`、`trash`（含 `purge`、`empty`）、`untrash`、`import`（文件、整个文件夹、思源笔记）、`settings`（回收站天数、保留版本数）、`assets`（未使用的图片和附件，`clean` 清理）。
- **Git 历史（Agent 安全网，docs/design/agent-safety-net.md）：** 文件夹开了 Git 历史时，每条写入命令、每次 `qingyu run` 在写入后提交一次，作者是 Agent 名（按环境变量认出 Claude Code、Codex 等，认不出写「命令行」）；写入前先把文件夹里没记录的改动以「你」提交。`qingyu git on|off|always on|off|status` 开关，`qingyu log [DOC]` 看历史，`qingyu revert COMMIT` 撤回一次（之后又改过的文件合并保留后来的改动）。没开历史的文件夹照常写入，输出里提示 `qingyu git on`。只写 `refs/qingyu/history/<库 id>`，不碰用户的分支和暂存区；云盘里的文件夹仓库放本机。
- **批量：** `qingyu batch` 一次提交一串操作，一个失败就都不写。
- **和应用联动：** `folders`（列出、`add`、`remove` 顶层文件夹）、`open`（在应用里打开文档并定位到块，或打开文件夹页、回收站），`new --open`。见下一节。
- **脚本：**
  - `qingyu run`：沙箱，60 秒超时，512MB 内存。整个脚本是一次事务。
  - 脚本的 `lib` API 和命令一一对应。
- **给 Agent：**
  - 配套 skill 在仓库根的 `skills/quiet-md/`（`SKILL.md` 加 `references/guide.md`），用社区通用的 skills CLI 安装：`npx skills add s1dashu/quiet-md`（Claude Code 装到 `~/.claude/skills/`，Codex 装到 `~/.agents/skills/`）。`references/guide.md` 也编进二进制，`qingyu guide` 输出它，是唯一来源；原来的 `qingyu skill install` 删掉了。SKILL.md 先教 Agent 检查和安装 CLI（见下面「分发」），再教用法，不提 MCP。只有一个 skill，不按功能拆分：触发描述覆盖「笔记、笔记库、周报、待办」等说法，正文是核心用法和在别人库里干活的规矩（先读后写、少改多加、批量改先 dry-run、写完告诉用户改了哪些路径、改错用 history 撤销）。
  - `qingyu guide`（完整指南，`qingyu skill` 是它的别名）和 `qingyu help CMD`
  - `qingyu mcp`（两个工具）
- **和应用共存：**
  - 共用 `Store` 的写锁。
  - 每次保存都存版本快照。
  - 应用里打开的同一篇文档，编辑器干净时自动载入 CLI 写入的内容。

代码在 `crates/cli/src`，各文件的分工：

| 文件 | 内容 |
| --- | --- |
| `session.rs` | 文档、块和提交 |
| `entries.rs` | 文档和文件夹当同一种条目：重命名、移动（含跨顶层文件夹和排序）、删除、置顶、副本；`info`、`props`、`convert`、`export` |
| `tables.rs` | 数据表：打开、读（查询、统计、导出）、行的增改删 |
| `table_schema.rs` | 数据表：字段、视图、多表、导入 |
| `boards.rs` | 画板 |
| `comments.rs` | 评论：列出、新建、回复、改回复、解决、重新打开、删除 |
| `library.rs` | 版本历史、回收站、设置、未使用资源、导入（文件、文件夹、思源） |
| `js.rs`、`prelude.js` | 脚本 |
| `mcp.rs` | MCP 服务 |
| `app_control.rs` | 和应用联动：`folders`、`open` |
| `help.rs` | 每个命令的帮助 |
| 仓库根 `skills/quiet-md/` | 配套 skill；`references/guide.md` 即 `qingyu guide` 的指南，编进二进制 |
| `usage.rs` | 匿名用量统计 |

测试在 `crates/cli/tests/cli.rs`，数据表的在 `crates/cli/tests/tables.rs`，和界面对齐的那批命令在 `crates/cli/tests/parity.rs`（每个命令至少一个用临时文档库的测试）。

## 和应用联动：folders 与 open

用户 2026-11-26：「CLI 要能在 Quiet 里添加文件夹，能做路径操作，能打开文档并定位到某个位置。」

**`qingyu folders`**（`app_control.rs`）
- 不带参数列出顶层文件夹：名字、磁盘路径、key，新建默认落到的那个标 `default`，打不开的写原因。
- `add PATH`：等同侧栏的「添加文件夹」，用 core 同一份 `TopFolders::check` / `TopFolders::add` 写 `folders.json`：原位打开、不复制，在里面建 `.quiet/`。已经打开的报 `already_open`；磁盘根和主目录和应用一样拒绝（错误码 `too_broad`，提示分别添加文稿、桌面等文件夹）。在已打开的文件夹里面、或包含已打开的文件夹都可以添加（嵌套，见 workspaces.md 2.6）。应用遇到文件很多的文件夹（不算依赖和构建产物）会先问（`shown::survey`），CLI 报 `confirm`，加 `--force` 才添加。系统文件夹（/System、/Library、/usr 等）也和应用一样拒绝（`AddError::System`，同样报 `too_broad`，提示添加存放笔记的文件夹）。
- `remove NAME|PATH|KEY`：等同「从侧栏移除」，只改列表，磁盘上的文件和 `.quiet/` 原样保留。
- 两者都支持 `--dry-run`。设了 `QUIET_MD_HOME`（列表固定）时报 `fixed`。
- **应用跟着变：** `local_folders::follow_folder_list` 每 2 秒在后台读一次 `folders.json`，和内存里的列表按 key 比较（`TopFolders::changed_elsewhere`）。多出来的按文件里的 key 打开（`TopFolders::adopt`，不重写列表）；少了的，每个窗口先放下里面打开的文档（未保存的先存，没存完就等下一轮），再从列表移除。新加的按「添加文件夹」同样的方式在后台列出。应用自己写的列表和内存一致，不会触发。选文件轮询而不是 URL 通知：应用没开时 CLI 照样能改，下次启动读到；应用开着时不依赖系统转发。
- 已知限制：CLI 和应用在同一个 2 秒窗口里各自改列表，后写的一方会覆盖先写的一方（应用没有合并文件里的改动）。

**`qingyu open`**
- `qingyu open DOC[#REF]`：CLI 先在磁盘上解析文档和块（REF 和 `read` 的一样：`#3~k7f2`、`#2.1`、标题文字），把块换成带指纹的位置 ref，拼成 `quietmd://open?top=<key>&doc=<id>&block=%233~k7f2`，交给系统打开（macOS `open`，Windows `rundll32 url.dll,FileProtocolHandler`（`start` 是 cmd 内建命令，链接里的 `&` 会被当成命令分隔符），Linux `xdg-open`）；应用没开就会被启动。`--dry-run` 只打印链接。
- `qingyu open --folder FOLDER`：`quietmd://open?top=<key>&folder=<id>`，打开文件夹页；只给顶层文件夹时打开它自己的页（`qingyu open 工作` 不是文档时也按文件夹处理）。`qingyu open --trash`：`quietmd://open?view=trash`。`qingyu new … --open` 写完后打开新文档。
- `--library DIR` 时，那个文件夹要在应用的列表里（按路径找应用用的 key），否则报 `not_open`。
- 测试设 `QUIET_MD_OPEN_LOG=<文件>`：链接追加写进这个文件，不交给系统（各平台一样）。
- **链接格式和安全**（`fdl_core::app_url`）：只有 `open` 一种动作，只做导航，不写、不执行任何东西。参数只认 `top`、`doc`、`block`、`folder`、`view`，每个最多一次；`top`、`doc`、`folder` 只能是 id 字符（字母数字和 `._:-`，最长 200）；`block` 必须是 ref 格式；`view` 只认 `trash`；链接最长 2048。有任何一项不对，整条拒绝，应用提示「无法打开链接」。找不到文档或文件夹（被移走、文件夹不在侧栏）给出提示，不崩。
- **应用端**（`local_files.rs`）：macOS 的 `on_open_urls`，Windows / Linux 的命令行参数，都进 `Incoming`；等窗口列完文件夹再处理链接（`Workspace::open_link`）。文档按 id 找（跨文件夹唯一），`try_open` 打开后用 `block_ref::locate` 找块：位置上的块指纹对得上就用它，否则用全文唯一同指纹的块（块被挪过），再找不到就打开文档并提示「找不到那个块」。找到的块滚到可见（`scroll_to_block`）并进入块选中（`select_block`），和反向链接跳转同一套。块的 ref 规则从 CLI 挪进了 core 的 `block_ref.rs`，两边共用。
- **注册 scheme：**
  - macOS：只有 `scripts/release.sh` 生成的正式包在 Info.plist 里声明 `CFBundleURLTypes`（`quietmd`）。`scripts/preview.sh` 的预览包不声明（2026-11-27 定）：预览包和正式包同时存在时，链接只会交给正式版，`qingyu open` 不会把用户带到一个开发版上。实测（LaunchServices 里注册两个按这两份 Info.plist 做的空壳包，问 `NSWorkspace URLsForApplicationsToOpenURL`）：候选只有正式包；换成改之前的预览 plist，两个都是候选。旧的预览包重新跑一次 `preview.sh` 就会被重新注册，不再认领 `quietmd`。
  - Windows：`packaging/windows/quiet-md.iss` 在 `HKA\Software\Classes\quietmd` 下注册 `URL Protocol`，命令是 `"quiet_md.exe" "%1"`，卸载时删除。验证：装好后在 PowerShell 跑 `Start-Process 'quietmd://open?view=trash'`，或 `qingyu open --trash`，应用应打开回收站；`reg query HKCU\Software\Classes\quietmd\shell\open\command`（全局安装时是 HKLM）能看到命令。
  - Linux：`.desktop` 的 `MimeType` 加 `x-scheme-handler/quietmd`，`Exec` 改成 `%U`（文件以 `file://` 链接传入，`Incoming::from_args` 也接受）。验证：装好 .desktop 后 `xdg-mime query default x-scheme-handler/quietmd` 应返回 `com.s1dashu.quietmd.desktop`（没有就 `xdg-mime default com.s1dashu.quietmd.desktop x-scheme-handler/quietmd`），再 `xdg-open 'quietmd://open?view=trash'`。AppImage 要由 appimaged 之类的工具把 .desktop 装进系统才会注册。
  - **开发时在 macOS 上手动测 URL scheme：**
    - 只测应用怎么处理链接、不经过系统：harness 脚本里的 `url quietmd://…` 步骤（`tools/harness/README.md`），和系统转交走同一个 `Workspace::open_link`。`qingyu open … --dry-run` 打印出 CLI 生成的链接。
    - 连系统转交一起测（推荐，用测试文档库）：`QUIET_MD_HOME=<临时目录> scripts/preview.sh` 起预览包，然后临时给它加上 scheme 并注册：
      ```sh
      app="dist-preview/Quiet.md Preview.app"; pb=/usr/libexec/PlistBuddy; ls=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
      $pb -c 'Add :CFBundleURLTypes array' -c 'Add :CFBundleURLTypes:0 dict' -c 'Add :CFBundleURLTypes:0:CFBundleURLSchemes array' -c 'Add :CFBundleURLTypes:0:CFBundleURLSchemes:0 string quietmd' "$app/Contents/Info.plist"
      codesign --force --sign - "$app"; $ls -f "$app"
      qingyu open --trash        # 或 open 'quietmd://open?view=trash'
      ```
      测完重新跑一次 `scripts/preview.sh`（重写 Info.plist 并重新注册），预览包就不再认领 `quietmd`。同一台机器上还装着正式版时，两个都声明了 `quietmd`，系统挑哪个不固定（和是否在运行无关），在没装正式版的机器上测最确定。
    - 用正式包测：`SIGNING_IDENTITY=- scripts/release.sh` 生成一个 ad-hoc 签名、不公证的正式包（`dist-release.*/Quiet.app`），`lsregister -f` 注册后再 `qingyu open …`。注意它就是正式版：从系统启动时没有 `QUIET_MD_HOME`，打开的是默认文档库。测完 `lsregister -u` 并删掉这个目录，链接回到装好的 Quiet。装着正式版时同样有两个候选。
  - 应用没有单实例：Windows 和 Linux 上，应用开着时再打开链接会另起一个进程（macOS 由系统交给正在运行的那个）。做单实例转发之前，这两个平台上的 `qingyu open` 会多开一个窗口。

## GUI 操作 → CLI 命令

按原则 6 维护。2026-12-03（cli-parity）把界面操作系统地过了一遍，补齐了能补的。标记：「有」CLI 有同样的动作；「部分」能做到但不完全一样（写明差在哪）；「只属于界面」是窗口、视图和外观状态，或者离不开 WebView、系统对话框的，CLI 不做（写明原因）。产品里没有标签，表里也就没有。

| 区域 | GUI 操作 | CLI | 状态 |
| --- | --- | --- | --- |
| 侧栏 | 浏览树、展开 | `qingyu ls [F] [-r]`；`--sort place` 是侧栏的手动顺序 | 有 |
| 侧栏 | 添加文件夹…、Obsidian 原位打开 | `qingyu folders add PATH [--force]` | 有 |
| 侧栏 | 从侧栏移除 | `qingyu folders remove NAME\|PATH\|KEY` | 有 |
| 侧栏 | 重命名顶层文件夹 | `qingyu folders rename NAME NEW`（`TopFolders::rename`） | 有 |
| 侧栏 | 拖拽排列顶层文件夹 | `qingyu folders order NAME…`（`TopFolders::arrange`） | 有 |
| 侧栏 | 拖拽移动文档、文件夹（含到另一个顶层文件夹） | `qingyu mv ITEM… FOLDER`（同一顶层 `move_in_tree`，跨顶层 `move_across`） | 有 |
| 侧栏 | 拖拽重排（手动顺序） | `qingyu mv ITEM --before\|--after ITEM \| --start \| --end [--in F]` | 有 |
| 侧栏 | 从访达拖文件、文件夹进来 | `qingyu import PATH… --in F` | 有 |
| 侧栏 / 文档菜单 | 添加到「置顶」/ 移除（文档和文件夹） | `qingyu pin\|unpin ITEM…` | 有 |
| 文档菜单 | 创建副本（文档和文件夹） | `qingyu duplicate ITEM [TITLE]` | 有 |
| 文档菜单 | 打开、定位到块 | `qingyu open DOC[#REF]` | 有 |
| 文档菜单 | 在新窗口中打开 | — | 只属于界面（窗口；`qingyu open` 打开到现有窗口） |
| 文档菜单 | 移动到、重命名、删除 | `qingyu mv`、`qingyu rename`、`qingyu rm` | 有 |
| 文档菜单 | 复制为 Markdown | `qingyu read DOC[#REF] --as md` | 有 |
| 文档菜单 | 下载为 › Markdown（仅文本 / 所有内容） | `qingyu export DOC --to F.md [--all]`（和应用共用 `markdown::export_to`） | 有 |
| 文档菜单 | 下载为 › PDF、打印 | — | 只属于界面（排版和出 PDF 靠 WebView，在界面 crate） |
| 文档菜单 | 文档信息 | `qingyu info ITEM`（字数、字符数和应用共用 `doc_stats`） | 有 |
| 文档菜单 | 转换为 Markdown / Quiet 文档 | `qingyu convert DOC --to md\|doc [--force]`（会丢的内容先列出，和应用的确认框一致） | 有 |
| 文档菜单 | 版本历史：看、比较、恢复 | `qingyu history`、`qingyu restore` | 有 |
| 版本历史 | 保存当前版本、命名、删除、另存为副本 | `qingyu history save\|label\|delete\|copy` | 有 |
| 文档菜单 | 查找和替换 › 全部替换 | `qingyu replace-text DOC FIND WITH [--regex]`（和应用共用 `fdl_core::find`） | 有 |
| 文档菜单 | 查找和替换 › 逐个替换、上一个 / 下一个 | `blocks --grep` 找到后 `set`/`replace` | 部分（逐个跳转是界面上的光标操作） |
| 文档菜单 | 整理本文空格 | `qingyu tidy-spacing DOC`（`Core::space_document`） | 有 |
| 文档菜单 | 页宽、阅读模式、显示引用列表、目录、文档信息栏 | `qingyu props DOC --width/--reading/--refs/--outline/--info-row` | 有 |
| 文档菜单 | 打字机、段落聚焦、专注、置顶窗口、快捷键 | — | 只属于界面（窗口和视图状态，不存进文档库） |
| 文档 | 文档图标、封面（含位置） | `qingyu props DOC --icon/--cover/--cover-x/--cover-y` | 有（应用里的预设封面图要在应用里选） |
| 属性栏 | 属性的值、类型、列表项、重命名、删除、源码 | `qingyu props DOC --set/--type/--add/--remove/--rename/--unset/--yaml`，`qingyu props DOC` 列出 | 有 |
| 文档 | 编辑正文：插入、转换、移动、缩进块、待办 | `insert`/`replace`/`delete`/`move`（`--into` 即缩进）/`set` | 有 |
| 文档 | 块菜单 › 对齐、背景色、文字颜色、高亮 | `qingyu set DOC#REF --align/--bg/--color/--highlight` | 有 |
| 文档 | 行内格式（粗体、链接、行内颜色…） | `replace`/`set --text` 写行内 Markdown | 部分（行内的颜色要用 `--as xml` 读出后整块 `replace` 不了；只有整块的颜色和高亮有参数） |
| 新建菜单 | 文档、Markdown、数据表、画板、文件夹 | `qingyu new T [--kind …]`、`qingyu mkdir` | 有 |
| 新建菜单 | 新建并打开 | `qingyu new T --in F --open` | 有 |
| 新建菜单 | 新建子文档 | `qingyu new T --child-of DOC`（`Store::create_child`） | 有 |
| 新建菜单 | 快速笔记窗口 | `qingyu new T --in <快速笔记文件夹>`（`qingyu settings` 显示是哪个） | 部分（窗口只属于界面；快速笔记文件夹只读，要在应用里改） |
| 文件夹页 | 打开文件夹页 | `qingyu open --folder F` | 有 |
| 文件夹页 | 批量创建副本、移动到、删除 | `mv`/`rm`/`pin` 一次多个，或 `qingyu batch` | 有 |
| 文件夹页 | 宫格/列表、排序方式、文件夹优先 | `ls --sort` | 只属于界面（视图偏好） |
| 文件夹页 / 侧栏 | 在访达中显示 | `qingyu info ITEM` 给出磁盘路径 | 只属于界面 |
| 文件夹页 / 侧栏 | 复制路径、复制相对路径（右键菜单，当前文档 ⌥⇧⌘C / ⌥⇧⌘R，#549） | `qingyu path DOC\|FOLDER [--relative]`；复制出来的绝对路径和相对路径（Windows 的反斜杠也行）每个命令都能当 DOC 用 | 有 |
| 搜索 | 搜索 | `qingyu find` | 有 |
| 评论 | 看一篇的评论（评论栏、显示已解决） | `qingyu comments DOC [--status open\|solved\|all]` | 有 |
| 评论 | 所有评论、文件夹的评论 | `qingyu comments [--in F] [--status …]` | 有 |
| 评论 | 选中文字 › 评论（⌘⌥M）、块菜单 › 评论 | `qingyu comment DOC#REF TEXT [--quote P [--occurrence N]]` | 有（CLI 一次只能选一个块里的文字，跨块的选区要在应用里） |
| 评论 | 全文评论 | `qingyu comment DOC --page TEXT` | 有 |
| 评论 | 回复、编辑、删除回复、解决、重新打开、删除评论 | `qingyu comment reply\|edit\|solve\|reopen\|delete DOC ID …` | 有 |
| 评论 | 设置 › 编辑 › 评论署名 | `--author NAME`、`QUIET_AUTHOR` | 部分（CLI 不读应用的署名设置，默认用系统账户名） |
| 导入 | 导入 Markdown / TXT / DocxXML / CSV / Excalidraw | `qingyu import FILE…` | 有 |
| 导入 | 导入文件夹、Obsidian 导入副本、Typora、其他 Markdown 文件夹 | `qingyu import DIR`（层级、front matter 和文件时间、`![[嵌入]]`） | 有（实现见下面「导入」） |
| 导入 | 思源笔记 | `qingyu import <工作空间\|data\|笔记本\|.sy.zip>`（core `siyuan::import`），报告在 JSON 的 `siyuan` 里 | 部分（应用另建一篇「导入报告」文档，CLI 只输出报告，不建文档） |
| 导入 | 打开 Markdown 文件…（原位编辑库外文件） | — | 只属于界面（「本机文件」只在打开它的窗口里存在；CLI 直接读写那个文件即可） |
| 回收站 | 打开回收站、列出、恢复 | `qingyu open --trash`、`qingyu trash`、`qingyu untrash NAME…` | 有 |
| 回收站 | 彻底删除、清空回收站 | `qingyu trash purge NAME… --force`、`qingyu trash empty --force` | 有 |
| 回收站 / 设置 › 编辑 | 回收站自动删除天数、每篇保留的版本数 | `qingyu settings [--trash-days N] [--history-limit N]` | 有 |
| 文件夹的 ⋯ | 检查未使用资源 | `qingyu assets`、`qingyu assets clean [NAME…]` | 有 |
| 设置 › 编辑 | 快速笔记存到哪个文件夹 | `qingyu settings` 显示 | 部分（只读：它是应用的偏好，不在文档库里） |
| 设置 › 同步 | 迁移旧版布局 | — | 只属于界面（要用户在应用里同意；CLI 打开旧布局时照样能读写） |
| 设置 › 关于 | 导入最新的开始指南 | `qingyu guide import` | 有 |
| 设置 › 其他 | 语言、主题、字体、动画、快捷键、检查更新、匿名统计 | `qingyu telemetry` 管 CLI 自己的统计 | 只属于界面 |
| 文件操作撤销 | ⌘Z 撤销移动、删除 | `--dry-run`、`untrash`、`history`/`restore` | 只属于界面（撤销栈在窗口里） |
| 数据表 | 行、字段、视图、筛选排序分组、统计、导入导出 | `qingyu table …` | 有 |
| 数据表 | 复制记录、拖动记录、复制字段 | `qingyu table duplicate`、`qingyu table move`、`qingyu table field duplicate` | 有 |
| 画板 | 列出、加、删元素，导出 SVG | `qingyu board`、`board add\|rm`、`qingyu export BOARD --to F.svg` | 有 |
| 画板 | 移动、颜色、透明度、链接、锁定 | `qingyu board set`、`board lock\|unlock` | 有 |
| 画板 | 复制、图层、组合、对齐、分布、翻转 | `qingyu board duplicate\|front\|back\|forward\|backward\|group\|ungroup\|align\|distribute\|flip` | 有 |
| 画板 | 改元素文字、缩放、旋转、画笔 | 删掉重加（`board rm` + `board add`） | 部分（文字重排和缩放要量字，CLI 只有近似量法，先不做） |

### 给程序调用的输出（稳定）

- `--json`（或 `--format json`）时，正常结果写到 stdout，是一个 JSON；出错写到 stderr：`{"error":{"code","message","hint"}}`，`hint` 可能没有。字段只增不改名，新字段都是可选的。
- 退出码（`fail.rs` 的 `exit`）：0 成功；2 `usage`、`bad_args`、`bad_formula`；3 `not_found`、`bad_ref`、`stale_ref`、`ambiguous`、`ambiguous_ref`；4 `stale_rev`、`conflict`；其余都是 1（`io`、`confirm`、`exists`、`bad_kind`、`bad_place`、`sandbox`、`parse` 等）。
- 常用错误码：`usage`（命令写错）、`bad_args`（参数值不对）、`not_found`、`ambiguous`（多个匹配，message 里列出候选）、`stale_rev`（`--expect-rev` 对不上）、`confirm`（会删掉或丢内容，加 `--force`）、`exists`（目标文件已存在）、`top_folder`（顶层文件夹请用 `qingyu folders`）、`bad_kind`（这种块或文件不能这样改）、`bad_place`（放不到那里）、`sandbox`（脚本里不能读写库外的文件）、`fixed`（`QUIET_MD_HOME` 固定了文件夹列表）。
- 写操作的输出：`{"results": [每个操作的结果], "changes": [{"path", "action", …}], "committed": true|false}`；`--dry-run` 时 `committed` 是 false，`changes` 里的 action 以 `would` 开头。单个操作时 `results` 的那一项也直接合并在最外层。
- 各命令的结果字段（`results` 里的那一项）：

| 操作 | 字段 |
| --- | --- |
| `rename`/`mv`/`trash`/`pin`/`unpin`/`duplicate` | `path`、`id`、`kind`（doc/md/board/table/folder）；`mv` 加 `to`、`across`；`duplicate` 加 `duplicate`（新标题） |
| `info` | `path`、`id`、`kind`、`title`、`folder`（顶层文件夹）、`created`、`modified`、`pinned`、`icon`、`disk`；文档加 `words`、`chars`、`size`、`versions`、`rev`；文件夹加 `documents`、`folders`、`note` |
| `props` | `path`、`icon`、`cover`（`{src,x,y}` 或 null）、`width`（standard/wide/full）、`reading`、`refs`、`outline`、`info_row`（`"off"` 或 `["created","modified"]` 的子集） |
| `convert` | `path`、`to`（md/doc）、`loses`（会丢的内容，如 `icon_cover`、`colors`）、`unchanged` |
| `export` | `path`、`file`、`format`（md/svg/excalidraw）、`all`、`missing`（没能复制的图片数）、`assets` |
| `import` | `path`、`import`（file/folder/siyuan）、`to`；提交后 `changes` 那一项加 `documents`、`failed`，思源加 `siyuan`：`notebooks`、`documents`、`failed`、`degraded`、`block_refs`、`broken_refs`、`embeds`、`queries`、`databases`、`missing_assets`、`attributes` |
| `comments` | 一篇：`path`、`rev`、`comments`；不带 DOC：`documents`：`[{path, rev, comments}]`，只列有符合条件的评论的文档。每条讨论串：`id`、`status`（open/solved）、`anchor`（text/block/page/deleted）、`quote`、`refs`（锚点所在块的 ref）、`author`、`at`、`replies`（`[{id, author, at, edited?, text}]`，`text` 是行内 Markdown，第一条就是评论本身），解决了的加 `solved_by`、`solved_at`；时间都是 UTC 的 ISO 8601 |
| `comment_add` | `path`、`added`（新讨论串，字段同上） |
| `comment_reply` / `comment_edit` / `comment_solve` / `comment_reopen` / `comment_delete` | `path`、`id`、`done`（回复的 id，或 true）、`comment`（改完的讨论串）；讨论串被删掉时没有 `comment`，有 `deleted: true` |
| `replace_text` / `tidy_spacing` | `path`、`replaced` / `spaces` |
| `set` | `path`、`set`（块的 ref） |
| `trash_purge` | `purge`：`[{folder, title, id}]` |
| `settings` | `folders`：`[{folder, key, trash_days, history_limit}]`、`quick_note_folder` |
| `assets` / `assets_clean` | `unused`：`[{path, size}]` |
| `version_*` | `path`；`version_copy` 提交后在 `changes` 里给出新文档 |
| `table_duplicate` / `table_move` / `table_field_duplicate` | `src`；`added`（行 id）/ `moved`、`changed` / `added`（字段名）、`type` |
| `board_act` / `board_set` | `path`、`action`、`changed`、`added`（复制出的元素 id）、`group` / `path`、`set`、`changed` |

底层操作 `load`（`qingyu call load`，返回文档的路径、标题、rev 等，脚本里的 `lib.doc` 用它把文档载入脚本）和 `qingyu open`（在应用里打开）是两回事。`load` 原来叫 `open`，2026-11-27 改名，免得和 `qingyu open` 混淆。旧名 `open` 作为别名保留一个版本：`qingyu call open`、`lib.call("open")` 仍可用，help 里不再列出，每次调用在 stderr 提示改用 `load`，下一个版本删除。`qingyu open` 不经过 `Session::call`，脚本和 MCP 里也没有它：在应用里开窗口不该在沙箱脚本里发生。

## 评论

2026-12-06 加（设计见 [comments.md](comments.md)）。命令以 `crates/cli/src/help.rs` 为准：

```
qingyu comments [DOC] [--in FOLDER] [--status open|solved|all] [--all] [--solved]
qingyu comment DOC#REF TEXT [--quote PHRASE [--occurrence N]] [--author NAME]
qingyu comment DOC --page TEXT [--author NAME]
qingyu comment reply DOC ID TEXT [--author NAME]
qingyu comment edit DOC ID --reply RID TEXT
qingyu comment solve DOC ID [--author NAME] | qingyu comment reopen DOC ID
qingyu comment delete DOC ID [--reply RID]
```

- **列出**：`comments DOC` 是一篇的；不带 DOC 是 `--in` 文件夹（含子文件夹）里所有有评论的文档，不带 `--in` 是整个文档库。默认只列未解决的，`--status solved|all`（或 `--solved`、`--all`）。文字输出每条一行：id、状态、锚在哪（块的 ref 和引用原文；`全文`；锚点文字被删了是 `原文已删除「…」`），下面缩进列出每条回复；`--json` 见上面的字段表。
- **新建**：`DOC#REF` 指一个块。`--quote` 只评论块里的这段文字，出现多次时报 `ambiguous`，用 `--occurrence N`（从 1 数）挑；不带 `--quote` 评论整块的文字；图片、代码块、画板、数据表这些没有可标记文字的块评论整块（这时不能带 `--quote`）。`--page` 是全文评论。TEXT 可以写行内 Markdown（链接、**粗体**）。
- **署名**：`--author`，否则环境变量 `QUIET_AUTHOR`，否则系统账户名。Agent 写自己的名字（`Claude`、`Codex`），用户在应用里一眼能分出哪条是 Agent 回的。`solve` 的 `--author` 记在「由谁解决」里。
- **回复和处理**：`reply` 回复，`edit --reply RID` 改一条回复（会记 `edited`），`solve` / `reopen` 解决、重新打开，`delete` 删讨论串；`delete --reply RID` 删一条回复，删第一条（评论本身）或最后剩下的一条等于删掉整个讨论串（和飞书一样）。ID 从 `qingyu comments DOC` 来；不存在报 `not_found`，提示用 `--status all` 看。
- **和正文编辑的关系**：锚点是文字上的标记，`insert`、`replace-text` 这些编辑不碰被评论的文字时锚点跟着走；被评论的文字被改写、删掉（`set --text` 重写整块就会）时锚点没了，讨论串留着，显示「原文已删除」，照样能回复、解决。所以「按评论改正文 → 回复 → 解决」这个流程里锚点丢了是正常的。
- 每个写命令都和其他写命令一样走 `editor::Core`、一次提交、存版本，支持 `--dry-run` 和 `--expect-rev`；Markdown 页的评论在提交时写进 sidecar（`.quiet/comments/`），正文文件不变。
- **脚本**：`doc.comments({status})`、`doc.comment(ref, text, {quote, occurrence, author})`（`ref` 为 null 是全文评论）、`doc.reply(id, text, {author})`、`doc.editReply(id, replyId, text)`、`doc.solve(id, {author})`、`doc.reopen(id)`、`doc.deleteComment(id, replyId?)`，`lib.comments(folder?, {status})`。`qingyu call` 的操作名是 `comments`、`comment_add`、`comment_reply`、`comment_edit`、`comment_solve`、`comment_reopen`、`comment_delete`。
- **还没有**：`read` 的输出不带评论（读评论用 `comments`）；一次评论跨几个块的文字只能在应用里选。

## 分发

`qingyu` 随应用一起发版，不单独发包。各平台怎么拿到（`help.rs` 总帮助末尾、skill 开头「`qingyu` 在不在」一节和这里保持一致）：

- **macOS：** `.app` 里的 `Contents/MacOS/qingyu` 随应用签名、公证。「设置 › Agent › 安装命令行工具」创建 `~/.local/bin/qingyu`，也可以手动用 `ln -s`。包内保留 Homebrew cask 引用的 `Contents/MacOS/quiet`，指向同一程序。
- **Windows：** `package-windows.ps1` 把 `qingyu.exe` 和 `quiet_md.exe` 一起放进安装包（签名时一起签）。安装包有一个默认勾选的任务「Add the qingyu command to PATH」：只改当前用户的 PATH（`HKCU\Environment`），已有就不重复加，取消勾选重装或卸载时去掉，`ChangesEnvironment=yes` 通知正在运行的程序。`self-test-windows.ps1` 检查装好后 `qingyu.exe version` 能跑、PATH 里有安装目录，卸载后没有。
- **Linux：** tar 包里是 `bin/qingyu`。AppImage 也带 `usr/bin/qingyu`：以名为 `qingyu` 的软链接调用（`ln -s …/quiet-md-*.AppImage ~/.local/bin/qingyu`；AppImage 运行时把调用名放进 `ARGV0`），或 `quiet-md-*.AppImage --cli ARGS`，由 `AppRun` 转给 `qingyu`；`package-appimage.sh` 打包后两种都验证。

## 数据表

CLI 能做应用里数据表的大部分事：读视图、按条件查、改字段和视图、管理一个文件里的几张表。全部走引擎同一套编辑（`ops::Doc`：`add_field`、`change_field`、`add_view`、`paste`、`remove_table`…）和查询（`query::run`、`query::stat`、`csv::export`），所以结果和应用一致：改类型按 `field::convert` 转换，双向关联的镜像字段跟着变，删表时指向它的关联变成文字。一次命令或一个脚本里的改动最后一次事务写入；`--dry-run` 列出要改的内容（包括要删的行和它们的标题）；运行中文件被改了报 `conflict`，什么都不写。

| 命令 | `Session::call` op | 脚本 |
| --- | --- | --- |
| `table DOC [--view V] [--where 'F OP V']… [--any] [--sort F[:desc]]… [--group F]… [--fields A,B] [--stats [S,…]] [--as json\|csv\|md] [--limit/--offset]` | `table` | `doc.table({view, where, any, sort, group, fields, stats, as})` |
| `table add` / `update ROW` / `update --where … --set …` / `delete ROW…\|--where …` | `table_add` / `table_update` / `table_delete` | `addRows`、`updateRow(s)`、`updateWhere`、`deleteRows`、`deleteWhere` |
| `table import DOC (--csv FILE\|- \| --rows JSON) [--create-fields]` | `table_import` | `doc.importRows(rows或CSV, {createFields})` |
| `table field add\|change\|rename\|delete` | `table_field_add` / `table_field_change` / `table_field_delete` | `addField`、`changeField`、`deleteFields` |
| `table view DOC`、`table view add\|set\|rename\|delete` | `table_views`、`table_view_add` / `_set` / `_rename` / `_delete` | `views`、`addView`、`setView`、`renameView`、`deleteView` |
| `table new\|rename\|remove DOC NAME` | `table_new` / `table_rename` / `table_remove` | `addTable`、`renameTable`、`removeTable` |

设计取舍：

- **名字跟着飞书和界面走。** 字段类型用 `FieldType::key()`（`single_select`），也接受界面上的中文名（`单选`）；视图类型 `grid|kanban|calendar|gantt|form`（也接受 表格/看板…）；筛选运算符 `= != ~ !~ > >= < <= empty notempty before after`，也接受 等于、包含、为空、早于…；相对日期 `today`、`this_week`、`past_7`…（`DateRef`），也接受 今天、本周、过去 7 天内。
- **条件先校验再用。** 应用里没填完的条件会被忽略；CLI 不这样：字段不存在报 `not_found`，运算符不适用于该字段类型报 `bad_args` 并列出可用的（`query::ops_for`），日期、数字、选项名读不出来也报错。日期字段上的 `<`/`>` 当作 早于/晚于。
- **临时条件叠在视图上。** `--where` 和视图自己的筛选同时成立；视图是「或」时先按视图筛一遍，再按给的条件筛（输出 `where` 写成 `(A or B) and C`）。`--sort`、`--group` 排在视图自己的前面。不带 `--view` 时是整张表，按表里的顺序。分组折叠是界面状态，CLI 读出全部行。
- **值是文字。** 读出的就是应用显示的文字（`field::display_in`）；写入按粘贴解析，单选缺的选项自动加上。关联字段写对方表主字段的文字或 `r12`，找不到报 `not_found`，重名报 `ambiguous`。
- **引擎会悄悄调整的，CLI 改成报错。** 字段、视图、表重名（引擎会改成「名字 2」），主字段改成不能当标题的类型（引擎会保持原类型），删主字段、删最后一个视图、删最后一张表：都报 `bad_args`/`exists` 并说明原因。被别的表关联的表要 `--force` 才删。
- **改字段类型报告丢失。** 输出转换成功和没转过来的格数，并列出前 20 个没转过来的行和原值；删选项报告受影响的格数；删字段报告哪些公式和查找引用会变成 `#引用失效`。
- **公式保存前检查。** `formula::check` 的位置换成字符序号：`bad_formula`（退出码 2），带出错的片段和字段列表。
- **`--stats`** 不指定时按类型给一组（数字 sum/average/min/max，日期 earliest/latest，勾选 checked/unchecked，其他 filled/unique）；带 `--view` 且视图给某列设了统计时用视图的。值是应用页脚显示的文字（`query::stat`）。
- **导入按表头对字段名。** 没有的列默认报错并列出；`--create-fields` 时按 `field::infer_type` 新建。`_id` 列忽略。

不做的：列宽、行高、冻结列、填色规则、分组折叠、看板封面、字段描述以外的说明性设置。这些是看的人的偏好，Agent 不需要，改了也看不出对错。`view set` 也不改视图类型（删了重建即可）。

## 第一版的不足和对应方案

| 问题 | 影响 | 方案 | 本轮 |
| --- | --- | --- | --- |
| 块 id 不跨调用 | 两次调用之间文档被改了，位置 ref 就失效，只能靠 rev 拒绝写入、重新读 | **自校验 ref**：ref 带上内容指纹，如 `#3~k7f2`。位置对得上、指纹也对得上才用。位置对不上时，按指纹在全文找唯一的块（块被挪了也能找到）。找不到再报 `stale_ref`。不改存储格式。 | ✅ |
| 应用开着同一篇 `.xml` 文档 | CLI 写完后，应用编辑器里还是旧内容，下次保存时弹「另一个实例修改」 | 应用把「编辑器没有未保存改动时自动载入磁盘新版本」从 Markdown 扩到所有文档。编辑器有未保存改动时，保留现有冲突提示。 | ✅ |
| CLI 打开文档库有副作用 | `Store::open_at` 会恢复上次异常退出留下的副本，这本该是应用的事 | 加 `Store::open_for_tools`，不做恢复 | ✅ |
| 数据表只读 | Agent 不能往表里加行、改单元格 | 行级操作：`table add/update/delete`，行有持久 id（`r12`）。值按字段类型解析（复用粘贴的解析）。按 sqlite 事务写入，应用按文件戳刷新。 | ✅ |
| 画板只读 | Agent 不能画图 | 画板读成元素列表。写入接受 Excalidraw 骨架（`convertToExcalidrawElements`，最少只要 type/x/y/label），追加到画板，或整体替换。 | ✅ |
| 改错了没法撤回 | Agent 只能手工改回去 | `history`：列出某篇文档的版本，看某个版本和当前的 diff，`restore` 恢复到某个版本（恢复本身也存一次快照）。回收站：`trash` 列出，`untrash` 恢复。 | ✅ |
| 不能导入文件 | 外部的 md/csv/excalidraw 进不了库 | `import FILE… [--in FOLDER]`：md（解析相对路径图片）、DocxXML、csv（转成数据表）、excalidraw | ✅ |
| 搜索太原始 | 只能整串匹配，结果没有排序 | 多个词同时出现才算命中（AND），标题命中和整串命中排在前面，命中多的排在前面 | ✅ |
| 一次读整篇大文档 | 输出可能几万字，浪费上下文 | `read` 默认最多 40k 字符，超出时提示按章节读。`--max-chars 0` 不限。 | ✅ |
| 没有逐命令帮助 | Agent 要读整份指南 | `qingyu help CMD` | ✅ |
| 没有 shell 的 Agent 用不了 | Claude Desktop 之类只能用 MCP | `qingyu mcp`：stdio MCP 服务，只有两个工具：`qingyu`（命令行）和 `quiet_run`（脚本），schema 很小 | ✅ |
| 没装到 PATH | 用户拿不到 `qingyu` | 见「分发」 | ✅（打包脚本） |
| 不知道 Agent 用得好不好 | 设计没验证 | 用模拟文档库和一组真实任务，让不同档位的模型只看 `qingyu guide`（当时叫 `qingyu skill`）去完成，记录成功率、调用次数和卡住的地方，再据此改 | ✅ |
| Windows 没编过 | QuickJS 是 C 代码 | 在 sida-windows 上编译并跑测试 | ✅ |
| CLI 保存不留历史版本 | 原来用 `Store::load` 读文档，没有登记编辑基线，`Store` 不存快照，改错了也无法 `restore` | 改用 `load_for_edit`，和编辑器一样登记基线。`restore` 前强制存一次快照，所以恢复本身也能撤销。 | ✅ |
| 写不出文档之间的链接（评估发现） | `[标题](路径.xml)` 会变成普通网页链接，读出时提及也只剩纯文本，复制章节会丢链接 | 写入时，`[[路径或标题]]` 和指向库内文件的相对链接都转成 @提及；找不到目标就报 `not_found`。按 Markdown 读出时，提及写回 `[[路径]]`，读出的内容可以原样写回。 | ✅ |
| 没法写到某节末尾（评估发现） | 只能写到全文末尾或某块之后，要先查最后一块的 ref | `--end-of 标题`（脚本里是 `{endOf}`） | ✅ |
| 按章节读会带上标题（评估发现） | 拆分文档时，标题既是文档名又出现在正文里 | `--no-heading`（脚本里是 `{heading: false}`），指南里的拆分示例也改用它 | ✅ |
| 看不出每个版本改了什么（评估发现） | `restore` 只能凭时间猜 | `history` 每个版本附「那次保存改了几行」（`then +3 -1`） | ✅ |
| 指南误导（评估发现） | 指南说新建的文档要到脚本结束才生效，三个模型都以为同一脚本里不能往新画板上画，多跑了一次 | 改写说明，补上画板示例；示例优先用脚本文件，不用 heredoc | ✅ |

## 用量统计

用来回答：每天多少人在用 CLI、用了多少次、用哪些命令。数据发送到轻羽的 TelemetryDeck 应用。

**记什么：**
- 每台电脑一个随机安装 ID，上报时哈希，附带 qingyu 版本、系统和架构。
- 每天的调用次数、失败次数、各命令名各几次。
- 不记文档、标题、路径、参数，不存 IP。

**怎么发：**
- 每次运行只在本地计数（`<数据目录>/quiet-md/cli-usage.json`）。
- 已经结束的 UTC 日由后台的 `qingyu __send-usage` 发给 TelemetryDeck，至多每小时尝试一次。已确认的数据从本地队列清除。
- 信号和仪表盘统计口径见 [匿名使用统计](TELEMETRY.md)。

**默认开启**（用户 2026-11-22 定的）：
- 第一次运行时在 stderr 说明一次。
- `qingyu telemetry off` 关闭并忘掉 id，`qingyu telemetry status` 查看本地记了什么。
- 以下情况完全不计数：设置了 `DO_NOT_TRACK` 或 `QUIET_NO_TELEMETRY`；在 CI 里；应用「设置 › 网络与隐私」里关了「匿名使用统计」（没动过这个开关时跟随「自动检查更新」）。
- 应用设置里这个开关旁写明发什么、不发什么，用户在应用里就能看到并关掉（CLI 多数由 Agent 调用，首次提示用户本人看不到）。
- README 的隐私说明相应写明了这一点。

**看板：**
- 每日用户（含新用户）、每日调用（成功和失败堆叠）、近 7 天常用命令、昨日版本与系统分布。
- 平台筛选按系统：macOS 不分芯片。

## 评估

**评估库：** 指南库副本，加上 3 篇会议纪要、项目计划、方案、周报和一张书单数据表。
**任务：** 7 个：
1. 搜索
2. 往某一节的列表里加一项
3. 跨文档汇总待办
4. 改数据表
5. 按标题画流程图
6. 删除一节再撤销
7. 按章节拆分文档并在原文列出

**方式：** 每个模型只拿到 `qingyu skill` 和任务描述，各用一份独立的库副本。完成后由脚本核对库里的结果。

| 模型 | 核对项通过 | qingyu 调用次数 | 未通过 |
| --- | --- | --- | --- |
| Haiku | 12/13 | 21 | 提及链接（当时做不到） |
| Sonnet | 11/13 | 约 22 | 提及链接；拆分文档重复了标题 |
| Opus | 12/13 | 约 45（任务 7 花了约 25 次尝试写链接） | 提及链接 |
| Haiku，第二轮（改进后） | **13/13** | 37 | 无（用 `[[…]]` 写出了提及，拆分文档用了 `--no-heading`） |

第二轮又发现三处问题，已修复：
- **指纹相同：** 只含提及的块算出的指纹一样，因为指纹没算进行内对象。
- **参数写法：** `qingyu delete 周报 风险` 这种分开写的块不认，现在等同于 `周报#风险`。
- **标题行：** 整篇读出时多一行 `# 标题`，容易被当成正文，现在只输出正文。

评估工具在 `tools/cli-eval/`，用法见那里的 README。

**结论：**
- 对模型能力要求不高，最小的模型也能完成全部任务。
- 失分和多余步骤都来自工具缺口和指南措辞，而不是模型理解力。上表「评估发现」的几行就是据此改的。
- 不同模型的用法差别：
  - 大模型更倾向用 `qingyu run` 一次做完。
  - 小模型更多用单步命令。
  - 两种方式都能完成。

## 第二阶段（之后）

- **块 id 持久化。** 等应用里有「引用块」「块链接」这类需要稳定 id 的功能时一起做：DocxXML 加 `data-bid`，`FORMAT` 加一。届时自校验 ref 改成优先用 id。
- **和应用实时协作。** 应用在 `.quiet/` 下写一个在线标记，标出哪些文档开着、有没有未保存改动。CLI 写这些文档前先警告，或者等应用保存。更进一步，两边改的块不相交时做三方合并（基础版本取 `Store::loaded`），只有改到同一块才报冲突。
- **撤销栈对接。** 应用接收外部改动时，把它记成一个撤销步骤，人可以 ⌘Z 撤掉 Agent 的改动。
- **画板细粒度编辑。** 移动、颜色、图层、对齐等已经有了（2026-12-03）；还差按元素 id 改文字和缩放（要准确量字）。
- **PDF。** 等应用支持 PDF 后，`read` 输出文字，`outline` 输出书签。
- **设置里加「安装命令行工具」。** 在 `~/.local/bin` 或 `/usr/local/bin` 建软链接。
- **导入移进 core。** `qingyu import`（`library.rs`）和应用的 `transfer.rs` 现在各有一份文件和文件夹导入代码，规则一样（跳过隐藏文件夹和 node_modules、保留 front matter 和文件时间、`![[嵌入]]`、思源导出的 Markdown），细节有差别：应用跳过只在 iCloud 里的文件，图片经 `localize_images_in`（用 `image` crate 识别格式、转码）复制。要先把图片处理移进 core，两边再共用一份。
- **数据表的值类型。** 现在读出的值都是字符串。可以加 `--typed`，按字段类型给出数字、布尔和数组。
- **`read --as xml` 支持按块读。**
- **语义搜索。** 本地向量索引，`find --semantic`。

## 不做的事

- 不给脚本开文件、网络、进程权限。需要这些时，让 Agent 用自己的 shell，再把结果通过 `--md -` 传进来。
- 不另造一套查询语言。复杂查询用 JS 脚本写。
