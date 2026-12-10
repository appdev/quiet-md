# Obsidian

> 2026-12-02。依据：总控的只读代码审计（基于 caf4d00e）、兼容线探针、合成库语料测试（`compat_obsidian`，见「语料测试」）。标「探针」的行还没有固定成测试，不能对外引用。

## 结论

- **现在能如实说**：直接打开 Obsidian 库原地编辑；没改的文件不写，没改的块逐字节保留；wikilink、图片嵌入、标注、脚注、公式、front matter 保存后都还在；改名会更新 `[[…]]`。
- **还不能说**「Obsidian compatible」：改过的块里，若干常用写法会被转义或改写（下表「⚠ 改义」）；合并校验失败时整篇按标准形式重写；属性、标签、笔记嵌入、Canvas、Bases 都不支持。

## 风险排序（修复顺序）

1. **改过的块丢语法**（会改写用户内容）。修法原则：认不出的语法原样保留，不转义、不改写。2026-12-02 已修：改过的块只保留读回必需的转义（`least_escaped`，以轻羽自己的读法为准，作者原有的转义保留）、行首块标记转义、未知代码块标签原样、`~x~` 在文件里是原文、裸网址不变。同日又修：嵌套标注、`*`/`+`/`1)`/`[X]`/Tab 缩进/`~~~`/`js` 按文件原写法、待办与 `[/]` 同列表、`#######`。剩：惰性续行、列表项带缩进子段落的写法。
2. **整篇回退**（`write_file_with`）：拼接结果读回不一致时整篇按标准形式重写。2026-12-02 已改：先试完整转义；标准形式本身也读不回时保留没动的行（随机 3000 个文件里，回退的 2 例都属于这种）。剩：标准形式能读回、拼接却读不回时仍整篇重写，随机测试里没出现，待改成逐块回退。
3. ~~粘贴图片进隐藏的 `.assets/`~~：2026-12-02 已修（#513）。库里的 Obsidian 库保存 Markdown 时，用到的库内图片和附件复制到 `attachmentFolderPath`，粘贴的图片命名为 `Pasted image <时间>`，链接按 `useMarkdownLinks`、`newLinkFormat` 写。剩：「导入 Markdown」新建的文件第一次写入时仍链到 `.assets/`，下次改到图片那一块才搬。
4. ~~新建默认 `.xml`~~：2026-12-02 已修。Obsidian 库和 `.md` 占多数的文件夹里，⌘N 和快速笔记默认建 `.md`（设置里把快捷新建固定为「文档」时除外）。新库在 `.quiet/` 里写一份 `.gitignore`（只写一次），排除本机文件。`.quiet/` 本身仍然会出现在同步盘里。
5. 笔记 / PDF 嵌入不渲染、块 ID 链接不跳转（用户定：不做新功能）；改名更新 `![[…]]` 已修。
6. 属性栏已有（2026-12-05）；还不认 `aliases` / `tags`，没有标签索引（front-matter.md 第二期）。
7. `.canvas`、`.base` 被忽略；`==高亮==`、`%%注释%%` 显示成原文。

## 使用方式

| 方式 | 入口 | 说明 |
|---|---|---|
| 直接打开库 | 添加顶层文件夹（`top_folders.rs`） | 原地编辑 `.md`；库里新增 `.quiet/`（自带 `.gitignore`）。插图先放进 `.assets/`，保存时复制到 Obsidian 的附件文件夹，文件里链接的是那份副本 |
| 复制导入 | 从其他应用导入 → Obsidian（`src/import_sources.rs`，`ImportKind::Folder`） | 复制进轻羽的库，原库不动 |

库里能看到的文件：`.md` / `.markdown` / `.mdown` / `.mdx`、图片、PDF 等白名单类型（`shown::LIBRARY_FILES`）。`.canvas`、`.base` 不显示（缺失，见下）。

## 语法矩阵

