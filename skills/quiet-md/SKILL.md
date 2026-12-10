---
name: quiet-md
description: Read, search, edit and organize the user's QingYu notes library (documents, Markdown notes, boards, databases — 数据库) with the `qingyu` command line tool. Use it whenever a task touches the user's notes or knowledge base — "my notes", "my library", "QingYu", 笔记, 笔记库, 文档库, 知识库, 周报, 会议纪要, 待办, 数据库 — to find or summarize something in them, write a new note, update or reorganize existing ones, collect todos, query or fill a data table, draw a diagram on a board, or read, answer and resolve the comments the user left on a document (评论, 批注, "address my comments", "处理批注"). Edit the library through `qingyu`, not by writing its files directly.
---

# QingYu: the user's notes library

QingYu keeps notes as plain files in the folders the user opened in it:
`.xml` documents, `.md` notes, `.excalidraw` boards and `.sqlite` 数据库. The
user edits them in the app; you work on the same files with `qingyu`, which
keeps them valid, rewrites links when a document moves, keeps every replaced
text as a version, and refuses to overwrite a change made since you read.

## First: is `qingyu` there?

Run `qingyu version`. If it is not found, it ships inside the QingYu app:

- **macOS**: ask the user to click Settings › Agent › Install Command (设置 › Agent › 安装命令行工具; Agent Connector in 0.2.0) in
  QingYu (it links `qingyu` into `~/.local/bin`), or do it yourself:
  `mkdir -p ~/.local/bin && ln -sf /Applications/Quiet.app/Contents/MacOS/qingyu ~/.local/bin/qingyu`
  (the app may be in `~/Applications` instead). If `~/.local/bin` is not on
  the PATH, add `export PATH="$HOME/.local/bin:$PATH"` to `~/.zshrc` (or the
  user's shell profile) and call `~/.local/bin/qingyu` until a new shell.
- **Windows**: the installer puts `qingyu.exe` on the user's PATH (open a new
  terminal); otherwise it is in the install folder beside `quiet_md.exe`,
  `%LOCALAPPDATA%\Programs\Quiet\` on a fresh install.
- **Linux**: `bin/qingyu` in the `.tar.gz` package; the AppImage runs it when
  called through a link named `qingyu` (`ln -sf /path/to/quiet-md-*.AppImage ~/.local/bin/qingyu`).
- No QingYu, or an app without `qingyu` in it: ask the user to download
  the latest QingYu from https://quiet.md and open it once.

Then `qingyu ls` lists the folders the app has open: you are set.

## Commands

```
qingyu ls [FOLDER] [-r] [--kind doc|md|board|table]   what is there (no folder: the top folders)
qingyu find WORDS… [--in FOLDER]        documents holding every word, with matching blocks and refs
qingyu outline DOC                      headings with refs and sizes: read this before a long document
qingyu read DOC#REF --section           one section (refs look like #3~k7f2); the whole: qingyu read DOC
qingyu blocks DOC --kind todo --undone  blocks by kind, text, state
qingyu new TITLE [--in FOLDER] --md '…' a new document from Markdown (--kind md|board|table)
qingyu insert DOC --end-of HEADING --md '…'   add to a section (or --after REF, --start, --end)
qingyu replace DOC#REF --section --md '…'     rewrite a block or a heading's section
qingyu set DOC#REF --text '…' | --done  change one block
qingyu run script.js                    a JavaScript script against `lib`: many steps, one transaction
qingyu folders add PATH                 put a folder in the app's sidebar (where it is); folders remove NAME
qingyu open DOC#REF                     show the user a document in the app, at that block
```

Paths start at a top folder's name (`Quiet.md/工作/周报`, extension optional);
a title only one document has works too. New content is Markdown;
`[[path or title]]` links another document. Reads print the document's
**rev**: pass it back with `--expect-rev REV` when you write. Every write
takes `--dry-run`. Use `qingyu run` instead of many commands when the steps
do not need your judgement in between.

**数据库.** Rows have ids (`r12`); values are text as the app shows them and
are written as if pasted.

```
qingyu table 书单                                      tables, views, fields and rows
qingyu table 书单 --view 在读 --where '评分 >= 8' --sort 评分:desc --fields 书名,评分
qingyu table 书单 --group 状态 --stats --as md         grouped, with each column's 统计
qingyu table add 书单 --set 书名=三体 --set 状态=在读
qingyu table update 书单 --where '状态 = 想读' --set 状态=在读 --dry-run
qingyu table delete 书单 r12
qingyu table field add 书单 评分 --type rating          fields, views, tables: qingyu help table
```

**评论 (comments) and 批注.** The user selects words in QingYu and comments
on them; you read the open comments, make the change each asks for, reply
under your own name and resolve it:

```
qingyu comments 周报                    open comments: id, the block ref, the words, every reply
qingyu comments --in 项目               every document's in a folder (none: the whole library); --status all
qingyu read 周报#2~xs96                 the block a comment is on (refs are in the listing)
qingyu comment reply 周报 cl9w7ikg5flx2 '已改：补上了延误原因' --author Claude
qingyu comment solve 周报 cl9w7ikg5flx2 --author Claude
qingyu comment 周报#2 '这个数字有出处吗？' --quote 两周 --author Claude   a comment of your own on those words
```

Always pass `--author` with your own name (Claude, Codex…), so the user can
tell your replies from theirs. Read `references/guide.md`, "Comments", before
working through someone's comments.

For everything else (the script API, conditions and date ranges, boards,
history, imports) read `references/guide.md` next to this file, or run
`qingyu guide`; `qingyu help COMMAND` shows one command.

## Working in someone's library

These are the user's own notes; they may have the app open while you work.

- Read before you write: `outline`, then only the sections you need.
- Prefer adding over rewriting. Do not delete, move, rename, restore or
  rewrite whole sections of existing documents unless the user asked for it.
- For a change across several documents, or a large one, run it with
  `--dry-run` first and show the user the diff when it is not clearly what they asked.
- Put new documents where the user said; if they did not say, where related
  documents are, and tell them where.
- After writing, tell the user what changed: the paths, and what was added or changed.
- If you got it wrong, undo it. With the folder's Git history on (the output says "recorded in Git <commit>"): `qingyu revert <commit>` undoes your whole round; `qingyu log` lists rounds. Otherwise: `qingyu history DOC`, then `qingyu restore DOC 1`. "not recorded" means the folder keeps no history: tell the user QingYu can record agents' changes (`qingyu git on`, or QingYu's prompt); do not turn it on yourself unless asked.
- On `stale_ref`, `stale_rev` or `conflict` the document changed since you read
  it (the user may be typing in it): read it again and redo the edit; never force it.
- Never write the library's files directly, and leave its `.quiet/` folder alone.
