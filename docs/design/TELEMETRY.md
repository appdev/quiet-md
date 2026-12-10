# 轻羽匿名使用统计

桌面端和命令行工具将每日汇总发送到轻羽的 [TelemetryDeck 应用](https://dashboard.telemetrydeck.com/)。实现见 `src/usage.rs`、`crates/cli/src/usage.rs` 和 `crates/core/src/telemetry.rs`。CLI 开关详见 [CLI 设计](CLI.md)。

## 1. 统计是为了回答这几个问题

一项数据如果回答不了下面任何一个问题，就不加。

| # | 问题 | 回答它的指标 |
|---|---|---|
| Q1 | 有多少人在用？在变多还是变少？ | 日活、周活、月活（按安装 ID） |
| Q2 | 新用户留得住吗？ | 新安装的次日、7 日、30 日留存 |
| Q3 | 人从哪来、卡在哪一步？ | 官网访客 → 下载 → 首次打开 → 第一篇文档 → 次日回来 |
| Q4 | 哪些功能有人用，哪些没人用？ | 各功能的使用安装数和次数 |
| Q5 | 新版本有没有把东西搞坏？ | 崩溃、更新失败、同步出错，按版本统计 |
| Q6 | 资源该往哪个平台和版本投？ | 系统、版本、语言的分布 |

> **批注**：先定问题再定字段，是为了防止「什么都记一点」。什么都记，隐私风险会一直累积，看板也会被没人看的数字塞满。每次评审新统计项，第一句话先问它回答的是哪个 Q。

---

## 2. 采集边界

桌面端和 CLI 各自生成随机安装 ID，在本地按 UTC 日累计。上报包含 App ID、安装 ID 的 SHA-256 哈希、统计日、应用版本、平台和 CPU 架构。仅 CLI 的命令分布附带白名单命令名。笔记、标题、文件名、路径、账号、命令参数、搜索词、错误详情和具体操作时刻均不采集。

「设置 › 网络与隐私 › 匿名使用统计」控制桌面端和 CLI。未设置时跟随自动检查更新。`DO_NOT_TRACK`、`QUIET_NO_TELEMETRY` 和 CI 都会阻止采集与发送。CLI 可另外用 `qingyu telemetry off` 关闭。桌面预览和开发版、Android、iOS 与网页端没有此上报。

## 3. 信号与口径

| 信号 | `floatValue` | 说明 |
|---|---|---|
| `App.dailyActive` | 当天累计打开次数 | 启动或重新到前台计一次，半小时内合并。当天有增长可再次上报。 |
| `Cli.dailyUsage` | 当天调用次数 | CLI 上报已经结束的 UTC 日。 |
| `Cli.errors` | 当天失败次数 | 与调用次数同批发送。 |
| `Cli.commandRuns` | 当天该命令的调用次数 | 命令名在 `QingYu.Usage.command`，来自 CLI 固定白名单。 |

按 `QingYu.Usage.day` 分组，对 `App.dailyActive` 或 `Cli.dailyUsage` 去重统计 `clientUser`，即可得到相应端的日活。统计次数时，先按统计日、安装 ID、信号名和命令名取 `floatValue` 的最大值，再按需要求和，避免把重试和更新累计数重复计算。

## 4. 发送与升级

使用 [TelemetryDeck Ingest API v2](https://docs.telemetrydeck.com/ingest/v2/)。请求的 `receivedAt` 固定为统计日零点，服务端可能把晚到的时间移到最近 24 小时内，所以趋势和补报查询使用 `QingYu.Usage.day`。两端各保留最多 31 个有活动记录的日期，在后台发送并在确认后清理。桌面版退出时可补发，次日补报由统计日字段归属。

升级后旧队列不参与发送，首次重新计数时换新安装 ID。以前在 CLI 显式关闭统计的设置继续生效。

### 官网与分发

- 正式官网是 `qynotes.com`，由 `appdev/QingYu` 的 `website/` 发布。中英文首页通过 TelemetryDeck Web 事件接口向 `qynotes.com` 命名空间上报 `pageview`，尊重浏览器的 DNT 和 GPC。应用日活按 `App.dailyActive` 或 `Cli.dailyUsage` 过滤。
- 公开版 Release 仓库是 `appdev/QingYu`。`scripts/collect-distribution.py --source github` 读取 Star、Fork、Watch、开放 Issue/PR 和各安装包累计下载量，服务端定时器每天 00:30 UTC 发送。每个 UTC 日、指标、安装包取最后一条快照。每日下载增量用相邻快照相减。
- 官网当前直接链接这个 GitHub 仓库的安装包。`download.qynotes.com` 是自有下载域名，现有镜像页提供另一个项目的包。CDN 日报只计算匹配轻羽安装包路径的 HTTP 200/206 GET 请求。分段下载可能产生多个请求。
- 已发布客户端直接查 `api.github.com/repos/appdev/QingYu/releases/latest`。新版在用户开启匿名统计时额外上报 `Distribution.updateCheck`。本仓 GPUI 的签名更新路径是 `download.qynotes.com/quiet-md/latest/`，需要轻羽签名公钥和已发布的清单才可用。
- `--source edge` 从 `qynotes.com` 的 Cloudflare Zone 读取首页、安装包和 GPUI 更新清单 GET 请求。服务器日报不采集 IP。独立的 `qingyu-distribution-edge.timer` 每天汇总上一 UTC 日，服务使用 systemd 从 `/etc/qingyu-distribution/cloudflare-token` 读取只限该 Zone 的只读凭据。

## 5. 待评估的计数（尚未采集）

每一项写明：回答哪个问题（对应第 1 节的 Q）、在哪里计数、隐私上要注意什么。

### 5.1 激活与规模（Q2、Q3）

| 名称 | 类型 | 在哪里计 | 批注 |
|---|---|---|---|
| `activation.first_doc` | 计数 | 这个安装第一次新建文档时计 1，只计一次 | 激活漏斗的关键一步：「装了」和「真的开始用」之间差多少 |
| `library.docs` | 档位 | 每天第一次打开时，按所有根文件夹的文档总数分档 | 区分轻度和重度用户，也给性能工作提供依据 |
| `library.folders` | 档位 | 同上，按顶层文件夹数分档 | 用来验证「多根平等」这个设计有没有人用 |
| `library.cloud` | 档位 | 文档库所在位置：本地、iCloud、OneDrive 等同步盘、其他 | 只发类别，不发路径。决定同步功能优先支持哪种 |

### 5.2 功能使用（Q4）

| 名称 | 在哪里计 | 批注 |
|---|---|---|
| `doc.create.{md,xml}` | 新建文档 | 两种格式各有多少人用，直接影响以后把精力放在哪个格式上 |
| `doc.open` | 打开文档（同一篇半小时内只算一次） | 和 `app.open` 一起算「每次打开平均看几篇」 |
| `block.insert.{table,datatable,board,mermaid,code,callout,columns,image,…}` | 通过菜单或 `/` 插入块 | 块类型用固定枚举，块里的内容不记 |
| `import.{obsidian,notion,markdown,docx,other}` | 导入完成 | 只记来源，不记文件名和数量。用来看迁移入口有没有用 |
| `export.{md,pdf,docx,html,print}` | 导出完成 | |
| `search.run` / `search.open_result` | 搜索、点开搜索结果 | 只记次数，**搜索词一律不记** |
| `quick_note.open` | 打开快速笔记的快捷键 | |
| `link.backlink_open` | 点开反向链接 | 双链功能有没有人用 |
| `history.restore` | 恢复历史版本 | 历史版本功能的价值 |
| `sync.{enable,disable,conflict,error.<code>}` | 云同步 | 错误码用固定枚举 |
| `settings.change.<key>` | 改了某项设置 | 只记设置项的名字（固定枚举），不记改成了什么。主题、字体例外：只记白名单里的值，其余归为 other |

### 5.3 质量（Q5）

| 名称 | 在哪里计 | 批注 |
|---|---|---|
| `crash` | 下次启动时发现上次崩溃了（`src/logging.rs` 的 panic hook 留下的标记） | **只计次数**，不发堆栈。堆栈可能带路径和文档片段；需要堆栈时请用户主动提交日志 |
| `update.fail.<stage>` | 更新失败：download / verify / install | 0.1.14 出过「更新包校验失败」，这项指标能更早发现这类问题 |
| `save.fail` | 保存失败 | 丢数据类问题的早期信号 |
| `startup.ms` | 档位：冷启动耗时，分为 <500、500-1000、1000-2000、2000+ 毫秒 | 和 `library.docs` 交叉看，就知道大库会不会拖慢启动 |

### 5.4 环境（Q6）

| 名称 | 批注 |
|---|---|
| `env.os_major` | 只发系统主版本号（如 macOS 26、Windows 11），决定最低支持哪个系统版本 |
| `env.lang` | 界面语言：zh-Hans、zh-Hant、en、ja 等七种之一，其余为 other。决定 README 和指南先翻译哪种语言 |

> **批注**：这一批按「每加一项都能回答一个具体问题」来挑，总共约 40 个名字。不在这里的功能，先不统计，等有了具体问题再加。每一项的计数位置都放在 `editor::Core` 和命令层之外的薄薄一层：编辑内核不依赖统计模块，统计关着的时候，所有计数调用都只是一次布尔判断就返回。

---

## 6. 关闭与清理

关闭应用统计后，桌面端删除本地安装 ID 和队列，CLI 停止计数和上报。运行 `qingyu telemetry off` 会同时清除 CLI 本地 ID 和待发数据。已经送达的信号由 TelemetryDeck 保管。

## 7. 新增统计项

在本文列明新增字段、要回答的问题和隐私边界。计数在应用或 CLI 的统计模块汇总。同步更新面向用户的说明，并验证开关关闭时不会采集、上报内容只含文档列出的字段。