列含义见 [README](README.md#记号)。「不碰时」= 文件里有这种语法、但用户只改了别的块。探针下全部为「不变」，表里不再重复，只列显示和「改这一块时」。

### 文件级

| 特性 | 状态 | 显示 | 改这一块时 | 代码 | 测试 |
|---|---|---|---|---|---|
| YAML front matter | 支持 | 标题下的属性栏：六种类型、源码模式，看不懂的 YAML 只读显示（docs/design/front-matter.md） | 只重写改动的那个属性的几行，其余逐字节不变 | `markdown::front_matter`、`store.rs serialize_with_copies` | `front_matter_needs_a_closing_line`、`saving_keeps_untouched_lines` |
| front matter 里的 `created` / `updated` 等 | 只读 | 作为文档创建/修改时间 | — | `markdown::front_matter_times` | `front_matter_says_when_a_page_was_made_and_changed` |
| `tags:` / `aliases:` | 缺失 | 不参与标签、不参与 `[[别名]]` 解析 | — | — | — |
| CRLF、BOM | 往返 | — | 不变 | `preserve`、`serialize_with_copies` | `saving_keeps_untouched_lines`（CRLF） |
| 整篇回退 | 部分修复 | — | 拼接结果读不回时，先换严格空行、再换完整转义；只有标准形式本身读得回才整篇重写，否则保留没动的行 | `markdown::write_file_with` | `markdown::tests::untouched_lines_outlive_what_the_writer_cannot_say` |
| 段落之间的换行 | 往返 | 文件的每一行读成一个段落；空行只是分隔 | Obsidian 库里（`strictLineBreaks` 关，默认）新写的段落之间只隔一个换行，和 Obsidian 里一行一行写的一样；文件原有的空行保留（改了两边的段落也保留）；空段落写成一行 `&nbsp;`；两行连起来会读成别的（表格开头）时仍隔空行（#463） | `Writer::lines`、`Writer::soft`、`preserve` | `markdown::tests::paragraphs_in_an_obsidian_vault_are_lines` |
| 末尾没有换行 | 往返 | — | 不变（改了最后一块也不补换行） | `preserve` | `compat_obsidian` |
| 新建笔记的格式 | 有 | ⌘N、快速笔记在 Obsidian 库和 `.md` 占多数的文件夹里建 `.md`；快捷新建固定为「文档」时照设置；「新建」菜单不变 | — | `markdown::markdown_by_default`、`folders.rs` `quick_markdown`、`settings::quick_new_markdown_in` | `markdown::tests::new_documents_are_markdown_where_markdown_lives` |
| 轻羽写进库的东西 | — | `.quiet/`（每设备元数据、`history/` 最多 200 MiB、`trash/`、`local/`）；第一次插图建 `.assets/`；删除进 `.quiet/trash/` 而不是 Obsidian 的 `.trash/`；改标题即改文件名 | — | workspaces.md:126 | 待补（Store 级） |
| 内嵌 base64 图片 | 等价改写 | 抽到 `.assets/b64-*` | 下次保存时那一块改写为文件引用 | `data_images::absorb` | — |
| `.obsidian/` | 不碰 | 扫描跳过 | — | `markdown::INTERNAL_FOLDERS`、扫描跳过点开头 | 待补（Store 级） |
| `.canvas` / `.base` | 缺失 | 不显示；`[[Board.canvas]]` 读成链接，`![[Tasks.base]]` 显示为原文 | 不变 | — | `compat_obsidian` |

### 链接与嵌入

| 特性 | 状态 | 显示 | 改这一块时 | 代码 | 测试 |
|---|---|---|---|---|---|
| `[[Note]]` | 往返 | 链接，点击打开；解析规则同 Obsidian（最短路径、跨根） | 不变 | `markdown::wiki_parts`、`resolve_wiki` | `wiki_links_read_as_links_and_write_back`、`wiki_links_resolve_like_obsidian` |
| `[[Note\|别名]]` | 往返 | 显示别名 | 不变 | 同上 | 同上、`wiki_parts_split_page_heading_and_alias` |
| `[[Note#标题]]`、`[[#标题]]` | 往返 | 链接；跳到标题 | 不变 | `heading_anchors`、`find_heading` | `heading_anchors_and_links` |
| `[[Note#^块ID]]` | 往返（不跳转） | 链接，显示原文 `Note#^abc`，点击只打开笔记 | 不变 | `wiki_parts` | `compat_obsidian` |
| `[[别名]]`（front matter `aliases`） | 缺失 | 解析不到 | — | `resolve_wiki` | — |
| 改名/移动后更新 `[[…]]` 和 `![[…]]` | 往返 | 改名时重写引用它的文件；Obsidian 库 `alwaysUpdateLinks: false` 时不重写（同 Obsidian） | — | `store.rs` 移动段、`markdown::retarget_wiki`、`retarget_embeds` | `store::tests::moves_rewrite_wiki_links`、`store::tests::moves_rewrite_wiki_embeds_unless_the_vault_says_not_to` |
| 表格里的 `[[N\|别名]]` | 往返 | 链接 | 不变 | `pipe_table` | `compat_obsidian` |
| `[x](<My Note.md>)` | 往返 | 链接 | 等价改写为 `My%20Note.md` | `link_at` | `compat_obsidian` |
| `![[pic.png]]`、`![[pic.png\|300]]` | 往返 | 图片（含宽度）；按 `attachmentFolderPath` 和隐藏目录都能找到 | 不变；**在轻羽里改图片宽度**：库里的 Obsidian 库写成 `![[名字\|宽度]]`，库外的本机文件写成 `![](路径)` 或 `<img width>`（等价改写） | `markdown::wiki_images` | `wiki_embeds_become_pictures_when_the_file_is_there`、`wiki_embeds_round_trip_in_place`、`wiki_embeds_reach_pictures_in_a_hidden_attachment_folder`、`obsidian_picture_queries_and_widths`、`store::tests::wiki_embeds_show_as_pictures_and_stay_written`、`transfer::tests::imported_vault_embeds_become_library_pictures` |
| 粘贴/插入图片和附件的位置 | 往返 | 保存时复制到 `attachmentFolderPath`（`/` 或不设＝库根，`./`＝同目录，`./x`＝同目录下的 x，其他＝库内文件夹）。粘贴的图片命名为 `Pasted image YYYYMMDDHHMMSS`，带原名的保留原名，重名时加 ` 1`；`useMarkdownLinks` 为假时写 `![[…]]`，否则写 `![](…)`；路径按 `newLinkFormat`（默认 shortest） | 复制出的副本不再搬动，`.assets/` 里的原件由未用资源清理处理 | `markdown::Attach`、`Writer::attached`、`store.rs` `write_doc_against` | `markdown::tests::attachments_follow_the_vaults_settings`、`store::tests::pictures_in_an_obsidian_vault_go_where_the_vault_keeps_attachments`、`store::tests::wiki_embeds_show_as_pictures_and_stay_written` |
| `![[Note]]`、`![[Note#标题]]`、`![[Note#^id]]` 笔记嵌入 | 保留 | **显示为原文**，不展开（用户定：不做嵌入渲染） | 不变；改名时跟着更新 | `markdown::wiki_embeds` | `store::tests::moves_rewrite_wiki_embeds_unless_the_vault_says_not_to` |
| `![[doc.pdf#page=3]]` | 保留 | 原文 | 不变 | — | `compat_obsidian` |

### 块

| 特性 | 状态 | 显示 | 改这一块时 | 代码 | 测试 |
|---|---|---|---|---|---|
| 标注 `> [!note] 标题` | 往返 | 标注块，类型/图标/颜色，未知类型保留 | 不变（标题是整行加粗的第一段；把标题部分取消加粗，它会变成正文） | `paste::md_callout`、`markdown::callout_title` | `callouts_in_a_markdown_file_round_trip`、`markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| 折叠 `[!tip]-` / `[!tip]+` | 往返 | 折叠符号保留在 `md-type` | 同上 | 同上 | 同上 |
| 嵌套标注 `> > [!tip]` | 保留 | 外层是标注，内层显示成 `> [!tip] …` 文字 | 不变 | `Writer::callout_body` | `markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| 任务 `- [ ]` / `- [x]` / `- [X]` | 往返 | 勾选框 | 不变 | `paste::todo_prefix`、`as_written` | `random_edits_keep_files_readable`、`markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| 自定义任务状态 `[/]` `[-]` `[>]` `[?]` | 保留 | 普通列表项，文字带 `[/]` | 不变（和普通待办算同一个列表，不插空行） | `todo_prefix`、`least_escaped`、`Writer::pieces` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words`、`markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| 列表嵌套（Tab 缩进，Obsidian 默认）、`*` `+` 列表符号 | 往返 | — | 不变 | `as_written` | `markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| `1)` 有序列表 | 往返 | — | 不变 | `as_written` | `markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| 空行隔开的两个列表（`1)` 后接 `1.`、`*` 后接 `+`） | 往返 | 第二个从 1 重新编号 | 不变（不合并、不续号） | `paste::md_blocks`、`preserve` | `compat_obsidian` |
| 列表项下缩进的子段落 | 往返 | 子段落 | 不变 | `paste::md_blocks`（按最小缩进退回） | `compat_obsidian` |
| 引用 `>`（多段、连续行） | 往返 | — | 不变（行间不插 `>` 空行） | `as_written` | `compat_obsidian` |
| 引用惰性续行 `> a⏎lazy` | 往返 | 两行都在引用内（同 CommonMark） | 等价改写：续行补上 `> ` | `paste::md_blocks` | `compat_obsidian` |
| 代码块（反引号、波浪线） | 往返 | 高亮 | 不变：`~~~` 和语言的原写法（`js`）保留 | `lang::from_token`、`as_written` | `markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| **未知语言代码块**：`dataview`、`dataviewjs`、`query`、`tasks`、插件代码块 | 保留 | 纯文本代码块，标签原样 | 不变（文件里的围栏标签只认精确别名，认不出就原样留着） | `paste::md_blocks`（`lang::from_token`）、`Writer::block` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| mermaid | 往返 | 渲染图（pele-rs） | 不变 | `pre lang="mermaid"` | `mermaid_fences_round_trip` |
| 数学块 `$$…$$` | 往返 | 居中公式 | 不变：单行公式也写回 `$$` 块 | `paste::display_math`、`Writer::block` | `display_math_round_trips`、`edited_blocks_keep_how_the_file_wrote_them`、`compat_obsidian` |
| 表格 | 往返 | 对齐保留，列宽存在 `.quiet` | 不变（对齐行按原写法） | `pipe_table`、`as_written` | `exports_tables`、`compat_obsidian` |
| 分隔线 `***` / `---` | 往返 | — | 不变 | `divider` | `compat_obsidian` |
| Setext 标题 `Title⏎===` | 缺失 | **显示成段落 + `=====`** | 不变 | `md_blocks` | `compat_obsidian` |
| `## 标题 ##` | 往返 | — | 等价改写：去掉尾部 `##` | — | 探针 |
| `####### 七级` | 保留 | 普通段落（文件里标题最多六级） | 不变 | `paste::md_blocks` | `markdown::tests::edited_blocks_keep_how_the_file_wrote_them` |
| 缩进代码块（4 空格） | 缺失 | 显示成带前导空格的段落 | 不变 | — | `compat_obsidian` |
| 脚注 `[^1]` + `[^1]: …` | 往返 | 引用是上标，定义是普通段落 | 不变 | `paste::footnote_ref` / `footnote_def` | `footnotes_are_written_back_as_they_are` |
| 行内脚注 `^[…]` | 保留 | 原文 | 不变 | `least_escaped` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| 注释块 `%%⏎…⏎%%` | 保留 | **显示为可见文字** | 不变 | — | `compat_obsidian` |
| HTML 块 `<div>`、`<details>`、`<!-- -->`、`<script>`；MDX 的 JSX 组件和 `import`/`export` 行 | 保留 | 一个 HTML（`import`/`export` 为 JavaScript）代码块，显示原文、可编辑 | 原样写回，不加围栏（`Code { raw }`）；改得不再像 HTML 才加围栏 | `paste::html_block_len`、`Writer::block` | `markdown::html_blocks::*` |
| 块 ID 独占一行 `^list-id` | 保留 | 原文段落 | 不变 | — | `compat_obsidian` |

