# Icon inventory

Where every interface icon comes from, for the licence summary in [THIRD_PARTY.md](../THIRD_PARTY.md). Each SVG also names its source in a comment on its first line, except the Lucide and project-drawn editor icons, which follow the conventions below.

## Drawing to match Nucleo UI Outline 18

Project-drawn icons that sit beside Nucleo ones (the shell, the block handle, the slash and 转换为 menus) follow the measurements of the Nucleo files in `assets/icons/`:

- An 18 × 18 `viewBox`, no fill, `stroke="currentColor"`, `stroke-width="1.5"`, `stroke-linecap="round"`, `stroke-linejoin="round"`.
- Coordinates on the quarter grid, edges of horizontal and vertical strokes on .75 or .25 (`2.75`, `15.25`) so a 1.5 stroke lands on whole pixels at 18 px.
- The drawing spans about 2.75 to 15.25 (12.5 units); wide marks such as Code may reach 1.75 to 16.25, and nothing goes past 1.5 from an edge.
- Parallel strokes 3.5 apart centre to centre (BulletList, Quote), which leaves 2 units clear; never less than 1.5 clear.
- Frames of 12.5 units round their corners by 2 (`doc-table`, `board`), small boxes of 4.5 to 5 by 1 to 1.75 (ListTodo); no sharp corners.
- Letters and digits are built from the same 1.5 strokes with round ends, at the size Nucleo's Heading1–6 draw them (a cap height of 8.5), not set in a typeface.
- Shown at 12 px (the block handle) the stroke is 1 px and at 16 px (menus) 1.33 px; check a new icon at both, in the handle's blue and grey and in the dark look.

Each project-drawn file opens with a comment beginning 本项目绘制 that says what it shows.

## `assets/icons/`: 86 Nucleo icons

Nucleo UI Outline 18, UI Fill 18 and UI Essential Outline 18, under the project’s commercial Nucleo licence (up to 100 icons in an open-source project). 86 files draw on 77 distinct Nucleo icons: several names reuse one icon (for example `code` and `braces` are both Code, `doc` and `file-text` both FileContent). They are excluded from the MIT licence and may not be extracted into an icon set.

Checked 2026-11-24 against the official packages `nucleo-ui-outline-18` 1.5.0 and `nucleo-ui-essential-outline-18` 1.1.8 by comparing the drawn shapes.

