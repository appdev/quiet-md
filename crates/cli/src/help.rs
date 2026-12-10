//! `qingyu help` and `qingyu help COMMAND`: the overview, and each command
//! with its options and an example, so an agent need not read the whole
//! guide (`qingyu guide`) to call one.

use crate::fail::{R, fail};

pub const HELP: &str = "qingyu — read, search, edit and script a QingYu library

  qingyu ls [FOLDER] [-r] [--kind doc|md|board|table|folder] [--sort path|place|modified|created|title]
  qingyu find WORDS… [--in FOLDER] [--limit N]
  qingyu outline DOC                      headings with refs and sizes
  qingyu read DOC[#REF] [--section] [--as md|text|xml|json] [--max-chars N]
  qingyu blocks DOC[#REF] [--kind K] [--grep TEXT] [--done|--undone]
  qingyu links DOC                        mentions out of and into DOC
  qingyu path DOC|FOLDER [--relative]     where it is on disk (QingYu's 复制路径)
  qingyu check                            broken links, unreadable files, unused assets

  qingyu new TITLE [--in FOLDER | --child-of DOC] [--md TEXT|-] [--kind doc|md|board|table] [--open]
  qingyu mkdir NAME [--in FOLDER]
  qingyu insert DOC [--after|--before|--into|--end-of REF | --start | --end] --md TEXT|-
  qingyu replace DOC#REF [--section] --md TEXT|-
  qingyu delete DOC#REF [--section]
  qingyu move DOC#REF --after|--before|--into REF [--section]
  qingyu set DOC#REF [--text TEXT] [--done|--undone] [--kind K] [--seq-auto|--no-seq-auto] [--align A] [--bg C] [--color C] [--highlight C] [--wrap|--nowrap COLS]
  qingyu replace-text DOC FIND WITH [--regex]   查找和替换 › 全部替换
  qingyu tidy-spacing DOC                 整理本文空格
  qingyu comments [DOC] [--in FOLDER] [--status open|solved|all]   评论: a page's, or every page's
  qingyu comment DOC#REF TEXT [--quote PHRASE] | qingyu comment DOC --page TEXT   a new one
  qingyu comment reply|edit|react|solve|reopen|delete DOC ID …   answer, react, settle or remove one
  qingyu rename ITEM TITLE | qingyu rm ITEM…   ITEM: a document, or a folder (FOLDER/)
  qingyu mv ITEM… FOLDER | qingyu mv ITEM --before|--after ITEM | --start | --end [--in FOLDER]
  qingyu duplicate ITEM [TITLE]           a copy beside it (\"TITLE 副本\")
  qingyu pin|unpin ITEM…                  the sidebar's 置顶 list
  qingyu info ITEM                        文档信息: where, times, 字数, size
  qingyu props DOC [--icon E] [--cover FILE] [--width W] [--reading on|off] [--refs on|off] …
  qingyu convert DOC --to md|doc [--force]   转换为 Markdown / 轻羽文档
  qingyu export DOC --to FILE.md|FILE.svg [--all] [--force]   下载为

  qingyu table DOC[#REF] [--view V] [--where 'F OP V']…   a 数据库's rows, filtered
  qingyu table add|update|delete|import …  rows;  table field|view|new|rename|remove … its shape
  qingyu board DOC[#REF]                  a 画板's elements; board add|rm|set|align|group|…
  qingyu history DOC [VERSION]            saved versions, or what changed since one
  qingyu log [DOC]                        the folder's Git history: who changed what, when
  qingyu revert COMMIT                    undo one recorded change (an agent's round)
  qingyu git on|off|always on|off|status  record changes in Git (to see and undo them)
  qingyu history save|label|delete|copy DOC …   版本历史's buttons
  qingyu restore DOC VERSION              put a document back as it was
  qingyu trash [purge NAME…|empty] | qingyu untrash NAME…   the trash
  qingyu import PATH… [--in FOLDER]       files, a folder of notes, 思源笔记
  qingyu settings [--trash-days N] [--history-limit N]   a top-level folder's settings
  qingyu assets [clean [NAME…]]           pictures and files no document uses

  qingyu folders [add PATH | remove NAME | rename NAME NEW | order NAME…]   the sidebar's top-level folders
  qingyu open DOC[#REF] | --folder F | --trash   show it in QingYu, at that block

  qingyu run [FILE|-] [-e CODE]           a JavaScript script, as one transaction
  qingyu call OP [JSON]                   any operation by name (what run's lib calls)
  qingyu batch [JSON|-]                   several operations as one commit
  qingyu mcp                              serve these as MCP tools on stdio
  qingyu guide                            the full guide for agents (script API included)
  qingyu guide import [--in FOLDER] [--lang en|zh|zh-TW]   the 开始指南 as a new folder
  qingyu help COMMAND                     one command in detail
  qingyu telemetry [on|off|status]        the anonymous daily usage counts

Writes take --dry-run (show the diff, write nothing) and --expect-rev REV.
Paths start with a top-level folder: the first part is one of the folders QingYu
has open on this computer (`qingyu ls` lists them), e.g. Quiet Notes/工作/周报.
DOC is such a path (extension optional), a path or title only one document
has, or an id. REF is what outline/blocks print (#3~k7f2: position and
fingerprint), a position (#2.1) or a heading's text. New things go to the
--in folder, else the first folder. Global: --library DIR (that folder on its
own, paths starting in it), --json (or --format json): output and errors as
JSON. Exit codes: 0 done; 2 usage, bad_args; 3 not_found, ambiguous, stale_ref;
4 stale_rev, conflict; 1 the rest (io, confirm, exists, bad_kind…).

qingyu ships inside QingYu (https://quiet.md). On macOS, Settings › Agent › 安装命令行工具 links it into ~/.local/bin (or link
/Applications/Quiet.app/Contents/MacOS/qingyu there yourself). The Windows
installer puts it on the PATH; on Linux it is bin/qingyu
in the .tar.gz, and the AppImage runs it when called as qingyu. The agent
skill: npx skills add s1dashu/quiet-md.";

/// (names, usage and notes).
const COMMANDS: &[(&[&str], &str)] = &[
    (&["ls"], "qingyu ls [FOLDER] [-r] [--kind doc|md|board|table|folder] [--sort path|place|modified|created|title]

Lists a folder; with none, the top-level folders: those QingYu has open, where each
is on disk and whether it opens (two of one name: use its key, which --json
shows, as the first part of a path). -r goes into subfolders. Each line:
path, [kind], last modified. --sort place: the sidebar's order (as dragged);
modified and created: newest first; the default is by path.

  qingyu ls 工作 -r --kind doc"),
    (&["find", "search"], "qingyu find WORDS… [--in FOLDER] [--limit N]

Documents holding every word (any case) in their title or text, best first,
each with up to 5 matching blocks and their refs. Default limit 20.

  qingyu find 季度 预算 --in 工作"),
    (&["outline"], "qingyu outline DOC

The document's rev, size and headings, each with its ref, level, seq_auto
(whether it numbers itself) and section size; a document without headings
lists its top-level blocks instead. Read this before reading or editing a
long document.

  qingyu outline 周报"),
    (&["read", "cat"], "qingyu read DOC[#REF] [--section|--no-heading] [--as md|text|xml|json] [--max-chars N]

The document (or the block REF; --section: the heading and its section;
--no-heading: the section without its heading) as
Markdown, plain text, DocxXML or JSON blocks. Prints at most 40000
characters unless --max-chars says otherwise (0: everything).

  qingyu read 周报#'本周进展' --section"),
    (&["blocks"], "qingyu blocks DOC[#REF] [--kind K] [--grep TEXT] [--done|--undone]

Blocks with ref, kind and text, filtered: --kind text|h1…h9|heading|bullet|
ordered|todo|code|quote|callout|table|image|board|datatable…, --grep (any
case), --done / --undone for todos. With #REF, only that block and its children.
A heading also carries level and seq_auto (whether it numbers itself).

  qingyu blocks 发布计划 --kind todo --undone"),
    (&["links"], "qingyu links DOC

@mentions of other documents in DOC (broken ones marked) and the documents
that mention DOC."),
    (&["path"], "qingyu path DOC|FOLDER [--relative]

Where a document or folder is on disk: the file itself (.xml, .md, a 画板's
.excalidraw, a 数据库's .sqlite; a folder with a 正文: that document's file), or the
folder. --relative: its path from its top-level folder. What QingYu's
复制路径 and 复制相对路径 copy, and every command takes either back as DOC.

  qingyu path 周报
  qingyu read '/Users/me/Documents/Quiet Notes/工作/周报.xml'"),
    (&["check"], "qingyu check

The whole library: files that do not parse, mentions of documents that are
gone, empty documents, pictures and files no document uses."),
    (&["new"], "qingyu new TITLE [--in FOLDER | --child-of DOC] [--md TEXT|-] [--kind doc|md|board|table] [--fields A,B,… | --csv TEXT|-] [--open]

--open shows it in QingYu once written, as 新建 there does (`qingyu open`).
--child-of: 新建子文档, a page under DOC (a QingYu document), which becomes a
folder holding it, with DOC as the folder's 正文.

A new document (DocxXML; --kind md or --markdown for a .md file), its body
from Markdown; an empty board; or a 数据库 with the columns --fields names,
or from CSV text whose first row names them (types guessed from the values).

  qingyu new 会议纪要 --in 会议 --md '# 议题\\n- [ ] 预算'
  qingyu new 书单 --kind table --fields 书名,作者,状态
  qingyu new 架构图 --kind board"),
    (&["mkdir"], "qingyu mkdir NAME [--in FOLDER]"),
    (&["insert", "add"], "qingyu insert DOC [--after|--before|--into|--end-of REF | --start | --end] --md TEXT|-

New blocks from Markdown; at the end by default. DOC#REF alone means
--after REF. --into puts them inside REF (a list item, quote, callout,
column) after its last child; --end-of at the end of heading REF's section.
A document that is one empty line is replaced. [[path or title]] mentions
another document: in its own top-level folder first, then in the others (several
there: ambiguous; write [[id]]).

  qingyu insert 周报 --after '#3~k7f2' --md '- [ ] 补测试'
  qingyu insert 方案 --end-of 风险 --md '- 许可证需要审核，见 [[法务/清单]]'"),
    (&["replace"], "qingyu replace DOC#REF [--section] --md TEXT|-

The block (--section: the heading and its section) replaced by the Markdown."),
    (&["delete"], "qingyu delete DOC#REF [--section]"),
    (&["move"], "qingyu move DOC#REF --after|--before|--into|--end-of REF | --start | --end [--section]

  qingyu move 方案#'风险' --section --after '#2~m4qa'"),
    (&["set"], "qingyu set DOC#REF [--text TEXT] [--done|--undone] [--kind text|h1…h9|bullet|ordered|todo|quote|code]
      [--seq-auto|--no-seq-auto] [--align left|center|right] [--bg COLOR] [--color COLOR] [--highlight COLOR]
      [--wrap COLS] [--nowrap COLS]

Changes one block in place: its text (inline Markdown), a todo's state, its
kind, or that a heading numbers itself (--seq-auto, as typing \"1. \" on it
does in the app; --no-seq-auto turns it off; only headings take it); and as
the block menu's 对齐 and 颜色 do, its alignment, its fill (--bg: light-gray …
light-purple, medium-gray, gray, red, orange, yellow, green, blue, purple),
its text's color (--color: gray red orange yellow green blue purple) and
highlight (--highlight, the --bg colors). none clears one. A Markdown page
keeps no numbering, colors or alignment (bad_kind). On a table, --nowrap turns
自动换行 off for columns COLS (numbers from 1: 2,3; or all): their text keeps to
one line, cut with an ellipsis; --wrap turns it back on. Markdown pages keep it.

  qingyu set 发布计划#'#7~p2ka' --done
  qingyu set 周报#'本周进展' --seq-auto
  qingyu set 周报#风险 --bg light-red --color red
  qingyu set 周报#b12 --nowrap 2,3"),
    (&["replace-text", "substitute"], "qingyu replace-text DOC FIND WITH [--regex]

查找和替换 › 全部替换: every hit of FIND in the title and text (any case, as the
find box), replaced, as one change; inline objects are left alone. --regex:
FIND is a regular expression and WITH may use $1, ${name}.

  qingyu replace-text 周报 v1.2 v1.3
  qingyu replace-text 周报 '(\\d+)月' '$1 月' --regex"),
    (&["comments"], "qingyu comments [DOC] [--in FOLDER] [--status open|solved|all] [--all] [--solved]

评论: a page's threads, or (no DOC) those of every page in FOLDER and its
folders, the whole library without one; the open ones unless --status says
otherwise. Each has its id, status, what it is on (anchor: text, block, page,
or deleted when its words are gone — 原文已删除), the words (quote), the blocks
(refs) and every reply. --json for all of it.

  qingyu comments 周报
  qingyu comments --in 项目 --status all --json"),
    (&["comment"], "qingyu comment DOC#REF TEXT [--quote PHRASE [--occurrence N]] [--author NAME]
qingyu comment DOC --page TEXT
qingyu comment reply DOC ID TEXT | edit DOC ID --reply RID TEXT
qingyu comment react DOC ID EMOJI [--reply RID]
qingyu comment solve|reopen DOC ID | delete DOC ID [--reply RID]

A new 评论 on a block: on PHRASE in its words (the Nth time it is there), on
all of them, or on the block itself when it has none (an image, a code block, a
画板); --page: on the whole page (全文评论). TEXT may use Markdown inline
(links, **bold**). The author is --author, else $QUIET_AUTHOR, else your
account's name: an agent writes its own name. `reply` answers a thread,
`edit` changes a reply, `react` gives an emoji on a reply (the first without
--reply; again takes it back), `solve` and `reopen` settle it or open it again,
`delete` removes a reply (the first: the whole thread) or the thread.

  qingyu comment 周报#风险 '这里需要数据支持' --quote 进度落后
  qingyu comment reply 周报 c3k9x2m1q8z0a '已补充' --author Claude
  qingyu comment react 周报 c3k9x2m1q8z0a 👍
  qingyu comment solve 周报 c3k9x2m1q8z0a"),
    (&["tidy-spacing", "spacing"], "qingyu tidy-spacing DOC

整理本文空格: a space between Chinese and Latin letters or digits, everywhere
in the document (title, tables, folded text; not code), as the app's menu does."),
    (&["rename"], "qingyu rename ITEM TITLE

A document or a folder (FOLDER/: a trailing slash says it is the folder). The
file follows the title. Mentions in other documents keep working. A top-level
folder is renamed with `qingyu folders rename`."),
    (&["mv"], "qingyu mv ITEM… FOLDER
qingyu mv ITEM --before ITEM | --after ITEM | --start | --end [--in FOLDER]

Into FOLDER (a full path; a top-level folder's name alone: its top), as a
drag in the sidebar: documents and folders (FOLDER/), several at once in one
commit. Into another top-level folder the files go over and mentions of them
keep working. With a place, ITEM goes among its siblings in the sidebar's
order (`ls --sort place`): before or after one, first, last; --in moves it
there first.

  qingyu mv 工作/周报 工作/旧 工作/草稿/ 归档
  qingyu mv 工作/周报 --before 工作/月报"),
    (&["rm"], "qingyu rm ITEM…

To the trash (a folder with what it holds), kept there as long as `qingyu
settings` says (30 days unless changed); `qingyu untrash` brings it back."),
    (&["table"], "qingyu table DOC[#REF] [--table T] [--view V] [--where 'FIELD OP VALUE']… [--any]
      [--sort FIELD[:desc]]… [--group FIELD]… [--fields A,B] [--limit N] [--offset N]
      [--stats [sum,average…]] [--as json|csv|md]
qingyu table add DOC[#REF] --set Field=Value … | --rows JSON|-
qingyu table update DOC[#REF] ROW --set Field=Value … | --rows JSON|-
qingyu table update DOC --where COND… --set Field=Value …
qingyu table delete DOC[#REF] ROW… | --where COND…
qingyu table duplicate DOC[#REF] ROW… | --where COND…     each copy right below its row
qingyu table move DOC[#REF] ROW… --before ROW | --after ROW | --to N|start|end
qingyu table import DOC (--csv FILE|- | --rows JSON|-) [--create-fields]
qingyu table field add DOC NAME --type T [--options A,B] [--formula EXPR] [--link TABLE [--two-way] [--single]]
      [--lookup LINKFIELD.FIELD [--rollup R]] [--format F] [--after FIELD]
qingyu table field change DOC NAME [--name NEW] [--type T] [--options A,B] [--add-option X] [--remove-option X]
      [--rename-option OLD=NEW] [--formula EXPR] [--link TABLE] [--lookup L.F] [--format F]
qingyu table field rename DOC NAME NEW  |  qingyu table field delete DOC NAME…
qingyu table field duplicate DOC NAME   复制字段: \"NAME 副本\" after it, its cells copied
qingyu table view DOC                   the views and their settings
qingyu table view add DOC NAME [--kind grid|kanban|calendar|gantt|form]
qingyu table view set DOC NAME [--where COND]… [--any] [--sort F[:desc]]… [--group F]… [--hide A,B]
      [--show A,B] [--nowrap A,B] [--wrap A,B] [--order A,B…] [--stack F] [--date F] [--end F] [--stats F=sum,…] [--clear filter|sort|group|stats|hidden]
qingyu table view rename DOC NAME NEW  |  qingyu table view delete DOC NAME
qingyu table new DOC NAME [--fields A,B | --csv FILE|-]   another table in the file
qingyu table rename DOC NAME NEW  |  qingyu table remove DOC NAME [--force]

A 数据库 file, or the 数据库 block REF in a document; --table picks one of
its tables (the first by default). Rows have ids that last (r12).

Reading: every row in the table's order, or with --view a view's 筛选, 排序,
分组 and hidden fields; --where / --sort / --group add to the view (their
sorts and groups come first). OP: = != ~ (contains) !~ > >= < <= empty
notempty before after, or 等于 不等于 包含 不包含 为空 不为空 早于 晚于; only those
the field's type takes (the error lists them). Conditions hold together;
--any: any of the given ones. A date compares with a day (2026-11-26) or one
relative to today: today, yesterday, tomorrow, this_week, last_week,
next_week, this_month, last_month, next_month, past_7, next_7, past_30,
next_30 (今天, 本周, 过去 7 天内 …). Grouped output comes in sections (JSON:
groups with field, value, count, rows). --stats gives each column's 统计
(numbers sum/average/min/max, dates earliest/latest, checkboxes
checked/unchecked, the rest filled/unique, or the view's own), or the ones
named. --as csv|md prints the shown rows and fields as CSV or a Markdown
table. The output lists the file's tables and views, and each field's type,
options, formula, link or lookup.

Writing: values are text as the app shows them, written as if pasted:
numbers, dates, checkboxes (true/false), select options (new ones are
added), several joined with commas; a link (关联) takes the other table's
rows by their first field's text, or by id (r12). Computed fields
(formula, lookup, auto_number, created/modified time) cannot be written.
--rows takes [{\"Field\": value}]; for update each needs \"_id\". import
adds rows by column name: a column no field has is an error unless
--create-fields (its type guessed from the values).

Fields: types by key or the app's name (single_select or 单选, link or 关联…):
text single_select multi_select person date attachment number checkbox url
formula lookup auto_number phone email location barcode progress currency
rating link created_time modified_time. A formula is checked before it is
saved (bad_formula, with where). A type change converts the cells and says
how many could not be. --format: plain, thousands, percent, a digit
(decimals), currency=$, stars=N, prefix=X, time, a date format (dash, cn…).
The first field cannot be deleted; the last view and the last table cannot
be removed; a table other tables link to needs --force (those links turn to
text). A view's --nowrap fields keep their text to one line, cut with an
ellipsis, in any row height (自动换行 off; --wrap turns it back on). The subcommand words come first: a document called view, new, field…
is named by its file name (view.sqlite) or path.

  qingyu table 书单 --view 在读 --where '评分 >= 9' --sort 评分:desc
  qingyu table 书单 --where '读完 = this_month' --stats --as md
  qingyu table update 书单 --where '状态 = 想读' --set 状态=在读
  qingyu table field add 书单 作家 --type link --link 作者 --two-way
  qingyu table view set 书单 看板 --group 状态 --hide 备注
  qingyu table view set 书单 表格 --nowrap 简介"),
    (&["board"], "qingyu board DOC[#REF] [--full]
qingyu board add DOC[#REF] --elements JSON|- [--replace]
qingyu board rm DOC[#REF] ID…
qingyu board set DOC ID… [--x N] [--y N] [--stroke #hex] [--fill #hex|none] [--opacity 0-100] [--link URL|none]
qingyu board duplicate|front|back|forward|backward|group|ungroup|lock|unlock DOC ID…
qingyu board align DOC left|right|top|bottom|center|middle ID…
qingyu board distribute DOC x|y ID…  |  qingyu board flip DOC x|y ID…

A 画板 file, or the board block REF in a document. `board` lists elements
(id, type, position, size, text or label, arrow ends) and their bounds;
--full adds the scene as Excalidraw JSON. `board add` takes Excalidraw
element skeletons, as convertToExcalidrawElements does: type (rectangle,
ellipse, diamond, text, arrow, line, frame), x, y, optional width, height,
label: {text}, text (for text), strokeColor, backgroundColor, id (to point
arrows at), start/end: {id} for arrows. New elements go on top; --replace
clears the board first. The rest are the selection's menu: set moves
elements (their labels with them) and colors them; duplicate (the copy
offset, as ⌘D), the layer order, 组合 (an element in a group brings its
group, as a click does), 对齐 (2 or more), 分布 (3 or more), 翻转, 锁定.

  qingyu board add 架构图 --elements '[{\"type\":\"rectangle\",\"id\":\"a\",\"x\":0,\"y\":0,\"label\":{\"text\":\"App\"}},{\"type\":\"rectangle\",\"id\":\"b\",\"x\":300,\"y\":0,\"label\":{\"text\":\"CLI\"}},{\"type\":\"arrow\",\"x\":100,\"y\":35,\"start\":{\"id\":\"a\"},\"end\":{\"id\":\"b\"}}]'"),
    (&["history"], "qingyu history DOC [VERSION]
qingyu history save DOC [--label NAME]
qingyu history label DOC VERSION [NAME]
qingyu history delete DOC VERSION…
qingyu history copy DOC VERSION [TITLE]

The versions kept of DOC, newest first (each save keeps the text it
replaced). With VERSION (its name, or 1 for the newest, 2 …): what changed
from it to now. The rest are 版本历史's buttons: save (保存当前版本, named
or not), label (重命名; no NAME clears it), delete, copy (另存为副本: a new
document from that version, \"<title>（<name or time>）\" by default)."),
    (&["log"], "qingyu log [DOC] [--limit N]

The folder's Git history, newest first: each command or script an agent ran
is one commit, its author the agent (Claude Code, Codex …, 命令行 when the CLI
runs on its own); the user's own editing in QingYu is \"你\". A folder that is
already a Git repository shows its own commits too. With DOC: only those that
changed it. Needs a history: see `qingyu help git`."),
    (&["revert"], "qingyu revert COMMIT [--take PATH]… [--dry-run]

Undo one commit from `qingyu log` (QingYu's 撤回这次改动): each file it changed
goes back to how it was before it. A file changed again since is left as it is
and listed, nothing merged: name it with --take to put it back all the same.
The undo is a commit of its own, so it can be undone."),
    (&["git"], "qingyu git [status]
qingyu git on|off [--in FOLDER]
qingyu git always on|off

Whether a folder records its changes in Git, so agents' edits can be seen and
undone (`qingyu log`, `qingyu revert`). on: make the folder a history (in the
folder as .git, or on this computer for a folder iCloud, Dropbox, OneDrive or
QingYu's sync keeps); off: never record it nor ask again. always on: every
folder an agent edits gets one without asking (QingYu's 总是初始化). A folder
that is already a Git repository is recorded on refs/qingyu/history/… only:
its branches, index and working tree are left alone. Pictures and files over
20 MB stay out."),
    (&["restore"], "qingyu restore DOC VERSION

DOC put back as it was at VERSION. What it has now is kept as a version
first, so a restore can itself be undone."),
    (&["trash"], "qingyu trash [--in FOLDER]
qingyu trash purge NAME… --force  |  qingyu trash empty --force

What is in the trash (kept 30 days unless `qingyu settings` says otherwise),
with ids for `qingyu untrash`. Each top-level folder has its own; untrash puts
a document back where it was. purge (彻底删除) and empty (清空回收站) delete
for good: they need --force (else error confirm), or --dry-run to see what
would go."),
    (&["untrash"], "qingyu untrash NAME…

Brings the documents and folders called NAME (or with that id) back from the trash, to where they were."),
    (&["import"], "qingyu import PATH… [--in FOLDER]

Copies into the library, the originals left alone: a file — Markdown (.md,
.txt; pictures beside it are copied in), DocxXML (.xml), CSV/TSV (as a
数据库), .excalidraw (as a 画板); a folder of notes (Obsidian, Typora, any
Markdown) as a folder, its sub-folders, front matter and file times kept,
![[embeds]] found as Obsidian finds them, hidden folders and node_modules
skipped; or 思源笔记 (a workspace, its data folder, a notebook, a .sy.zip),
several notebooks inside one folder, each database a 数据表 (related ones in
one file), with a report of what changed form (siyuan in the JSON: degraded,
block_refs, broken_refs, tables, table_losses, databases …)."),
    (&["settings"], "qingyu settings [--in FOLDER] [--trash-days N] [--history-limit N]

设置 › 文档库 for each top-level folder (or the one --in names): how many days
the trash keeps things (1–30), how many versions each document keeps (1–30).
Also shows where 快速笔记 go (the app's preference; set it in the app)."),
    (&["assets"], "qingyu assets | qingyu assets clean [NAME…]

清理未使用的图片和附件: the files in .assets no document uses, with sizes;
clean moves them (or the ones named) out, as the app does."),
    (&["info"], "qingyu info ITEM

文档信息: path, id, kind, top-level folder, created and modified, pinned, the
file on disk; created as the row under the app's title says it (a date in the
front matter, created or date, first); for a document 字数 and 字符数 (as the app counts), bytes, versions
kept and rev; for a folder how many documents and folders it holds."),
    (&["props"], "qingyu props DOC [--icon EMOJI|none] [--cover FILE|none] [--cover-x N] [--cover-y N]
      [--width standard|wide|full] [--reading on|off] [--refs on|off] [--outline on|off]
      [--info-row off|created,modified]
      [--set KEY=VALUE]… [--type KEY=text|list|number|checkbox|date|datetime]…
      [--add KEY=ITEM]… [--remove KEY=ITEM]… [--rename OLD=NEW]… [--unset KEY]…
      [--yaml TEXT]

A document's own settings, shown, or set: 文档图标, 封面 (a picture copied
in; -1…1 places it), 页宽, 阅读模式, 显示引用列表, the pinned 目录, the
文档信息 row under the title. Icon and cover are a QingYu document's.

属性 (a Markdown file's front matter, a QingYu document's <properties>), as
the panel under the title edits them: --set gives a value (in the type the
property has; a new one's from what it looks like: 5, 2026-12-05, true…;
tags and aliases take items split at commas); --type changes a type,
keeping what fits; --add and --remove change a list's items; --rename and
--unset; --yaml replaces them all with that YAML. Each flag repeats; only
the lines of what changed are rewritten in the file.

  qingyu props 周报 --icon 📝 --width wide
  qingyu props 三体 --set 状态=在读 --add tags=科幻,小说 --type 评分=number"),
    (&["convert"], "qingyu convert DOC --to md|doc [--force]

转换为 Markdown / 转换为 QingYu 文档: the file changes format (its text before is
kept as a version). What the other format cannot hold (colors, columns,
icon and cover…; front matter the other way) is listed in error confirm;
--force goes ahead."),
    (&["export"], "qingyu export DOC --to FILE.md [--all] [--force]
qingyu export BOARD --to FILE.svg|FILE.excalidraw

下载为 → Markdown: 仅文本, or with --all 所有内容 (pictures, files and each
画板's SVG and .excalidraw in FILE.assets/ beside it). A 画板 exports as SVG or
Excalidraw. An existing file needs --force. PDF and printing need the app; a
数据库 exports with `qingyu table DOC --as csv`."),
    (&["batch"], "qingyu batch [JSON|-]

A JSON list of operations, [{\"op\": NAME, \"args\": {…}}, …] (the names
`qingyu call` takes), from the argument or stdin, run in order as one
commit: if one fails, nothing is written. The output has each one's result
under results, and what was written under changes.

  echo '[{\"op\":\"mkdir\",\"args\":{\"name\":\"归档\"}},{\"op\":\"mv\",\"args\":{\"doc\":\"周报\",\"folder\":\"归档\"}}]' | qingyu batch"),
    (&["run"], "qingyu run [FILE|-] [-e CODE] [--timeout SECS] [--dry-run]

A JavaScript script against `lib` (see `qingyu guide`, \"Script API\"). The
whole script is one transaction: if it throws or times out (60 s), nothing
is written. Top-level await and return work; a returned value is printed.

  qingyu run -e 'return lib.find(\"预算\").results.map(r => r.path)'"),
    (&["call"], "qingyu call OP [JSON|-]

Any operation by its name with JSON arguments, as `lib.call` in a script.
Operations: ls find load outline read blocks links check history trash_list
info props settings assets (reading; props and settings also write);
insert replace remove move set create mkdir rename mv trash pin unpin
duplicate restore untrash import convert replace_text tidy_spacing
comments comment_add comment_reply comment_edit comment_react comment_solve
comment_reopen comment_delete
trash_purge version_save version_label version_delete version_copy
assets_clean table table_add table_update table_delete table_duplicate
table_move table_import table_field_add table_field_change
table_field_duplicate table_field_delete table_views table_view_add
table_view_set table_view_rename table_view_delete table_new table_rename
table_remove board board_add board_remove board_set board_act; export
(shell only). Arguments are the commands' options by name, the
document as \"doc\" and a block as \"at\". `load` is what lib.doc does:
a document's path, title and rev loaded into the script (not shown in the
app; that is `qingyu open`).

  qingyu call blocks '{\"doc\": \"周报\", \"kind\": \"todo\", \"done\": false}'"),
    (&["mcp"], "qingyu mcp [--library DIR]

An MCP server on stdin/stdout with two tools: `qingyu` (a command line) and
`quiet_run` (a script). For agents that speak MCP but have no shell. E.g. in
an MCP client's settings: {\"command\": \"qingyu\", \"args\": [\"mcp\"]}"),
    (&["folders"], "qingyu folders [ls] | qingyu folders add PATH [--force] | qingyu folders remove NAME|PATH|KEY
qingyu folders rename NAME|PATH|KEY NEW | qingyu folders order NAME|KEY…

The top-level folders QingYu's sidebar lists on this computer (主页), as
添加文件夹 / 从侧栏移除 in the app keep them: each line is name, path on disk,
key, and `default` for the one new things go to. `add` opens a folder where it
is (nothing is copied; a hidden .quiet folder is made in it); it must exist,
not be open already, not be inside one that is open, not hold one, and not be
a disk's top, the home folder or a system folder. A folder with a great many
files (dependencies and build output not counted) asks first, as the app does:
--force adds it anyway.
`remove` takes it off the sidebar; its files stay as they are. `rename`
renames the folder on disk (重命名); `order` puts the ones named first, in
that order, as a drag in the sidebar. A running
QingYu shows the change within a few seconds. --dry-run checks, writes nothing.

  qingyu folders add ~/Documents/Notes
  qingyu folders remove Notes"),
    (&["open"], "qingyu open DOC[#REF] [--dry-run] | qingyu open --folder FOLDER | qingyu open --trash

Shows the document in QingYu, scrolled to the block REF names and with that
block selected (REF as `qingyu read` takes it: #3~k7f2, #2.1 or a heading's
text), a folder's page (a top-level folder's name opens its own), or the
trash (after `qingyu rm`, say). `qingyu new … --open` opens what it made. QingYu
is launched if it isn't running. It goes through a qingyumd:// link, which only
navigates: it prints the link; --dry-run prints it without opening it. The
link goes to the installed QingYu (a development preview does not take them). With
--library DIR, that folder must be open in QingYu (`qingyu folders add`).

  qingyu open 工作/周报#风险
  qingyu open --folder 工作/项目"),
    (&["duplicate", "cp"], "qingyu duplicate ITEM [TITLE]

创建副本: a copy of the document (a 画板, a 数据库, a folder's 正文 too) or
the folder (FOLDER/, with all it holds) beside it, titled TITLE or \"<title> 副本\" as the app names it. Links inside the
copy still point where they pointed.

  qingyu duplicate 工作/周报 \"周报 模板\""),
    (&["pin", "unpin"], "qingyu pin ITEM… | qingyu unpin ITEM…

添加到「置顶」/ 从「置顶」移除: the document or folder shows in the sidebar's 置顶
list (`ls --json` says `pinned`). The file itself is not touched.

  qingyu pin 工作/周报"),
    (&["telemetry"], "qingyu telemetry [on|off|status]

qingyu counts how often its commands run: per day, how many ran and failed and
which commands (by name), under a random id for this computer. Never the
library, documents, titles or arguments. Finished days are sent to QingYu's
TelemetryDeck app with a hashed install ID, app version, platform and architecture.
`status` shows what is kept and waiting; `off` stops it and forgets the
id. Nothing is counted while DO_NOT_TRACK or QUIET_NO_TELEMETRY is set, in CI,
or while Settings › Network & Privacy › Anonymous usage statistics (设置 › 网络与隐私 › 匿名使用统计)
is off in QingYu (untouched, it follows Check for updates automatically)."),
    (&["guide", "skill"], "qingyu guide
qingyu guide import [--in FOLDER] [--lang en|zh|zh-TW]

The full guide for agents: addressing, every command, the script API,
examples. It matches this qingyu; the agent skill (npx skills add
s1dashu/quiet-md) carries the same guide as its reference.

`guide import` is Settings › About › Import the latest guide (设置 › 关于 ›
导入最新的开始指南): the Getting started guide (开始指南) that comes with this
version, as a new folder at the top of a top-level folder: \"QingYu Guide\",
or \"轻羽指南\" in Simplified Chinese, or \"輕羽指南\" in Traditional Chinese, numbered when the name is taken. Nothing there
is overwritten; pictures the library already has under another file of the
same name go to .assets/guides-2/ (and so on). --in picks the top-level folder
(default: the one QingYu first put the guide in, else the first); --lang
the guide's language (default: matches QingYu's Simplified or Traditional Chinese setting, else English).

  qingyu guide import --in \"Quiet Notes\" --lang en"),
];

pub fn of(cmd: Option<&str>) -> R<String> {
    let Some(c) = cmd else { return Ok(format!("{HELP}\n")) };
    COMMANDS.iter().find(|(names, _)| names.contains(&c)).map(|(_, t)| format!("{t}\n"))
        .ok_or_else(|| fail("usage", format!("no command {c:?}")).hint("`qingyu help` lists them"))
}