### 行内

| 特性 | 状态 | 显示 | 改这一块时 | 代码 | 测试 |
|---|---|---|---|---|---|
| `**粗**` `*斜*` `~~删~~` `***粗斜***` | 往返 | — | 等价改写：`_斜_` → `*斜*`、`__粗__` → `**粗**`；列表符号 `*` `+` → `-` | `paste::md_inline`、`markdown::inline` | `exports_common_blocks` |
| `<u>下划线</u>` | 往返 | 下划线 | 不变 | 同上 | `underline_round_trips` |
| 行内公式 `$…$` | 往返 | 公式 | 不变 | `has_math` | `inline_equations_are_not_escaped` |
| 单波浪线 `~x~` | 保留 | 原文（文件里不再读成下划线；粘贴飞书 Markdown 时仍是下划线） | 不变 | `paste::FileRules` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| 需转义的字符 `my_var`、`2*3` | 往返 | — | 不变；只有读回会变的才转义（`2*3*4` → `2*3\*4`） | `least_escaped` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| 高亮 `==…==` | 保留 | **原文，不高亮** | 不变 | — | `compat_obsidian` |
| 标签 `#tag`、`#a/b` | 保留 | **原文，无标签功能** | 不变 | — | `compat_obsidian` |
| 带下划线的标签 `#my_tag` | 保留 | 原文 | 不变 | `least_escaped` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| 块 ID `段落 ^abc123` | 保留 | 原文 | 不变 | — | `compat_obsidian` |
| 行内注释 `%%…%%` | 保留 | 显示为可见文字 | 不变 | — | `compat_obsidian` |
| Dataview 行内字段 `Key:: 值`、`` `= 表达式` `` | 保留 | 原文 / 行内代码 | 不变 | — | `compat_obsidian` |
| 行内 HTML `<mark>` `<sup>` `<sub>` `<kbd>` `<span style>` | 保留 | 原文标签 | 不变；新写的文件也不转义（`<u>`、`<br>` 除外）；作者自己写的 `\<b>` 转义也保留 | `escape_in`、`least_escaped` | `markdown::html_blocks::tags_among_words_are_not_escaped_and_typed_ones_stay_words`、`markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| 自动链接 `<https://…>` | 保留 | 原文 | 不变 | `least_escaped` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| 裸网址 `https://…`、`www.…` | 往返 | 链接 | 不变 | `paste::md_inline`、`markdown::inline` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| 引用式链接 `[a][r]`、`[a][]`、`[r]` 和定义 `[r]: url "title"` | 往返 | 链接；定义行不显示；独占一行的 `![alt][r]` 是图片 | 不变：编辑过的行仍写成 `[a][r]`；定义行周围的块变了也保留（挪到文末） | `paste::ref_link_at`、`markdown::as_written`、`markdown::preserve` | `markdown::tests::reference_links`、`compat_obsidian` |
| 反斜杠转义 `\*`、行首 `1\.`、`\#` | 往返 | 显示去掉反斜杠 | 不变：行首像块标记的文字（`# ` `> ` `- ` `+ ` `1. ` `1) ` `---`）写出时转义，文件里原有的转义保留 | `markdown::hold_start`、`least_escaped` | `markdown::tests::words_that_open_like_a_block_stay_words` |
| 硬换行：行尾两空格 / `\` | 部分 | 两行读成两段（与 Obsidian 默认显示一致） | 行尾 `\`：不变；行尾两空格：被去掉（Obsidian 默认显示相同） | `least_escaped` | `markdown::tests::edited_blocks_keep_what_the_reader_takes_as_words` |
| `:smile:` | 保留 | 原文（Obsidian 本身也不渲染） | 不变 | — | `compat_obsidian` |

## 语料测试

`crates/core/tests/compat_obsidian.rs`，语料 `crates/core/tests/fixtures/compat/obsidian/vault/`（合成内容，含 `.obsidian/`、附件文件夹、CRLF 和 BOM 文件、`.canvas`、`.base`）。测试通过 `Store` 打开临时副本：
- `opening_and_saving_unchanged_pages_changes_no_byte`：打开、不改就保存每一页，库里每个字节不变，只多出 `.quiet/`。
- `an_edit_to_every_block_changes_only_what_the_matrix_lists`：在每一页的每一块末尾打字，结果和 `expected/` 逐字节一致。`expected/` 和原文除了打的字只差两处等价改写：惰性续行补 `> `，`[x](<My Note.md>)` 写成 `My%20Note.md`。`FDL_BLESS=1` 重新生成后要逐行审阅。

表里写 `compat_obsidian` 的行由这两项覆盖。

已知限制：删掉「列表」和「缩进 4 格的段落」之间的块后，两者挨在一起，缩进段落会被读成列表项的子段落。原有的行保持不变，随机测试 3000 个文件里出现 3 例。

## 「改这一块时」问题的根因

只改动过的块会用轻羽的标准写法重新生成（`Writer::block` → `inline` → `escape`）。轻羽不建模的语法在解析时被当成普通文字，重新生成时其中的 `[` `<` `\` 被转义，或者行首标记没有被转义。修法分两层（见施工计划）：
1. **行内原文保留**：解析时记下每段普通文字的源码；写回时文字没变就原样输出源码，只有用户真正改过的文字段才转义。这一层一次堵住 HTML、`^[…]`、`[/]`、`[a][r]`、`<url>`、`\` 换行等所有「不认识就被转义」的情况。
2. **常用语法建模**：高亮、标签、嵌套标注、自定义任务状态、未知语言代码块、笔记嵌入、`%%` 注释、Setext 标题等逐个变成「往返」。

## 反馈

（2026-12-02 总控 Obsidian 审计已并入本页。待归档：GitHub issues、`Quiet Maintenance/` 里 X 上的反馈。已知相关：#463 Obsidian 单换行、#464 绝对路径图片、#469 Windows 分隔符、#471 @ 提及、#513 附件位置。）

## 格式跟踪

| 日期 | 变化 | 影响 |
|---|---|---|
| — | Obsidian Bases（`.base`，YAML 定义的数据库视图） | 不显示；`![[x.base]]` 原文保留。和数据表的关系待评估；#498「Import Obsidian bases」 |
| — | JSON Canvas（`.canvas`，开放格式） | 不显示。可评估映射到画板（Excalidraw）只读预览或导入 |