| File | Set | Nucleo icon | Check |
|---|---|---|---|
| `arrow-left.svg` | UI Outline 18 | ArrowLeft | identical to the package |
| `arrow-redo.svg` | UI Outline 18 | Redo | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `arrow-right.svg` | UI Outline 18 | ArrowRight | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `arrow-undo.svg` | UI Outline 18 | Undo | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `batch.svg` | UI Outline 18 | ListCheckbox | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-26; CheckList before) |
| `bin.svg` | UI Outline 18 | Trash 2 | Trash 2 as exported from the Nucleo app; matches an earlier Nucleo export exactly; the 1.5.0 package draws Trash2 slightly differently. |
| `bold.svg` | UI Outline 18 | TextBold | identical to the package |
| `braces.svg` | UI Outline 18 | Code | identical to the package |
| `check.svg` | UI Outline 18 | Check | identical to the package |
| `chevron-down.svg` | UI Outline 18 | ChevronDown | identical to the package |
| `chevron-left.svg` | UI Outline 18 | ChevronLeft | Same polyline as ChevronLeft, points listed in reverse order. |
| `chevron-right.svg` | UI Outline 18 | ChevronRight | identical to the package |
| `circle-filled.svg` | UI Outline 18 | ShapeCircle | identical to the package |
| `circle-question.svg` | UI Outline 18 | CircleQuestion | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `cloud.svg` | UI Outline 18 | Cloud | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-12-02); Settings › Sync, 同步到云端 |
| `cloud-download.svg` | UI Outline 18 | CloudDownload | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-12-02); 下载到这台电脑… |
| `cloud-slash.svg` | UI Outline 18 | CloudSlash | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-12-02); a folder offline, 停止同步 |
| `code.svg` | UI Outline 18 | Code | identical to the package |
| `copy.svg` | UI Outline 18 | Copy | identical to the package |
| `divider.svg` | UI Outline 18 | Minus | identical to the package |
| `doc-md.svg` | UI Outline 18 | FileContent | FileContent with MD lettering added by the project. |
| `doc.svg` | UI Outline 18 | FileContent | identical to the package |
| `ellipsis.svg` | UI Outline 18 | Dots | identical to the package |
| `eraser.svg` | UI Outline 18 | Eraser | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `expand.svg` | UI Outline 18 | Expand | Expand, the same four corners in absolute path notation. |
| `export.svg` | UI Outline 18 | FileExport | identical to the package |
| `eye-open.svg` | UI Outline 18 | Eye | identical to the package |
| `eye.svg` | UI Outline 18 | Eye | identical to the package |
| `file-text.svg` | UI Outline 18 | FileContent | identical to the package |
| `folder-input.svg` | UI Outline 18 | FolderDownload | identical to the package |
| `folder-plus.svg` | UI Outline 18 | FolderPlus | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-25) |
| `frame.svg` | UI Outline 18 | Frame2 | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `hand.svg` | UI Outline 18 | Hand | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `heading-1.svg` | UI Outline 18 | Heading1 | identical to the package |
| `heading-2.svg` | UI Outline 18 | Heading2 | identical to the package |
| `heading-3.svg` | UI Outline 18 | Heading3 | identical to the package |
| `image-broken.svg` | UI Outline 18 | Image | identical to the package |
| `indent-decrease.svg` | UI Outline 18 | TextOutdentLeft | identical to the package |
| `indent-increase.svg` | UI Outline 18 | TextOutdentRight | identical to the package |
| `info-mark.svg` | UI Outline 18 | CircleInfo | CircleInfo without its circle: the “i” drawn on top of `circle-filled`. |
| `info.svg` | UI Outline 18 | CircleInfo | identical to the package |
| `italic.svg` | UI Outline 18 | TextItalic | identical to the package |
| `keyboard.svg` | UI Outline 18 | Keyboard | identical to the package |
| `lasso.svg` | UI Outline 18 | Lasso | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `layer-front.svg` | UI Outline 18 | LayerFront | identical to the package |
| `list-ordered.svg` | UI Outline 18 | OrderedList | identical to the package |
| `list-todo.svg` | UI Outline 18 | ListTodo | identical to the package |
| `list.svg` | UI Outline 18 | BulletList | identical to the package |
| `lock-open.svg` | UI Outline 18 | LockOpen | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `lock.svg` | UI Outline 18 | Lock | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `menu.svg` | UI Outline 18 | Menu | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `minus.svg` | UI Outline 18 | Minus | Minus, the same line written as a path. |
| `page-width.svg` | UI Outline 18 | ArrowsExpandX | identical to the package |
| `palette.svg` | UI Outline 18 | Palette2 | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0; the same file was `board.svg` until the board took its own drawing) |
| `pen-line.svg` | UI Outline 18 | Pen | identical to the package |
| `pin-filled.svg` | UI Fill 18 | PinTack | identical to the package |
| `pin-off.svg` | UI Outline 18 | PinTackSlash | identical to the package |
| `pin.svg` | UI Outline 18 | PinTack | identical to the package |
| `plus.svg` | UI Outline 18 | Plus | identical to the package |
| `pointer.svg` | UI Outline 18 | Pointer | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `printer.svg` | UI Outline 18 | Print | identical to the package |
| `quote.svg` | UI Outline 18 | Quote | identical to the package |
| `restore.svg` | UI Outline 18 | ArrowRotateAnticlockwise | identical to the package |
| `search-clear.svg` | UI Outline 18 | CircleXmark | identical to the package |
| `search.svg` | UI Outline 18 | Magnifier | identical to the package |
| `settings-gear.svg` | UI Outline 18 | Gear3 | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-26) |
| `shape-circle.svg` | UI Outline 18 | ShapeCircle | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `shape-line.svg` | UI Outline 18 | ShapeLine | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `shape-square.svg` | UI Outline 18 | ShapeSquare | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `share.svg` | UI Outline 18 | Upload | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-12-05, for iOS 分享…) |
| `sidebar.svg` | UI Outline 18 | LayoutLeft | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-26); shows and hides the sidebar alike |
| `sigma.svg` | UI Outline 18 | MathFunction | identical to the package |
| `sort-down.svg` | UI Outline 18 | SortNumDescending | identical to the package |
| `star.svg` | UI Outline 18 | Star | identical to the package |
| `sticky-note.svg` | UI Outline 18 | Note3 | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-27, for the board's chrome) |
| `strikethrough.svg` | UI Outline 18 | TextStrikethrough | identical to the package |
| `table-import.svg` | UI Outline 18 | TableDownload | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-26); 从 CSV 新建数据库 |
| `text-search.svg` | UI Outline 18 | TextASparkle | identical to the package |
| `todo-check.svg` | UI Outline 18 | Check | identical to the package |
| `tree-triangle.svg` | UI Fill 18 | CaretRight | Fill 18 CaretRight; not checked against a package (no UI Fill 18 package was available); the header and the comma path style match the other Nucleo 1.5.1 files. |
| `underline.svg` | UI Outline 18 | TextUnderline | identical to the package |
| `view-grid.svg` | UI Outline 18 | Grid | identical to the package (taken from `nucleo-ui-outline-18` 1.5.0, 2026-11-26); four squares, as Finder draws its icon view, also on the folder header's 显示 while the folder is a grid |
| `view-list.svg` | UI Outline 18 | BulletList | identical to the package |
| `view-settings.svg` | UI Outline 18 | Sliders | identical to the package |
| `whiteboard.svg` | UI Essential Outline 18 | Shapes | identical to the package |
| `x.svg` | UI Outline 18 | Xmark | identical to the package |

The 25 project-drawn icons in this folder (MIT; `mail`, 用邮箱登录's envelope, drawn to the rules above; `chevrons-up-down`, the web account row's opener, drawn rather than taken from Nucleo to keep the license's 100-icon allowance; `diamond`, the board's diamond tool, as Nucleo has no diamond outline; `sync-ring`, the spinner of a syncing folder, as Nucleo's circular arrows read as "refresh", not as "in progress"; `update-arrow`, the bold block arrow on the header's green Restart to update button, as Nucleo's outline arrows are single strokes and its filled one would count against the allowance; `view-masonry`, the folder page's 瀑布流, two columns of cards of uneven heights drawn to the rules above; `eye-off`, the slashed eye for hidden S3 credentials) are listed in THIRD_PARTY.md; each opens with a comment saying so.

## `assets/editor-icons/`: 177 icons

29 are Nucleo UI Outline 18 icons, the block types (the block handle, the slash menu and 转换为), the colour pickers' `palette`, 评论's `comment` (taken 2026-12-06) and the table right-click menu's 上方/下方插入行 and 左侧/右侧插入列 (taken 2026-12-07; the blue `row-add` / `column-add` pins stay on the table's edges), taken unchanged from `nucleo-ui-outline-18` 1.5.0 on 2026-11-25 and counted against the same licence as `assets/icons/`; with them go the project-drawn `callout`, `divider`, `board` and `doc-table`, drawn to the rules above. 58 come from [Lucide](https://lucide.dev) (ISC, see `assets/editor-icons/LICENSE-lucide`): 52 unchanged and 6 adapted or taken from an earlier Lucide version. The other 90 were drawn by the project and are distributed under MIT; most of the older ones keep Lucide's 24 px grid and 2 px stroke. Lucide checked 2026-11-24 against the shapes in `lucide-react` (several versions up to 1.70).

| File | Nucleo UI Outline 18 icon |
|---|---|
| `alarm-clock.svg` | AlarmClock |
| `braces.svg` | BracketsCurly |
| `button.svg` | Button |
| `col-insert-left.svg` | TableColNewLeft |
| `col-insert-right.svg` | TableColNewRight |
| `columns-2.svg` | GridLayoutCols |
| `comment.svg` | MsgContent |
| `file-text.svg` | FileContent |
| `heading-1.svg` | Heading1 |
| `heading-2.svg` | Heading2 |
| `heading-3.svg` | Heading3 |
| `heading-4.svg` | Heading4 |
| `heading-5.svg` | Heading5 |
| `heading-6.svg` | Heading6 |
| `image.svg` | Image |
| `link.svg` | Link |
| `list.svg` | BulletList |
| `list-ordered.svg` | OrderedList |
| `list-tree.svg` | ListTree |
| `palette.svg` | Palette2 (the colour pickers; the same file as `assets/icons/palette.svg`) |
| `paperclip.svg` | Paperclip |
| `quote.svg` | Quote |
| `row-insert-above.svg` | TableRowNewTop |
| `row-insert-below.svg` | TableRowNewBottom |
| `sigma.svg` | MathFunction |
| `table.svg` | Table |
| `timer.svg` | Stopwatch |
| `todo.svg` | CheckboxChecked |
| `type.svg` | Text |

29 files, each a different Nucleo icon, 19 of them found nowhere else in the project (AlarmClock, BracketsCurly, Button, CheckboxChecked, GridLayoutCols, Heading4, Heading5, Heading6, Link, ListTree, MsgContent, Paperclip, Stopwatch, Table, TableColNewLeft, TableColNewRight, TableRowNewBottom, TableRowNewTop, Text); the other ten (Palette2, FileContent, Heading1–3, Image, BulletList, OrderedList, Quote, MathFunction) are already in `assets/icons/`. With them the project uses 96 distinct Nucleo icons of the 100 its licence allows.

| File | Lucide icon |
|---|---|
| `baseline.svg` | baseline |
| `calendar.svg` | calendar |
| `check.svg` | check |
| `chevron-down.svg` | chevron-down |
| `chevron-left.svg` | chevron-left |
| `chevron-right.svg` | chevron-right |
| `circle-check.svg` | circle-check |
| `circle-help.svg` | circle-help |
| `circle-play.svg` | circle-play (an earlier circle-play) |
| `crop.svg` | crop |
| `download.svg` | download |
| `ellipsis.svg` | ellipsis |
| `emoji-foods.svg` | apple (an earlier apple) |
| `emoji-frequent.svg` | clock-9 |
| `emoji-objects.svg` | lightbulb (lightbulb with a filament added) |
| `export.svg` | log-out |
| `eye-open.svg` | eye |
| `fit-page.svg` | maximize |
| `folder-input.svg` | folder-input |
| `globe.svg` | globe |
| `history.svg` | history |
| `image-reset.svg` | rotate-ccw |
| `import.svg` | import |
| `indent-decrease.svg` | list-indent-decrease |
| `indent-increase.svg` | list-indent-increase |
| `info.svg` | info |
| `layout-grid.svg` | layout-grid |
| `list-todo.svg` | list-todo |
| `maximize.svg` | maximize |
| `minus.svg` | minus |
| `move.svg` | move |
| `octagon-x.svg` | octagon-x |
| `pause-filled.svg` | pause |
| `pen-line.svg` | pen-line |
| `pin.svg` | pin |
| `pin-filled.svg` | pin |
| `pin-off.svg` | pin-off |
| `printer.svg` | printer |
| `redo.svg` | redo-2 |
| `restore.svg` | undo-2 |
| `rotate-ccw-square.svg` | rotate-ccw-square |
| `search.svg` | search |
| `shuffle.svg` | shuffle |
| `smile.svg` | face-slightly-smiling |
| `smile-plus.svg` | smile-plus |
| `square-plus.svg` | square-plus (an earlier square-plus) |
| `star.svg` | star |
| `text-search.svg` | text-search |
| `thumbs-up.svg` | thumbs-up |
| `trash-2.svg` | trash-2 |
| `undo.svg` | undo-2 |
| `unlink.svg` | unlink |
| `upload.svg` | upload |
| `user.svg` | user |
| `wrap-text.svg` | text-wrap |
| `x.svg` | x |
| `zoom-in.svg` | zoom-in (an earlier zoom-in) |
| `zoom-out.svg` | zoom-out (an earlier zoom-out) |

Drawn by the project (90): `align-center`, `align-justify`, `align-left`, `align-right`, `batch`, `bin`, `board`, `bold`, `button-link`, `callout`, `caption`, `caret-down`, `caret-up`, `catalogue-collapse`, `catalogue-list`, `catalogue-tree`, `circle-filled`, `code`, `code-fold-down`, `code-fold-right`, `column-add`, `copy`, `distribute-cols`, `divider`, `doc`, `doc-blue`, `doc-blue-lines`, `doc-info`, `doc-table`, `emoji-activity`, `emoji-nature`, `emoji-people`, `emoji-places`, `emoji-symbols`, `equation-error`, `eye`, `file-fold`, `file-g-audio`, `file-g-code`, `file-g-excel`, `file-g-image`, `file-g-pdf`, `file-g-ppt`, `file-g-text`, `file-g-video`, `file-g-word`, `file-g-zip`, `file-page`, `grip-vertical`, `header-col`, `header-row`, `home`, `home-filled`, `image-broken`, `indent-align`, `info-mark`, `italic`, `keyboard`, `merge-cells`, `one-to-one`, `page-width`, `play-filled`, `plus`, `reminder`, `reminder-filled`, `replace`, `row-add`, `scissors`, `search-clear`, `sort-down`, `spinner`, `split-cells`, `strikethrough`, `swatch-none`, `todo-check`, `tree-triangle`, `triangle-down`, `triangle-right`, `underline`, `valign-bottom`, `valign-middle`, `valign-top`, `view-card`, `view-grid`, `view-list`, `view-preview`, `view-settings`, `view-text`, `volume-2`, `volume-x`.
