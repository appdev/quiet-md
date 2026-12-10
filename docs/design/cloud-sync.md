# 设计：Quiet 官方云同步

状态：用户已批准（2026-12-02），施工中；Day 1 的接口已冻结在 `cloud/shared/` 和 `crates/core/src/remote/cloud/`。用户已定：Beta 每人 2 GB；Beta 走单独的更新通道；其余按本稿建议。开发全部在长期分支 `feat/cloud-sync`（独立工作树）上进行，不进 main，用户明确同意后才合并；需要改共享代码的小而独立的改动先报总控，可能单独进 main。按最终形态写，不是最小可用版：多租户、可扩展的服务端，实时推送，服务端版本历史，配额和限流，可观测性和备份，删除账号和导出数据，协议版本，从本地迁到云端，大文件库，离线续传，全部冲突情形，三个桌面平台的完整界面，app.quiet.md 网页客户端，CLI 对等，安全评审，隐私政策和条款。

进度（2026-12-02 晚，`feat/cloud-sync`）：
- 测试环境已部署：`staging.api.quiet.md`（api Worker + Account/Library DO + R2 + D1）、`staging.app.quiet.md`（web Worker：登录、账号页、导出、删除账号、隐私和条款草稿）。免费套餐，长任务走 DO alarm + 每小时一个 Cron，没有用 Queues。
- 已完成：对象格式和协议、服务端全部接口（含恢复、撤销删除、导出、GC 和历史稀疏化、删除账号）、客户端引擎（QuietCloud、分块、续传、冲突记录、改名检测）、桌面运行时（每个文件夹一个同步线程 + 文件监听 + WebSocket 推送、系统浏览器 PKCE 登录、钥匙串）、`quiet sync` CLI。
- Google OAuth：客户端 id 见 4.4，web secret 已进 staging；真实 Google 账号的登录还没有人走过一遍（要在用户的 Google 账号上点同意）。
- 进行中：桌面界面（设置 › 同步、冲突提示条、版本历史）、Windows 实测、端到端验收。

用户明确排除、这次不做但要留好扩展点的：只用 Google 登录（留多身份提供方）、不做端到端加密和同步密码（留 `enc` 字段）、不做设备管理界面（留会话数据）、不收费（留 `plan` 和配额服务）、先海外（留区域字段）。

工期按「智能体编码」估算：常规团队 12 个月的量 ≈ 我们 12 天。

---

## 0. 用户看到的

原则：用户不需要理解「同步」。登录后打开开关就同步，平时只看到一个小图标；只有需要用户动手时才出声。

### 0.1 桌面端（macOS、Windows、Linux 一致）

- **设置 › 同步**（用户 2026-12-04 定：原来的「文件夹」和「账号」两页合成这一页，文件夹在本地还是上云都在这里管）
  - 未登录：一句说明（「在你的所有电脑上使用这些文件夹」）和「用 Google 登录」按钮；下面照样列出本机的文件夹（开关等登录）和「添加文件夹」。
  - 登录中：「请在浏览器中完成登录」和「取消」，下面同上。
  - 已登录：头像、邮箱、云空间用量条（已用 / 配额）。
    - 下面是**本机的顶层文件夹列表**，每行：名字，位置 · 状态（只在这台电脑上 / 已同步 · 2 分钟前 / 正在上传 312/2,048 / 离线 / 需要处理 + 原因），「⋯」菜单（在访达中显示、检查未使用资源、移除…），开关；列表末尾「添加文件夹」。
    - 旧「文件夹」页的其余设置搬走：快速笔记和每篇保留的版本数进 设置 › 通用；回收站本来就在设置侧栏里有一行，不再在页面里重复。
    - 再往下是**云端有、本机没有的文件夹**，每行一个「下载到这台电脑」，可以选位置，默认放在文稿下。
    - 底部是「退出登录」和「注销账号」。（网页客户端起，不再有单独的账号页，见 §0.2。）
- **侧栏**：同步中的顶层文件夹，标题右侧一个 12pt 的图标：
  - 已同步：不显示，悬停时显示「已同步 · 时间」；
  - 正在同步：细圆环转动；
  - 离线：云朵加斜线；
  - 需要处理：黄色圆点，点开说明原因和处理办法。
- **文件夹的「…」菜单**：同步到云端 / 停止同步（本机文件保留）/ 从云端删除这个文件夹（二次确认）。
- **冲突**：两台设备改了不同的块，自动合上。同一个块两边都改了，文档里这一块上方出现提示条：「这一段在 <设备名> 上也改过」，三个按钮：
  - 保留这台设备的；
  - 用 <设备名> 的；
  - 都保留。

  不点也不丢：两份都留着，提示条一直在。
- **版本历史**：现有的版本抽屉里加入云端版本，标出设备名和时间，可以预览和恢复。被删除的文档在回收站里多一个「云端已删除」分组，可以找回。
- **大文件库首次上传**：文件夹行显示进度和剩余量，可以暂停；关掉应用再开会续传。
- **空间满了**：状态变成「需要处理」，写「云空间已满（2 GB），新改动只保存在这台电脑上」。
- **离线**：照常编辑，图标变成离线，联网后自动补传。
- **应用版本太旧**：出现「请更新 Quiet 以继续同步」，附更新按钮。

### 0.2 app.quiet.md

- **登录页**：用 Google 登录。
- **账号页**：谁登录、云空间用量、文件夹列表（每个的大小、最后同步时间）、导出全部数据、删除账号和全部数据、退出登录。
- **网页客户端**：在浏览器里打开和编辑云端文件夹，界面和桌面端一致（wasm 版，见第 12 节）。
- **隐私政策**、**服务条款**、**系统状态**。

**定法（用户 2026-12-02）：** 云端的管理都在桌面端的 设置 › 同步 里完成（用量、文件夹、下载、从云端删除、最近删除、导出、注销），用户不必另学一个界面。网页客户端做好后，app.quiet.md 就是网页客户端本身：账号页不再是单独的界面，而是它的一个子路径（如 `/settings/account`）。隐私政策、服务条款、系统状态也挂在它下面。在网页客户端完成之前，现在的账号页先留着，作为兜底（电脑丢了或卸载了应用的人也能导出、注销）。**2026-12-04 起（用户定）：** 单独的账号页已删，网页客户端左下角的账号直接进 设置 › 同步；`/account…`、`/settings/account` 跳到 `/?settings=sync`，注销仍由 设置 › 同步 提交到 `/settings/account/delete`（要近期登录）。

### 0.3 界面上不出现的词

提交、推送、拉取、分支、manifest、设备 id、同步密码。

---

## 1. 整体架构

```text
 桌面端 / CLI（Rust）                                  Cloudflare（全部）
 ┌───────────────────────────────┐   HTTPS / WSS    ┌──────────────────────────────────────────────────┐
 │ 同步运行时 src/cloud           │ ───────────────▶ │ api.quiet.md  Worker「api」                       │
 │  ├ 登录（浏览器+PKCE+回环）    │                  │  ├ 鉴权中间件（会话、协议版本、限流）             │
 │  ├ 调度（改动/聚焦/推送）      │ ◀─── 推送 ─────── │  ├ 对象存储 R2「quiet-objects」                   │
 │  ├ 文件监听（notify）          │                  │  ├ D1「quiet-accounts」：账号、身份、会话、库、     │
 │  └ 状态模型 → 界面             │                  │  │   配额、版本索引                               │
 │ 引擎 crates/core/remote        │                  │  ├ DO「Library」每库一个：head CAS、提交日志、      │
 │  ├ engine::sync（已有）        │                  │  │   WebSocket 推送（可休眠）                      │
 │  └ QuietCloudRemote（新）      │                  │  ├ DO「Account」每账号一个：用量计数、令牌桶限流   │
 │ 钥匙串：会话 token             │                  │  ├ DO 闹钟分步：删除、导出、垃圾回收、版本稀疏化  │
 └───────────────────────────────┘                  │  ├ Cron（每小时）：派发到期的删除、导出过期、补 GC │
 浏览器 ─▶ app.quiet.md  Worker「web」：页面、Google  │  └ Analytics Engine / Logpush：指标和日志          │
          回调、账号页、wasm 网页客户端（静态资源）    └──────────────────────────────────────────────────┘
```

- **同步单位**是顶层文件夹，云端叫「库」。一个账号有多个库，用户选哪些顶层文件夹同步。
- **对象模型照搬 git 的思路**（第 2 节）：blob、tree、commit 都按内容寻址。`remote::engine` 的 `SyncRemote` 接口不变。
- 两个 Worker：`api`（`api.quiet.md`）和 `web`（`app.quiet.md`）分开部署、分开限流；共用 D1 和 R2。
- **多租户隔离**：每个请求先由会话得到 `user_id`，库和对象的访问一律按 `user_id` 过滤；R2 的键带 `user_id` 前缀，就算别人知道某个 sha 也取不到。
- **扩展性**：
  - 热点只在单个库的 DO（每库每秒的提交数有上限，见 5.3），库之间互不影响；
  - D1 只放账号和索引这类小数据，单库 10 GB 上限足够数十万用户；超过时按 `user_id` 分库（`quiet-accounts-00…0f`），路由层已经按 `user_id` 取库，迁移时不用改接口。

---

## 2. 对象格式（引擎和服务端之间的契约）

全部对象按内容寻址，id 是 git 风格的 SHA-1（`blob_sha` 已有），十六进制 40 位。对象一旦写入就不再改；删除只由垃圾回收做。

| 对象 | 内容 | 说明 |
|---|---|---|
| blob | 文件原始字节 | 文件内容。超过 32 MB 的文件分块：blob 是一个「块列表」对象，列出各块的 sha |
| chunk | 大文件的一块，8 MB | 只在大文件里出现 |
| tree | 一个目录：`[{name, kind: file\|dir, sha, size?, chunks?}]`，按名字的 UTF-8 字节排序，紧凑 JSON；文件才有 `size`，分块的大文件另有 `chunks`（块列表对象的 sha），`sha` 仍是整个文件的 blob id | 和 git 的 tree 一样，按目录分层；不记权限位 |
| commit | `{v, tree, parent, device, device_name, time, message, enc, format, app}` | `v` 是对象格式版本；`format` 是文件夹的 FORMAT（6）；`enc` 现在固定 `"none"` |

- **分层 tree 是为了大文件库**：10 万个文件、改一个文件，只需新写一个 blob、它所在路径上的几个 tree 和一个 commit。比较两次提交时，只往下走 sha 不同的子目录。
- **大文件**：分块上传，可续传（第 6.4 节）。单文件上限 1 GB，同时受账号配额约束。
- `SyncRemote` 的映射：
  - `tree(commit)` 展开整棵 tree；
  - `changed(a, b)` 比较两棵 tree，只读不同的子树；
  - `snapshot` = tree 加并发下载 blob；
  - `commit` = 上传缺的对象，然后比较后交换 head。

  这些都在客户端 `QuietCloudRemote` 里完成，服务端只存取对象、守住 head。

---

## 3. 服务端 API（`api.quiet.md`，`/v1`）

通用约定：

- `Authorization: Bearer <token>`；
- `Quiet-Protocol: 1`，`Quiet-App: <版本>/<平台>`；
- 返回 JSON；错误统一 `{error: {code, message, retry_after?, missing?, head?}}`（`head_moved` 附当前 head）。

| 方法 | 路径 | 说明 |
|---|---|---|
| POST | `/v1/auth/google` | `{id_token, device_name, platform}` → `{token, user}`（第 4 节） |
| POST | `/v1/auth/logout` | 作废当前会话 |
| GET | `/v1/sessions` | 账号仍有效的登录 `[{id, kind, device_name, platform, app_version, created, last_seen, current}]`，按最近使用排；`id` 是 token 哈希的前 16 位 |
| DELETE | `/v1/sessions/:id`、`/v1/sessions` | 退出一台设备 / 全部设备（含当前）→ `{revoked, current}`；同时关掉这些会话开着的实时通道（4401） |
| GET | `/v1/me` | 账号、用量、配额、plan、各项限制 |
| DELETE | `/v1/me` | 删除账号：立即作废全部会话、标记删除，后台在 24 小时内删完数据 |
| POST / GET | `/v1/me/export`、`/v1/me/export/:id` | 生成导出包（全部库的最新状态打成 zip，可选带历史），完成后给一个一次性的下载链接，24 小时有效 |
| GET / POST | `/v1/libraries` | 列出 / 新建库 `{name, format}` |
| GET / PATCH / DELETE | `/v1/libraries/:id` | 详情 / 改名 / 删除（30 天内可在账号页撤销） |
| GET / POST | `/v1/libraries?deleted=1`、`/v1/libraries/:id/undelete` | 30 天内删除的库 / 恢复 |
| GET | `/v1/exports/:id/:token` | 导出的一次性下载链接（不要会话，由 `/v1/me/export/:id` 给出） |
| GET | `/v1/libraries/:id/head` | `{commit, seq}` |
| POST | `/v1/libraries/:id/head` | `{expect, commit}` 比较后交换：成功 200；head 已变则 409，附当前 head |
| POST | `/v1/libraries/:id/commit` | 一次请求推送：请求体第一行是 `{expect, commit}` 的 JSON，换行后是新对象（`/objects/batch` 的分帧，最多 `max_upload_objects` 个、`max_request_bytes`）。先像 `/objects/upload` 一样存对象（服务端已有的只刷新宽限，配额全有或全无、上传限流照旧），再像 `POST .../head` 一样校验并比较后交换；回答也一样（`{commit, seq}`，或 409 `head_moved` 附 head、409 `missing_objects` 附缺的） |
| POST | `/v1/libraries/:id/changes` | `{from, to?, budget?}`：两次提交之间变了的文件 `[{path, before, sha, size, chunks?}]`（`to` 省略 = 当前 head；`from` 为 null = 全部）。回答第一行是 `{head, to, changes}` 的 JSON，换行后按分帧依次是：`to` 的 commit 和它比 `from` 多出来的 tree（最多 1 MB，设备不用再取就能在上面提交），然后是变了的小文件内容，从小到大，最多 `budget`（上限 `max_inline_bytes`，8 MB）且最多 32 个，分块的大文件不带。`changes` 为 null：`from` 不在、或差异太大（超过 400 个 tree 或 2000 个文件），由设备自己比较 tree |
| GET | `/v1/libraries/:id/log?before=&limit=` | 提交日志（版本历史用） |
| POST | `/v1/libraries/:id/history` | `{path}` → 一个文件的历次版本 `[{commit, sha, time, device_name}]`。路径放请求体：地址会进 Workers 日志，文件名不能进 |
| POST | `/v1/libraries/:id/restore` | `{commit}` 把整个库恢复到某次提交：服务端写一个新提交，不改写历史 |
| POST | `/v1/objects/missing` | `{shas: [...]}`（每次最多 1000 个）→ 缺的那些 |
| PUT / GET | `/v1/objects/:sha` | 上传（服务端重新算 sha，对不上就拒）/ 下载；单个请求最多 32 MB |
| POST | `/v1/objects/batch` | `{shas}` → 打包下载多个小对象（首次下载提速，减少请求数） |
| GET | `/v1/libraries/:id/live` | WebSocket：服务端推 `{type: "head", commit, seq}`；客户端可发 `{type: "ping"}` |
| GET | `/v1/status` | 服务状态、最低支持的协议版本、最低支持的应用版本 |

`/commit` 和 `/changes` 是后加的（协议版本仍是 1，旧接口都在）：没有它们的服务端回答 404 `no route …`，客户端就记下这个地址、改用分开的请求（`/objects/missing`、`/objects/upload`、`POST .../head`；`GET .../head`、逐个取 commit 和 tree），所以新客户端连旧服务端、旧客户端连新服务端都照常同步。

**一次编辑的请求数**（2026-12-02 实测 staging，连接已热，每个请求约 0.2–0.5 秒）：

| | 以前 | 现在 |
|---|---|---|
| 编辑的设备 | `GET head` → `/objects/missing` → `/objects/upload` → `POST head`，约 1.3 秒 | `/commit`，约 0.5 秒 |
| 另一台设备（推送之后） | `GET head` → 取 commit → 逐个取 tree → 取内容，约 0.9 秒 | `/changes`，约 0.3 秒 |
| 合计（`latency_of_an_edit_reaching_another_device`） | 1.8–3.4 秒 | 0.8–1.1 秒 |

**head 写入时的校验**（Library DO 里串行执行）：

- `expect` 等于当前 head；
- 新 commit 和它引用的、比父提交多出来的 tree 和 blob 都已在 R2（只查新增部分，数量有界）；
- 配额够；
- commit 的 `format` 被服务端支持。

通过后才移动 head，然后：

- 写版本索引（第 5.2 节）；
- 更新用量；
- 推送给同一库的其他在线设备。

---

## 4. 账号和登录

### 4.1 数据（D1）

```sql
users(id PK, email, name, picture, plan DEFAULT 'free', region DEFAULT 'global',
      quota_bytes, created_at, deleted_at)
identities(provider, subject, user_id, email, created_at, PRIMARY KEY(provider, subject))  -- 现在只有 'google'
sessions(token_hash PK, user_id, kind,            -- 'app' | 'cli' | 'web'
         device_id, device_name, platform, app_version, created_at, last_seen, expires_at, revoked_at)
libraries(id PK, user_id, name, format, enc DEFAULT 'none', region, created_at, deleted_at, bytes, files)
file_versions(library_id, path, commit, sha, size, time, device_name, deleted INTEGER,
              PRIMARY KEY(library_id, path, commit))
audit(id, user_id, kind, detail, ip_hash, time)   -- 登录、删除、导出、恢复这类账号级操作
```

- **多身份提供方**：`identities` 表，以后加 Apple、GitHub、邮箱登录，只是多一种 `provider`。
- **区域**：`users.region` 和 `libraries.region`。以后中国大陆是单独的一套部署（数据不出境），账号按区域路由；R2 也支持欧盟管辖。现在都是 `global`。
- **付费**：`users.plan` 和 `quota_bytes`，配额检查集中在 Account DO 一处。以后接支付，只改 plan 和配额，不动同步协议。

### 4.2 桌面端和 CLI 登录：系统浏览器 + PKCE + 本机回环地址

1. 应用在 `127.0.0.1` 上开一个随机端口，生成 PKCE 的 `code_verifier`、`state` 和 `nonce`。
2. 用系统浏览器打开 Google 授权页：
   - `client_id` 用「桌面应用」类型的客户端；
   - `redirect_uri=http://127.0.0.1:<端口>`；
   - `scope=openid email profile`；
   - 带 `code_challenge`（S256）。
3. Google 跳回本机端口，应用核对 `state`。浏览器里显示一个页面：「已登录，可以回到 Quiet 了」，样式和 app.quiet.md 一致。
4. 应用用 `code` + `code_verifier` 向 Google 换 `id_token`，再发给 `POST /v1/auth/google`。
5. Worker 用 Google 的公钥（JWKS，按缓存头缓存）验签，核对：
   - `iss`；
   - `aud`（只认我们的客户端 id）；
   - `exp`、`nonce`；
   - `email_verified`。

   然后按 `(google, sub)` 找到或建立账号，返回会话 token（32 字节随机数，库里只存 SHA-256）。
6. token 存进系统钥匙串：macOS 钥匙串、Windows 凭据管理器、Linux Secret Service（`keyring` crate）。

补充：

- 应用会话 365 天滑动续期，CLI 会话 90 天；网页会话 30 天，用 HttpOnly cookie。
- 为什么用回环地址、不用 `quietmd://`：Google 对桌面应用推荐回环地址，新建的桌面客户端不支持自定义 scheme；也省得在三个系统上分别注册 URL scheme。端口只在登录的那一分钟开着，只接受一次带正确 `state` 的回调。
- 没有图形界面的机器：`quiet sync login --device` 走 Google 的设备码流程（在另一台设备上打开链接、输入代码）。

### 4.3 网页登录（app.quiet.md）

「Web 应用」类型的客户端，服务端用授权码换 token（带 PKCE 和 `nonce`），验证后设 cookie：

- `__Host-` 前缀，HttpOnly、Secure、SameSite=Lax；
- 所有改动类请求另外校验 `Origin`。

实现（`cloud/web`）：`state`、`code_verifier`、`nonce` 放在 10 分钟的 `__Host-quiet_oauth` cookie 里；回调里用 Web 客户端的 secret 换 `id_token`，交给 api Worker 的 `Internal.signIn`（service binding，外网访问不到）按同一套规则验签、核对 `nonce`，开一个 `kind='web'` 的会话；会话 cookie 是 `__Host-quiet_session`。web Worker 直接读共享的 D1 认会话，账号相关的操作都经 `Internal`、只用会话里的 user id。页面没有脚本（CSP 不允许），改动都是表单 POST。`/auth/desktop-done`（和 `/signed-in`）是桌面登录完成后可以打开的页面，`?error=` 显示失败原因（只认几个固定的代码）。staging 另有 `POST /auth/test`，用 api 的 `test:` 登录做自动检查。没配 Google 的 Web 客户端时登录页直接说明，按钮不可用。

### 4.4 要用户在 Google Cloud Console 里建的东西

**已建好（2026-12-02）**：Google Cloud 项目 `quiet-516421`（控制台 https://console.cloud.google.com/auth/clients?project=quiet-516421 ），不要再新建项目或客户端。

- Web 客户端「Quiet Web (app.quiet.md)」：`314653000605-98hl6bdas5pa6t4ad6molvkcujpq9set.apps.googleusercontent.com`
  - JavaScript 来源：`https://staging.app.quiet.md`（正式域名上线时再加 `https://app.quiet.md`）；
  - 重定向：`https://app.quiet.md/auth/google/callback`、`https://staging.app.quiet.md/auth/google/callback`、`http://localhost:8787/auth/google/callback`。
- 桌面客户端「Quiet Desktop」：`314653000605-sa5f21o0eo34oc9js7s5qv3qeotsgqf3.apps.googleusercontent.com`
- secret 只在维护者 Mac 的钥匙串：`quiet-google-web-secret`、`quiet-google-desktop-secret`（`security find-generic-password -s <名字> -w`）；Web 的同时在 web Worker 的 wrangler secret `GOOGLE_WEB_CLIENT_SECRET`。最初建的两条旧 secret（Web `****kgvj`、桌面 `****jNlO`）已于 2026-12-02 用户本人真实登录 staging 通过后删除。现用的是 Web `****mpa2`、桌面 `****21W3`。
- 上线前待补：`cloud/web/src/legal.ts` 里的联系邮箱（privacy@ / hello@ / abuse@quiet.md）是占位，邮箱建好前别启用正式域名。

下面是最初的清单（项目名等以上面为准）：

1. 新建项目 `quiet-sync`。
2. **OAuth 同意屏幕**：
   - 用户类型：External；
   - 应用名：Quiet；支持邮箱：维护者邮箱；Logo：Quiet 图标；
   - 首页：`https://quiet.md`；
   - 隐私政策：`https://app.quiet.md/privacy`；服务条款：`https://app.quiet.md/terms`；
   - 授权域名：`quiet.md`；
   - 范围只加 `openid`、`userinfo.email`、`userinfo.profile`（都是非敏感范围，不用 Google 安全审核，只要品牌验证）；
   - 发布状态：内测期是「测试」（最多 100 个测试用户）；公测前提交品牌验证，再切「正式」。
3. **凭据 › 创建 OAuth 客户端 ID**，两个：
   - **「桌面应用」**，名字 `Quiet desktop`：不用填重定向地址。
   - **「Web 应用」**，名字 `Quiet web`：
     - JavaScript 来源：`https://app.quiet.md`、`https://staging.app.quiet.md`；
     - 重定向 URI：`https://app.quiet.md/auth/google/callback`、`https://staging.app.quiet.md/auth/google/callback`、`http://localhost:8787/auth/google/callback`。
4. 把两个客户端 id 和 Web 客户端的 secret 交给同步线。secret 存进 Worker 的 secret，不进仓库。桌面客户端的 secret 按 Google 的规定不算机密，可以编进应用。
   落地：api 的 `GOOGLE_CLIENT_IDS` 写两个 id（逗号分隔）；web 的 `GOOGLE_WEB_CLIENT_ID` 写 Web 客户端 id；`npx wrangler secret put GOOGLE_WEB_CLIENT_SECRET -c web/wrangler.jsonc --env staging`（prod 同理），然后重新部署。


### 4.5 Sign in with Apple（iPhone、iPad、网页、电脑）

App Store 审核 4.8：有 Google 登录的 iOS 应用必须同时提供 Sign in with Apple。服务端在 `cloud/api/src/apple.ts`，接口 `POST /v1/auth/apple`，body `{ identity_token, authorization_code?, nonce, name?, device_id, device_name, platform }`，返回和 `/v1/auth/google` 一样的 `SignedIn`。

- **校验**：Apple JWKS（`https://appleid.apple.com/auth/keys`），`iss` = `https://appleid.apple.com`，`aud` 是 `APPLE_CLIENT_IDS` 之一（bundle id `com.s1dashu.quietmd` 和网页的 Services ID `com.s1dashu.quietmd.web`）；客户端发 nonce 原文，token 里的 `nonce` 是它的 SHA-256（hex），对不上就拒。身份写进 `identities`，`provider = 'apple'`，`subject` = Apple 的 `sub`。
- **和已有账号合并**：新身份的邮箱经提供方确认时（Google 一律要求 `email_verified`；Apple 要 `email_verified` 且不是 `@privaterelay.appleid.com` 转发地址），并入已有同邮箱的账号，否则另建账号。只并入**还没有同一提供方身份**的账号：回收再分配的邮箱不会接管别人的账号。Apple 的资料（转发地址、只给一次的名字）不覆盖账号已有的邮箱、名字、头像；Google 的照旧覆盖。
- **封闭测试**：新账号同样要在白名单里；转发地址的人要按转发地址加（或加 `@privaterelay.appleid.com` 放行所有转发地址）。**App Store 审核员用自己的 Apple ID 登录，送审前必须放行**（白名单加审核员要用的地址，或审核期间对 `@privaterelay.appleid.com` 放行）。
- **授权码换 refresh token**：用 `.p8` 签 ES256 的 client secret（`iss` 团队 id、`sub` client id、`aud` `https://appleid.apple.com`、5 分钟有效，`kid` 为 key id），调 `https://appleid.apple.com/auth/token`。refresh token 用 AES-GCM 加密存 `apple_tokens`（迁移 0004），密钥由 `.p8` 经 HKDF 派生：换了 `.p8`，旧 token 解不开，那些账号删除时的撤销跳过并记日志。换码失败不影响登录。
- **删除账号**：`deleteAccount` 先对每个 Apple 身份调 `https://appleid.apple.com/auth/revoke`（`token_type_hint=refresh_token`），再删 `apple_tokens`、照常清除（审核 5.1.1(v)）。失败只记日志，不挡删除。
- **密钥**（wrangler secret，api Worker，staging/prod 各一份）：`APPLE_P8`（.p8 文件全文；也认 `\n` 转义、钥匙串 `security -w` 输出的十六进制和去掉首尾行的正文）、`APPLE_KEY_ID`、`APPLE_TEAM_ID`。没配时校验和登录照常，换码和撤销跳过（日志 `apple: no .p8 key …`）。2026-12-04 已配：key id `4K785M39F5`，团队 `9UXM7M6CX5`，staging 和 prod 都有；.p8 备份在本机钥匙串 `quiet-apple-siwa-p8`。自检：用它签的 client secret 拿假授权码调 `/auth/token`，回 `invalid_grant`（码无效）而不是 `invalid_client`，说明密钥被 Apple 认可。
- **staging 测试登录**：和 Google 一样，`identity_token` 为 `test:<TEST_AUTH_SECRET>:<email>` 时跳过 Apple 校验（只在 staging/dev），邮箱视为已确认。
- **网页和电脑**（2026-12-05）：Services ID `com.s1dashu.quietmd.web`（Apple 开发者后台的 “Quiet Web”，绑主 App ID，域名 `app.quiet.md`、`staging.app.quiet.md`，回调 `https://<域名>/auth/apple/callback`；Apple 只回调 https 地址）。web Worker 的 `APPLE_SERVICES_ID` 配上它才显示「通过 Apple 登录」。流程：`GET /auth/apple` 记下 state、nonce 和用途（`__Host-quiet_apple` cookie），跳到 Apple（`response_mode=form_post`）；Apple 从它自己的站点 POST 回 `/auth/apple/callback`，这个请求不带本站的 SameSite cookie，所以只把回答存进 `__Host-quiet_apple_answer` cookie、303 到 `/auth/apple/finish`（顶层 GET，带得上 cookie），在那里核对 state 再登录。电脑上的 App 打开 `/auth/apple?desktop=<端口>&state=…&nonce_hash=…`（`signin::begin_apple`），finish 把 id token 和授权码交回 `http://127.0.0.1:<端口>/apple`，App 自己带 nonce 原文去换会话；nonce 原文不出 App。
- **登录方式（账号关联）**：设置 › 同步 › 登录方式列出账号的 Google 和 Apple，各自添加或移除（不能移除最后一个）。`GET /v1/me` 带 `sign_ins`；`POST /v1/me/sign-ins`（body 同登录，去掉设备字段，带 `provider`）加一个：这个身份已属于另一个账号时，那个账号**没有文件夹、没用空间**就并过来（它的身份和 Apple token 移到这里，会话作废，账号标删除；两边都有的同类身份保留这边的），有文件夹就拒（`LINK_IN_USE`）；这个账号已有另一个同类身份也拒（`LINK_HAS_ONE`）。`DELETE /v1/me/sign-ins/:provider` 去掉一个，Apple 的同时去 Apple 撤销授权。网页上添加走 `/auth/google?link=1`、`/auth/apple?link=1`，回到 `/?settings=sync&linked=<provider>` 或 `&link_error=<in_use|has_one|signed_out|failed|cancelled>`。审计记 `link`、`unlink`。
- **iOS 的 Google 登录**：iOS 专用 Google OAuth 客户端建好后，把它的 client id 追加进三个环境的 `GOOGLE_CLIENT_IDS`（逗号分隔）再部署 api。

### 4.6 邮箱验证码登录（四端，2026-12-05）

服务端在 `cloud/api/src/email.ts`。`POST /v1/auth/email/start` `{ email }` 发码，`POST /v1/auth/email/verify` `{ email, code, device_id, device_name, platform }` 换会话（返回和 Google 一样的 `SignedIn`）。

- **发信**：Cloudflare Email Service（Workers Paid 才能发给任意收件人），api Worker 的 `send_email` 绑定 `EMAIL`，发件人 `EMAIL_FROM` = `no-reply@quiet.md`（绑定里 `allowed_sender_addresses` 只放这一个）。quiet.md 用 `wrangler email sending enable quiet.md` 开通，Cloudflare 自动建好记录：`cf-bounce.quiet.md` 的 MX 和 SPF（`include:_spf.mx.cloudflare.net`）、`cf-bounce._domainkey.quiet.md` 的 DKIM、`_dmarc.quiet.md` 的 `p=reject`。Gmail 实测 SPF、DKIM（d=quiet.md）、DMARC 都 PASS，3 秒进收件箱。每月 3000 封免费，之后每千封 $0.35。
- **邮件**：中文在上、英文在下，验证码也放进标题（手机通知里直接看到），纯文本和 HTML 两份，没有图片和追踪。
- **验证码**：6 位数字，均匀随机；只存 HMAC-SHA256（密钥是 wrangler secret `EMAIL_CODE_SECRET`，staging/prod 各一份，丢了重设即可，只会让没用的码失效），表 `email_codes`（迁移 0005），每个邮箱最多一条，再要一次就替换。10 分钟过期；5 次机会，每次先原子地扣次数再比对，所以并发猜也超不过 5 次；比对用 `timingSafeEqual`；对的那次用 `DELETE … RETURNING` 删掉，同一个码并发提交只有一个能换到会话。全角数字、空格、横线按同一个码处理。
- **限流**：沿用每 IP 每分钟 20 次登录（`auth_per_ip_per_minute`），另加：同一邮箱 60 秒内只发一次（回 429 和 `retry_after`）、每小时 5 次；同一 IP 每小时 10 次发码。都在 `Limiter` Durable Object 里，按哈希命名，不存原文。
- **防枚举**：发码接口不查账号，对任何邮箱都发同样的邮件、回同样的 `{ sent, resend_after, expires_in }`；码不对和没码可验也回同样的话（`EMAIL_CODE_WRONG` / `EMAIL_CODE_EXPIRED`，客户端按这两句话分辨「再输一次」和「重新发送」）。封闭测试（staging）和账号已在删除，只在验对之后才说，只有邮箱主人看得到。
- **账号合并**：身份写进 `identities`，`provider = 'email'`，`subject` = 小写邮箱。验对的邮箱算经过确认，和 Google、Apple 一样并入同邮箱、还没有邮箱身份的账号；反过来，先用邮箱建的账号，之后用同邮箱的 Google 登录也并进来。登录方式里能添加（发码到要加的地址，验对即加，`LinkSignIn` 的 `{ provider: "email", email, code }`）和移除。
- **客户端**：桌面和 iOS 的设置 › 同步有「用邮箱登录」，对话框（`src/cloud/ui/email.rs`）两步：邮箱 → 验证码，验证码框只收数字（全角转半角，粘贴整段邮件文字也只留数字），满 6 位自动提交，错了清空重输，「N 秒后可重新发送」倒数；iOS 登录页同样的输入框代替三个按钮，键盘升起时整页上移。网页走 web Worker 的 `/auth/email` 两页表单（`autocomplete="one-time-code"`，无脚本），添加走 `/auth/email?link=1`。CLI：`quiet sync login --email [ADDRESS]`，在终端里输码；没有终端（脚本、`quiet mcp`）时只发码，之后 `--code CODE` 登录。网页的注销要求重新登录时，按账号已有的登录方式去 Google、Apple 或邮箱。
- **没配好时**：没有 `EMAIL` 绑定、`EMAIL_FROM` 或 `EMAIL_CODE_SECRET`（dev 有固定密钥）时两个接口回 `unavailable`，其余照常；自部署不开通 Email Service 也不受影响。

---

## 5. 服务端细节

### 5.1 Durable Objects

- **`Library`**（每库一个，用 SQLite 存储）：
  - 当前 head 和单调递增的 `seq`，最近的提交日志；
  - 比较后交换在 DO 内天然串行；
  - 用可休眠的 WebSocket 管理在线设备：连接空闲时 DO 休眠、不计时长，head 一变广播给除提交者以外的连接；
  - 每库每 10 秒最多 20 次提交，超过返回 429，客户端退避后重试。
- **`Account`**（每账号一个，用 SQLite 存储）：
  - 对象索引：这个账号的全部对象（sha、种类、大小、是否传完），`/objects/missing` 一次查询就能答；
  - 小对象本体：tree、commit 和块列表直接存在这里，只有 blob 进 R2。这样移动 head 前检查新提交是否完整、比较两棵 tree 写版本索引，都不用走网络，也不受单次请求子请求数的限制；
  - 用量计数：新对象写入时累加，GC 时扣减；
  - 令牌桶限流：按账号限制每分钟请求数和上传字节数；
  - 配额检查。

### 5.2 版本历史和恢复

- 每次 head 移动时，Library DO 比较新旧 tree，把有变化的路径写进 D1 的 `file_versions`。这样查一个文件的历史只要一次索引查询。
- **保留策略**：
  - 30 天内的每次提交全部保留；
  - 30 天到 1 年，每小时留一个；
  - 1 年以上，每天留一个。

  稀疏化在每日 GC 的第一步做（Account DO 的闹钟逐个调 `Library.thin`）：被稀疏掉的提交从日志里移除，`file_versions` 里对应的行一并删除，它们独有的对象交给 GC。按服务端写入时间（`log.at`）分桶，head 永远保留。以后不同 plan 可以有不同的保留期。
- **删掉的文件只留 30 天**（`KEEP_DELETED`）：上面留下的旧提交只替还在的文件存旧版本。GC 先从「近期提交」（head、30 天内的每次提交、30 天前最近的一次）记下所有出现过的路径（`gc_live`），再标记更早的提交时，路径不在其中的文件（30 天前就删了）不标记；同样内容别处还用着就照样留着。这些路径在 `file_versions` 里的行一并删掉（只删到本次开始时的 head，之后重建的同名文件不受影响），导出历史时跳过。按服务端时间（`log.at`）算，不信客户端的提交时间；也不靠 `file_versions` 里的删除行（稀疏化可能把它删掉）。旧提交的 tree 保留，只是缺了这些文件的内容。
- **恢复**：
  - 恢复单个文件：客户端把旧 blob 写回去，当作一次普通修改（可撤销）；
  - 恢复整个库：`/restore` 写一个以旧 tree 为内容的新提交，不改写历史。

### 5.3 配额、限制、滥用防护

| 项 | 默认（免费 / 测试期） |
|---|---|
| 云空间 | 2 GB（Beta，用户定；含历史版本占用；界面上分开显示「当前文件」和「历史版本」） |
| 单文件 | 1 GB（不超过账号配额） |
| 单库文件数 | 50 万 |
| 请求 | 每账号每分钟 600 次；登录接口每 IP 每分钟 20 次 |
| 上传 | 每账号每小时 2 GB |
| 提交 | 每库每 10 秒 20 次 |

- 超额返回 413 或 429，附 `retry_after`；客户端据此退避，并在界面上用人话说明原因。
- 没有公开分享链接，也就没有拿来当网盘外链的滥用面。
- 只能用验证过邮箱的 Google 账号登录。
- Cloudflare WAF 和托管规则挡住扫描和撞库；`/v1/auth/*` 另加 IP 限流。
- 可疑行为（短时间注册大量账号、异常上传量）记进 `audit` 并报警；提供 abuse 联系邮箱。

### 5.4 垃圾回收

- 对象按账号做标记-清除：从各库的保留提交出发，标出所有可达对象，没被标到、而且写入超过 7 天的对象删除。7 天宽限避免误删还在上传途中的对象。
- **实现（2026-12-02，按免费 Workers 计划做，不用 Queues）**：后台任务都跑在 Account DO 的闹钟里，一次闹钟只做一小步（几十个子请求、几 MB 数据、一千来行），做完立刻排下一步。免费计划每次调用 50 个子请求、10 ms CPU，DO 闹钟每次都是新的一次调用，所以总量不受限、单步不超限。代码在 `cloud/api/src/jobs.ts`。
  - 每个 Account DO 自己排每日 GC（第一次写入时排上，跑完排 24 小时后）；期间没有写入时只做轻量的一步，每 7 天做一次完整的。
  - 步骤：读出账号的全部库（含 30 天内删除的，它们还能恢复）→ 逐库稀疏化并取回保留的提交 → 先从各 head 标记（`cur=1`），再从其余保留提交标记（`cur=0`）→ 删除没标到且 `created` 早于开始时间减 7 天的对象（R2 一次删 1000 个键，期间 `blockConcurrencyWhile`，上传不会和删除交错）。
  - 用量拆分：`history` = 只被历史提交引用的对象大小，记在 DO 里；`/v1/me` 返回 `current = 已用 − history`。
  - 防竞态：`/objects/missing`、`reserve`、`putSmall`、`accept` 和 head 校验每次告诉客户端「已有」时都把对象的 `created` 刷成现在（一天最多刷一次），宽限重新起算；所以 GC 进行中被新提交引用的旧对象不会被删。
  - 每小时的 Cron 只做派发和兜底：把删除满 30 天的库交给账号 DO 永久删除，重新推一下没删完的账号，删掉过期的导出，给两天没跑 GC 的账号补排（`users.gc_at`）。每次 Cron 的子请求数有上限，剩下的下个小时继续。

### 5.5 删除账号和导出

- **删除**：
  1. 立即作废全部会话，账号标记删除（`DELETE /v1/me` 要带 `{confirm: <账号邮箱>}`；网页上要输入邮箱，且 10 分钟内登录过）；
  2. 账号 DO 的闹钟依次删除各库的 DO 存储和 `file_versions`、库的行，R2 对象（`u/<user>/` 和 `exports/<user>/` 两个前缀，分批 list 再 delete），会话、身份、审计、导出和用户的行，最后 `deleteAll` 自己的存储；Cron 每小时把没删完的账号再推一次；
  3. 24 小时内删完（实测几秒），完成后写一条审计记录 `account_deleted`（只有账号 id 和时间）；删完以后同一个 Google 账号再登录就是新账号；
  4. 备份里的数据在备份保留期（35 天）后自然过期，隐私政策里写明。
- **库的删除**：`DELETE /v1/libraries/:id` 软删除；`GET /v1/libraries?deleted=1` 列出 30 天内删除的（带 `deleted`、`purge_at`），`POST /v1/libraries/:id/undelete` 恢复；满 30 天由 Cron 交给账号 DO 永久删除（Library DO 存储、`file_versions`、库的行），对象随后由 GC 回收。
- **导出**：`POST /v1/me/export {history?}` 开始（每账号同时一个，每天最多 5 个），`GET /v1/me/export` 列出最近的，`GET /v1/me/export/:id` 看状态；准备好以后每次读状态都给一个新的一次性链接 `GET /v1/exports/:id/:token`（不要会话，链接就是钥匙；旧链接失效，用过一次也失效）；导出本身保留 24 小时，其间可以重复下载（刷新后 设置 › 同步 照样给「下载」），到期由 Cron 删除。文件名里的日期按下载的人所在地：链接带 `day=YYYY-MM-DD`（客户端按本机时区算）就用它，否则用 Cloudflare 判断的请求时区，再否则 UTC。
  - zip 不压缩（笔记小，附件本来就压缩过，CPU 也省），每个文件带数据描述符，偏移超过 4 GiB 用 ZIP64；路径是 `<库名>/<路径>`，同名的库加 `(2)`；带历史时另有 `<库名> (history)/<路径> (<UTC 时间>)<扩展名>`，每个保留提交里变过的文件一份。
  - 分步：先列出要导出的文件（`ex_files`），再按 R2 分片上传写 zip：每片固定 5 MiB（R2 要求除最后一片外大小相同），每步最多读 20 个对象或 5 MiB，不满一片的字节存在 DO 里（`ex_carry`）等下一步。CRC 用 workerd 自带的 `node:zlib` 的 `crc32`。实测 12 MB 的导出 14 秒。

---

## 6. 客户端引擎（`crates/core`）

### 6.1 `QuietCloudRemote`

- 实现 `SyncRemote`，只依赖已有的 `Http` trait：桌面用 `CurlHttp`，iOS 用 NSURLSession，网页用 `fetch`。
- 对象缓存：本机应用数据 `quiet-md/cloud/<user>/objects/`，存 tree 和 commit，blob 不缓存（磁盘上就有）。比较两次提交时只读不同的子树。
- 下载并发 8 路，小对象用 `/objects/batch` 打包取（`client::PARALLEL`：电脑 8 路，手机 4 路；引擎每批电脑最多 256 个文件、32 MB，手机 200 个、16 MB，网页 192 个、12 MB，内存按批封顶）。服务端每个请求是独立的 Worker 调用，R2 读写一次只能 6 个，一个请求 32 个对象约 1 秒、跟字节数关系不大，所以快靠多个请求并行（2026-12-08 staging 实测：8 路约快 7 倍）。首次下载批与批流水线：引擎拿到一批就告诉远端下一批是哪些（`SyncRemote::prefetch`），云端在自己的线程里用一份客户端副本（同一个暂停开关）先取，写当前批的同时下一批在路上，下一次 `blobs` 直接用这份回答，缺的再补取；网页没有线程，由脚本预取（下面 §12.1），这一步有预取内容时引擎不另取。
- 首次上传的 `/objects/upload` 也并行（`client::UPLOAD_PARALLEL`：电脑 8 路，手机 3 路，网页 1 路）：每个 40 个对象、约 4 MB，带 head 的最后一批（树和提交）等前面的全部存好才发；一个请求失败就不再开新的，已经在跑的跑完，整次推送报错，下次同步只传缺的；暂停时进行中的请求立刻放弃。进度在主线程上汇总（已完成的加上各个进行中请求已发出的字节），只进不退。
- 推送时一次多个文件（首次上传每批 500 个）的合并基准只做有序落盘（`Flush::Ordered`），不逐个 F_FULLFSYNC（原来每个文件两次，1000 个文件要 4–20 秒，期间空闲的连接还会被断开）；随后 `State` 的保存做一次完整落盘。万一断电丢了某个基准，用到时从云端取回（`base_blob`）。单个文件的编辑照旧完整落盘。
- **每次同步的请求**：
  - 同步一开始用 `/changes {from: 上次同步到的提交}` 问 head，顺便拿到变化、新 tree 和小文件内容；head 没动时它和 `GET head` 一样只是一个请求，动了就省掉后面所有的取对象。`changed()` 和 `blob()` 先用这次拿到的。
  - 本机刚编辑过（文件监听触发、没有待拉的推送）时用 `local::sync_edit`：直接假定 head 还在上次同步的位置，一个 `/commit` 推上去。假定错了，服务端 409 附上当前 head，引擎照常重试一轮（`/changes` 拉、合并、再 `/commit`）；什么都没推时假定没被检验过，就再问一次 head 照常同步。所以假定只省请求，不会漏掉别处的修改。
  - 推送：新对象能装进一个请求（不超过 `max_upload_objects` 个、`max_request_bytes`）就一个 `/commit`，不先问缺哪些（重复发送服务端已有的对象无害）；大的推送先 `/objects/missing`，缺的分批 `/objects/upload`，最后一批随 `/commit` 一起移动 head。
  - 推送通知 `Live::Head` 里本来就有 `commit` 和 `seq`；另一台设备收到后同步，`/changes` 已经一并回答 head，不再需要单独问。

### 6.2 引擎要补的（`remote::engine`）

- **改名检测**（已实现，`engine::follow_moves`）：一边的文件从原路径消失、同样的内容出现在唯一一个新路径，就当作改名（按内容认，不依赖元数据分片，GitHub 同步也受益）。另一边改了内容：结果只有一份，在新路径，带上改动，三方合并照常；两边改成不同名字：本机（后写者）的名字胜；一边把整个文件夹改名、另一边往旧文件夹里加文件：加的文件落进新文件夹。改名同时改了内容的，仍按「删一个、加一个」处理（不丢内容，只是多一份）。
- **冲突交给回调**：GitHub 同步继续写冲突副本；云同步写冲突记录（6.5）。
- **大文件**：分块上传和下载；部分下载写临时文件，校验完整后再换上。
- **回答丢了的提交**（2026-12-05，第四轮 E2E）：`/commit` 已经在服务端生效，客户端却收到 5xx 或连接在回答前断了，不能当成没推上去，否则下一轮把自己刚推的版本当成对方的改动，又改过同一段就是和自己冲突。两层兜底：客户端（`QuietCloud::push`）收到 5xx、网络错误，或重发的请求被 409 `head_moved` 拒、而附的 head 正是这次算出的提交，就问一次 head，等于这次提交就算推上去了；问不到时，引擎推之前把「父提交、推的文件（路径 → blob）、算出的提交」记进 `State.sending`，下一轮先看 head 是不是它、或在它之后（`SyncRemote::descends`，沿父提交往回最多 50 个），是就照推送成功更新 `State`（`tried` 每次推送开头清空：还没算出提交就失败的，比如一开始就离线，没有提交可找，不能拿上一次已落地的提交当它）；远端说不清提交的（GitHub），远端某个文件正好是这次推的 blob，也不算对方的。本设备自己的元数据分片（`.quiet/meta/<本设备 id>/`，`Options::own`）只有它自己写，两边都改过时永远取本机的，不记冲突。
- **断点续传**：上传前先问缺哪些对象，天然幂等；大文件的每一块（8 MB）本身就是一个对象，断了重来时已传的块不再上传，不需要单独的分段上传接口。每轮同步结束才落盘 `State`，中途崩溃重来不会出错。

### 6.3 同步调度和文件监听（`src/cloud/runtime`）

- **文件监听**：用 `notify` crate（macOS FSEvents、Windows ReadDirectoryChangesW、Linux inotify）。有改动就把这个文件夹标脏；停顿 1.5 秒后同步（编辑器本身在停手 0.5 秒后保存），连续改动最多攒 30 秒；连接在两次同步之间保持 55 秒，省掉每次 1–2 秒的 TLS 握手。全量扫描只在启动时、监听报溢出时，以及每小时一次兜底。
- **推送**：每个同步中的库连一条 WebSocket（`tungstenite` + rustls，约 1 MB），收到 head 变化就拉。断线按指数退避重连，最长 5 分钟；连不上时退回每 60 秒问一次 head。
- **聚焦**：窗口回到前台时，所有库马上问一次 head。
- **退出前**：等进行中的上传最多 5 秒，没传完的下次启动续传。
- **省电**：电池供电且窗口在后台时，同步间隔放宽到 5 分钟。

### 6.4 大文件库

- 本机扫描：靠文件大小和修改时间的缓存（`engine::State` 已有），没变的文件不重新算 sha。10 万个文件全量扫描约 1–2 秒，而且有监听时很少需要全量扫描。
- 首次上传：按目录分批提交，每批约 500 个文件或 200 MB。中途断了已经提交的不用重传，界面上能看到进度。
- 首次下载：先下 tree，按目录分批写盘，可以边下边用（没下完的文件显示占位）。

### 6.5 冲突记录

- 位置：本机 `quiet-md/roots/<文件夹 key>/conflicts/<路径哈希>/<时间>.json`（按文件在文件夹里的路径，改名时 `conflict::rename` 跟着走；不按文档 id，因为文件里没有 id，非文档文件也要能记）。
- 内容：`{path, theirs(base64 整个文件), theirs_device, theirs_device_id, regions: [{parent, start, len, ours, theirs, head}], time}`：`parent/start/len` 是合并结果里那几块的位置，`ours/theirs` 是两边那几块的 DocxXML 片段（文档被改动后靠 `ours` 重新找到位置）；`regions` 为空表示整个文件冲突。
- 引擎通过 `Options::record_conflict` 回调交出冲突（`engine::Found`），`conflict::from_found` 生成记录；提示条的三个按钮走 `conflict::apply(当前文件, 记录, Mine/Theirs/Both)`。
- 编辑器读取后在对应块上方显示提示条；处理完删除这条记录。
- 读到就删、不给人处理的记录：`.quiet/format.json`（合并自己会好）；`theirs_device_id` 是本设备的（自己和自己，2026-12-05 之前的版本在提交回答丢了时会生成）；本设备自己的元数据分片。本设备的 id 取 `<app data>/cloud/*/config.json` 里的 `device_id`。新的记录里对方设备取 head 那个提交的作者（id 和名字），是本设备就不记。
- 两台设备各有一条，方向相反：发现冲突的那台（先拉后推的一方）主文件留本机版本，记录里是对方的；它的提交说明带 `Quiet-Kept-Mine: <路径>` 尾注（`engine::KEPT_MINE`）。另一台拉到这条提交时，若那个文件它刚推过（`State.mine` 记着推之前的底和推上去的 sha）且被盖掉，就用「推之前的底 / 收到的 / 自己推的」三方合并，把自己被换掉的那几块记成 `reverse: true` 的记录：提示条写「这里换成了 <设备> 的修改」，按钮「知道了 / 恢复我的 / 都保留」，折叠里是自己的版本。`apply` 不变（Mine 不动文件，Theirs 换回自己的，Both 两份都留）。先后改、没有冲突时不记。

### 6.6 冲突情形全表

| 情形 | 处理 |
|---|---|
| 两边改了同一文档的不同块 | 按块自动合并 |
| 两边改了同一块，改法不同 | 先合并的一方保留自己的，对方版本进冲突记录；被换掉的一方收到反向记录（6.5）。两边都显示提示条 |
| 两边改成了一样的内容 | 视为没有冲突 |
| 一边改了，另一边删了 | 改的一方胜出，文件回来；删除记录进回收站，可以再删 |
| 两边都删了 | 删除 |
| 一边改名（或移动），另一边改内容 | 按文档 id 认出是改名，新路径加合并后的内容 |
| 两边改成了不同的名字 | 后写者胜（按 HLC），另一个名字记进版本历史 |
| 改文件夹名的同时，另一边往里加文档 | 加的文档落在改名后的文件夹里（按文件夹 id 判断） |
| 两边新建了同名文件 | 都保留，后到的加 ` (2)` |
| 同名的一个是文件、一个是文件夹 | 文件改名为 ` (2)` 加扩展名 |
| 图片、附件等二进制文件两边都改了 | 都保留，对方的加 `（<设备名>）` |
| 数据表（SQLite）两边都改了 | 按行三方合并（DATA_TABLE 设计 D16）；结构看不懂时整文件后写者胜，另一份保留 |
| 画板（`.excalidraw`）两边都改了 | 按元素合并：元素 id 加版本号，同一元素取版本高的 |
| 元数据（置顶、收藏、排序） | 按设备分片，按字段后写者胜（FORMAT 6），没有冲突 |
| 大小写不同的同名文件（不区分大小写的文件系统） | 后到的加 ` (2)` |
| 文件名在 Windows 上不合法 | 各平台一样：本机有这样的文件就留在本机不上传，云端有就不下载，都列出来提示改名（`safe_path`，状态「需要处理」）；其他文件照常同步 |
| NFC 和 NFD 不同的文件名 | 一律按 NFC 比较 |
| 设备时钟不准 | 只用 HLC，不信墙上时钟 |
| 一台设备离线很久 | 回来后照常三方合并；对方删掉的文件，本机没改就删，改过就恢复 |
| 同一个文件夹还开着 GitHub 同步 | 不允许，一个文件夹只能有一种同步，界面上给二选一 |

---

## 7. 桌面端界面（`src/cloud/ui`）

- **状态模型**（运行时和界面之间的契约）：`CloudStatus { account: Option<Account>, folders: Vec<FolderSync { key, library_id, state: Synced{at} | Syncing{done, total} | Offline | Attention(Reason) | Paused }> }`。运行时改了状态就发事件，界面只读它。
- **要做的页面和部件**：
  - 设置 › 同步；
  - 侧栏状态图标；
  - 文件夹菜单里的三项；
  - 冲突提示条；
  - 版本抽屉里的云端版本；
  - 回收站里的「云端已删除」分组；
  - 首次上传和下载的进度；
  - 各种需要处理的情况（空间满、登录过期、版本太旧、文件名不合法、文件太大），每种一句人话加一个操作按钮。
- 全部用 `crate::design` 的组件和 token，新组件加进组件库面板；中英文和另外五种语言的文案一起加。
- 三个平台的差异只在钥匙串和文件监听，界面一致。

---

## 8. CLI

```text
quiet sync login [--device]    登录（浏览器或设备码）
quiet sync logout
quiet sync status [--json]     账号、用量、每个文件夹的状态
quiet sync on <文件夹>         开始同步（首次上传，可续传）；以前同步过的（退出登录后本机同步状态还在，或标记里的库 id 和云端同名文件夹的一样）连回原来的库，不另建
quiet sync off <文件夹>        停止同步，本机文件保留
quiet sync now [<文件夹>]      立即同步一次
quiet sync list-remote         云端的库
quiet sync clone <库> <位置>   把云端的库下载到本机
quiet sync history <文档>      一个文档的云端版本
quiet sync restore <文档> <版本>
quiet sync export <位置>       导出全部云端数据
```

CLI 和应用在同一台机器上算同一台设备，共用钥匙串里的会话和本机的同步状态。同时开着时用现有的本机写锁协调。

---

## 9. 可观测性、备份、运维

- **环境**：`dev`（本地 `wrangler dev`）、`staging`（`staging.api.quiet.md`、`staging.app.quiet.md`）、`prod`。每个环境各有一套 D1、R2、DO 命名空间，由 wrangler 的环境配置管理。部署走 CI：合进 main 自动部署 staging，打 tag 才部署 prod。
- **日志**：Workers Logs，Logpush 写进 R2 的 `logs/`，保留 30 天。日志里只记路由、状态码、耗时、`user_id` 的哈希，不记文件名和内容。
- **指标**：Analytics Engine，记录请求数和错误率（按路由）、提交延迟、对象上传字节、CAS 冲突率、WebSocket 连接数、配额拒绝次数。
- **告警**：Cloudflare 通知（错误率、Worker 异常）加一个每分钟跑的健康检查 Cron（登录 → 建库 → 提交 → 读回 → 删除），失败就发通知给维护者。
- **客户端错误上报**：同步失败的类别和次数（不含文件名和内容），沿用现有的匿名统计渠道，设置里可以关掉。
- **备份**：
  - D1：Time Travel 30 天时间点恢复，另外每天导出一份到独立的 R2 桶，保留 35 天；
  - Library DO：SQLite 存储有 30 天时间点恢复；提交日志同时写进 R2，DO 丢了也能重建；
  - R2 对象：只增不改，删除只经 GC，GC 有 7 天宽限；另设 R2 生命周期规则，GC 删的对象先进 `trash/` 前缀，保留 7 天。
- **事故预案**：误删恢复、密钥泄露轮换、区域故障时的只读模式（服务端返回 503，客户端照常本地编辑、稍后重试）。
- **系统状态页**：app.quiet.md/status，读健康检查的结果。

---

## 10. 安全评审

做法：上线前由一个独立会话按下表逐项审查、写报告，修完再进封闭测试。

2026-12-03 的审查报告和上线前必须修的项：[cloud-security-review.md](cloud-security-review.md)。

| 面 | 措施 |
|---|---|
| 会话 token 被盗 | 存钥匙串；库里只存哈希；按设备单独作废；改密钥后可一键全部作废 |
| 越权访问（IDOR） | 每个路由先按 `user_id` 取库；R2 键带 `user_id` 前缀；所有路由有越权测试 |
| OAuth | 校验 `state`、PKCE（S256）、`nonce`、`aud`、`iss`、`exp`；回环端口只接受一次回调 |
| 网页 | CSP 不允许内联脚本；`__Host-` cookie；改动类请求校验 `Origin`；账号页的删除需要二次确认，并要求最近 10 分钟内登录过 |
| 上传 | 校验 sha；限制大小和频率；对象只当字节存，不解析、不执行 |
| 资源耗尽 | 限流、配额、单个请求体上限、DO 提交频率上限 |
| 日志隐私 | 不记内容和文件名；`user_id` 哈希化 |
| 员工访问 | 只有维护者能进 Cloudflare 账号；不看用户内容，除非处理事故并留审计记录 |
| 依赖 | Worker 依赖锁版本并做审计；桌面端只新增 `keyring`、`notify`、`tungstenite`、`rustls` |
| 密钥 | Google Web 客户端的 secret 只在 Worker secret 里；没有其他服务端密钥 |
| 传输和存储 | 全程 TLS；R2、D1 由 Cloudflare 做静态加密 |

---

## 11. 隐私政策和服务条款（app.quiet.md/privacy、/terms）

- **隐私政策**写清：
  - 收集什么：Google 账号的邮箱、名字、头像，同步的文件内容，设备名，用量；
  - 用来做什么：只用来同步和显示账号信息；
  - 存在哪：Cloudflare 的全球网络，没有加密到我们看不见的程度，这一点明说；
  - 保留多久：历史版本按第 5.2 节，删除账号后 24 小时内删除，备份 35 天内过期；
  - 第三方：Cloudflare（托管）、Google（登录）；
  - 怎么导出、怎么删除；联系方式；
  - 不卖数据，不用于训练，不放广告。
- **服务条款**写清：Beta 性质，不保证可用性；禁止的用途；我们可以因滥用暂停账号；免责和法律适用。
- 文字定稿要用户过目。

---

## 12. 网页客户端（app.quiet.md）

已实现（`feat/cloud-web-client`）。打开 app.quiet.md 就是浏览器里的桌面版界面：登录后打开和编辑云端的文件夹；没登录也能用，开的是只在这个浏览器里的文件夹（第一次是开始指南），左下角提示登录。不碰本机文件。

### 12.1 结构

```text
页面（主线程）                                   Worker（web/sync-worker.js）
  编辑器：wasm 版 quiet_md，原样                     quiet_web_sync（crates/web-sync）：
  src/cloud/web.rs：代替桌面的 runtime                 local::sync_in + 引擎，阻塞写法不变
    vfs 日志 → 改动（带代号）──── postMessage ────▶    合并/冲突记录 → 写 OPFS → 同步
    收文件、写 folders.json  ◀─── postMessage ────     改过的文件（带代号）
                                                     同步 XHR → 同源 /v1（带 cookie）
                                                     WebSocket /v1/libraries/:id/live
```

- **页面**：`web/cloud.html` + `boot.js` 设 `QUIET_CLOUD`，`src/web.rs` 走 `cloud_main`：先起 Worker、拿到全部文件再开窗口。`src/cloud/web.rs` 和 `desktop.rs` 提供同一组函数（`Cloud::*` 经 `backend::` 调用），设置 › 同步、侧栏图标、冲突提示条、版本历史都是桌面的代码。侧栏左下角的「设置」换成账号行，照 shadcn 的 NavUser（sidebar-07）：头像（Google 头像，经浏览器 fetch 取，取不到显示首字母）、名字压在邮箱上、右边上下箭头；点开的菜单挂在这一行量得的边界上（上方、左对齐、间距 4，放不下翻面），和行一样宽、至少 224，顶部重复头像 / 名字 / 邮箱，下面是 设置 / 账号 / 退出登录，再点这一行收起。没登录时整行就是「登录」一个动作（人形图标 + 登录），点了去 Google 登录；两种状态行高相同，切换时不跳。
- **库的位置**：内存 vfs 的 `/Cloud/<库名>`（重名加「 (2)」），key 就是库 id，写进 `folders.json`。只在这个浏览器里的文件夹在 `/Local/<名字>`（key `local-<名字>`），Worker 一样存进 OPFS，从不同步；没登录、这里也什么都没有时，在这里放一份开始指南（`seed_guides`，只是欢迎用的填充内容）；一登录就移除（`drop_guides`，经 Worker 删掉 OPFS 里的副本），登录后只显示账号自己的文件夹（用户 2026-12-04 定）。`top_folders::set_web_listed()` 让 wasm 也读这份列表，`follow_folder_list` 照常跟随。
- **Worker**：`crates/web-sync` 单独一个 crate（cdylib），绑定 `QuietSync`。`core.rs` 的 `Worker` 是不依赖浏览器的逻辑，有原生测试（假服务端 + 桌面同库互改）。
- **首次下载分步**：`sync` 带时间预算（约 3 秒），引擎在批与批之间问 `Options::stop`，到点就把已下的落定、返回 `more`；脚本写进 OPFS、发给页面，再排下一步（小库优先），页面的编辑可以插队。刷新后从 OPFS 读回的文件带着原来的修改时间，库链接按 `merge: true` 处理，接着下、不重复下载。进度（文件数、字节数）在 `sync` 进行中就 post 给页面：侧栏显示「云朵向下」图标，提示和设置 › 同步写「正在下载 n / 总数 · 百分比」，进度条按字节走。首次遍历目录按层用 `/v1/objects/batch` 一次取一层；服务端 batch 同时读 R2（按大小截到 16 MB）。网页的同步请求是同步 XHR，引擎一次只能发一个（单路约 1.9 MB/s），所以每一步开始前脚本先预取（2026-12-08）：`QuietSync.ahead(id, 8 MB)` 按引擎的分批规则（顺序、每批个数和字节、图片和文档分开）算出接下来整批整批要下的文件（至少一批）：笔记库一步就能取完，图片库按引擎的批（网页上 12 MB）一批一批取、写完再取下一批（一次预取 48 MB 时，图片库的第一个文件要等约 50 秒；每步只取一批时，1000 篇笔记要 21–27 秒），再拆成每个请求最多 32 个、约 4 MB；脚本用异步 `fetch` 6 路并行取 `/objects/batch`（同源走 HTTP/2，不多握手），回答交给 `take_ahead` 存进本 Worker 的 `Home::ahead`；引擎取对象时先查这里。预取的都被取走、写完以后这一步就结束（停在整批边界），下一步再预取；这一步一个文件都没写成就隔 5 秒再试，不会空转。预取失败的引擎自己再取，和以前一样。

### 12.2 和原计划的出入

- **HTTP 是 Worker 里的同步 XMLHttpRequest，不是 `fetch`。** `fetch` 只能异步；要在 Worker 里阻塞等它，得用 SharedArrayBuffer + Atomics.wait，而这要求整站跨源隔离（COOP/COEP），会挡掉 Google 头像等外部资源。同步 XHR 在 Worker 里不受「主线程弃用」的限制，所有浏览器都支持，引擎的同步写法一行不用改。超时 120 秒；状态 0 当离线。
- **页面和 Worker 各有一份内存 vfs**，靠 vfs 日志（`vfs::journal` / `take_journal` / `unjournaled`）互相镜像。页面的编辑 1.5 秒后同步（最多 30 秒），和桌面的节奏一样。

### 12.3 页面和 Worker 之间的一致性

两边同时改同一个文件会交错（页面在保存，Worker 刚下载了别的设备的版本），用「代号」解决：

- Worker 每改一个文件就给它一个新代号，连同内容发给页面；页面记下每个文件收到的代号，收到后回 `ack`。
- 页面的改动带上它当时的代号。代号是最新的，Worker 直接收下；落后了（中间 Worker 换过内容），Worker 用当时发出去的那份做底，三方合并（`merge_file`，和同步合并同一套），合并结果再发回页面；同一段两边都改了，页面的版本留下，另一边的写成冲突记录，冲突提示条照常出现。
- 删除也一样：页面删了一个 Worker 刚换过的文件，保留新内容。

### 12.4 持久化（OPFS）

- Worker 把日志里的每个改动写进 OPFS 的 `quiet/`，同样的路径（`createSyncAccessHandle`，Safari 也支持）；启动时整份读回内存，再同步。刷新不重新下载，离线也能打开上次的副本，联网后补传。
- 内存（2026-12-04）：文件夹里 32 KB 以上的文件（图片、附件、大文档）Worker 不常驻：启动时只记下 OPFS 里的 `File`（`vfs::seed_backed`，大小和修改时间照旧，同步列目录不读内容），引擎要读时 `quietRead` 用 `FileReaderSync` 当场读；写进 OPFS 后 `vfs::evict` 放掉内存里那份。页面收到的 `.assets/` 里的图片是 `lazy`（不带字节；附件、数据表等照旧带字节，页面要同步读它们的大小和内容），显示时自己从 OPFS 读（`vfs::add_lazy`，读失败先重试几次），不再后台预读全部；没显示过的图片被复制或移动时，页面只发 `{path, from}`，Worker 从自己那份拷过去。
- 同步状态、设备 id（每个浏览器一个设备）、打开了哪些库（`web/opened.json`）也在里面。请求 `navigator.storage.persist()`。设备 id 在 Worker 第一次起来时生成、立刻写进 OPFS，刷新、退出再登录都沿用（各种退出登录，包括页面自己的退出和「登录已失效」对话框的「清除」，清 OPFS 时都留着 `tmp/quiet-md/device.json`，2026-12-05）；页面在打开任何文件夹之前从 `ready` 拿到它和名字（`Chrome on macOS`，平台 `web`），写成自己的 `device.json`，所以文件夹元数据里一个浏览器只有一个设备（2026-12-05 之前页面每次刷新都是一台没名字的新设备：库同步好以后，名字和平台都空的设备按「移除已停用的设备」并进这个浏览器，元数据不丢，目录随下一次同步从云端消失）。
- **库下完标记才列出来**（2026-12-05）：Worker 只把 `.quiet/format.json` 已经到了的库（或同步过一遍的空库）列给页面（`listed`），首次下载先下 `.quiet/` 下的文件。之前页面一开始就把空文件夹当新库打开，写了一个新 id 的 `format.json`，同步时和云端的撞成一条假冲突，还把新 id 传了上去。引擎这边 `format.json` 从此自己合并、不记冲突（第一次同步取云端的；之后取云端的 id、两边较新的 format），旧版本留下的这类冲突记录读到就删。桌面的「同步到这台电脑」也是先把空文件夹加进侧栏，同一个修法覆盖。
- 没有 OPFS（个别浏览器的无痕窗口）时只在内存里，刷新要重新下载。
- 退出登录：清掉 OPFS 里的全部副本和 localStorage，云端不受影响。页面自己清（停掉 Worker、删 OPFS `quiet/`、清 localStorage），同时 POST `/auth/sign-out` 带 `Quiet-Cleared: 1`，这时站点不再回 `Clear-Site-Data`（Chrome 处理它要 13–16 秒），点下去 1–2 秒回到未登录页。没带这个头的退出（网页上的表单）照旧回 `Clear-Site-Data`。登录时浏览器若还带着旧会话的 cookie，旧会话作废，不会每登录一次多一条设备。

### 12.5 登录

- app.quiet.md 的 Worker 把 `/v1/*` 原样转给 api（service binding `API_WORKER`），请求保留 app.quiet.md 的地址和 HttpOnly 的 `__Host-quiet_session` cookie。
- api 只在请求地址的 origin 等于 `PUBLIC_WEB`（staging.app.quiet.md / app.quiet.md）时认这个 cookie：写操作和 WebSocket 的 `Origin` 必须是它（或 `Sec-Fetch-Site: same-origin`），带了别的 `Origin` 一律拒绝；会话必须是网页登录的（`kind = web`），桌面的 token 放进 cookie 不认。设备取 `Quiet-Device` 头或 `device` 参数；协议版本可以放在 `protocol` 参数（WebSocket 设不了头）。
- **app.quiet.md 就是网页客户端**（第 0.2 节的定法）：`/` 不论登没登录都是客户端的页面。登录页只在带 `error`（登录失败）或 `next`（别的页面要求登录，登录后回去）时出现，客户端没部署时也是它。客户端的文件来自 Workers Static Assets（`cloud/web/public/`，由 `web/build-cloud.sh` 生成，不进仓库），页面以外都在 `/a/` 下，不会盖住站点自己的地址（见 12.7「打开速度」）；CSP 是 `APP_SECURITY`：`script-src 'self' 'wasm-unsafe-eval'`、`connect-src 'self'`，没有内联脚本。
- 没有单独的账号页（2026-12-04）：导出、注销、最近删除、设备都在网页客户端的 设置 › 同步；`/account…`、`/settings/account` 跳到 `/?settings=sync`；`/privacy`、`/terms`、`/status` 网址不变。
- 账号页每个库有「打开」（`/?library=<id>`，只开这个）；页头有「打开 Quiet」（第一次打开全部库，之后打开上次开着的）。
- 会话过期或没登录：Worker 照样开 OPFS 里的副本，不同步；左下角变成「登录」。退出登录清掉 OPFS 后回到 `/`（没登录的状态）。

### 12.6 推送和同步时机

不监听文件。每个打开的库一条 WebSocket（`/v1/libraries/:id/live?protocol=1&device=…`，45 秒 ping；`device` 是浏览器的 id 加这个标签页的标记，请求的 `Quiet-Device` 也是，服务端不把提交回送给提交它的设备，这样同一浏览器的另一个标签页也收得到，后台标签页的 Worker 不受定时器节流）：别的设备移动了 head 就同步；断开时每 60 秒轮询，退避重连（最长 5 分钟）。另外：页面回到前台时、每小时、失败后按引擎给的 `retry_in`。

### 12.7 字体和性能

中文用浏览器的 canvas 字体回退（`CanvasFontFallback::EmojiAndCjk`），不额外下载字体。中文输入法：输入法接管的按键（keyCode 229 或 `isComposing`）不当作字母输入（Chrome 拼音的第一个字母报的是普通 `key`，否则会多打一个字母），隐藏的输入框移到光标处，候选框跟着光标走（vendor 补丁 0097）。长文档实测见下，暂不需要按需加载思源黑体子集。

2026-12-02 在 staging 上实测（M5 Pro，内置浏览器）：2000 段、25.5 万字的中文文档，打开时最长一次主线程任务 133 ms，跳到文末 99 ms，在文末连续输入时最长 53 ms（保存那一下），滚动 10 格 102 ms。

同一个库、桌面实例和浏览器同时开着：

| 方向 | 用时 |
|---|---|
| 桌面推送完成 → 浏览器收到 | 0.5 s（WebSocket） |
| 桌面应用里改文件 → 浏览器收到 | 4.0 s（含桌面的 1.5 s 静默期） |
| 浏览器里打字 → 桌面应用的文件写盘 | 3.5 s（含网页的 1.5 s 静默期） |
| 刷新页面 → 文件到齐 | 2.0 s（从 OPFS，wasm 走 304；下面「打开速度」之后是 0.4 s） |

两边同时改同一段，浏览器里出现冲突提示条；选「用另一台的」后两边一致。

#### 打开速度

`web/build-cloud.sh` + `web/hash-cloud.py` 的布局，`web/README.md` 有细节：

- **文件名带内容哈希**（`/a/boot.<hash>.js`），缓存一年（immutable），边缘节点直接给，不经过 Worker（`wrangler.jsonc` 的 `run_worker_first` 排除 `/a/*`、`/sw.js`，头在 `public/_headers`）。只有页面本身每次都问（Worker 给，`no-store`）。
- **wasm 和晚到的资源只存 brotli 11 级**（`/z/<名>.br`，Worker 原样发，`Content-Encoding: br`）。不放 `/a/`：边缘对 `/a/` 下没有的文件直接回 404，不会转给 Worker。
- **wasm 变小**：首屏用不到的资源（画板和公式字体、封面图、大应用图标、开始指南，build.rs 的 `LATE`）移出 wasm，放进 `assets-late.bin`，首帧之后再取；没登录的第一次打开要开指南，就等它到了再开窗口（和 wasm 并行下载）。
- **边下边编译**：`boot.js` 自己 fetch wasm，按真实下载量走进度条，再包成 `application/wasm` 交给 `instantiateStreaming`。
- **骨架首屏**：`boot.js` 先画窗口的样子，`src/web.rs` 画出侧栏的正式样子（不是加载中的灰行）后去掉。侧栏优先用上次的截图（`localStorage["quiet.snap"]`）：侧栏静止一秒（没有菜单、拖拽、改名，鼠标不在侧栏上）且内容变了，或距上次截图满一分钟，`snap_tick` 让下一帧截图，`boot.js` 在画这一帧的同一个任务里从 canvas 读出侧栏（GPU canvas 只在这时还留着画面），存成 WebP；行从顶部排，账号行贴底，窗口高度变了也对得上。窗口宽度放不下原侧栏宽、像素比或深浅色变了、或者没有截图时，按 src/sidebar.rs 的尺寸用 HTML 画（顶部两个按钮、文件夹标题行、账号行，位置在 1280×800 下实测对齐；文件夹名来自 `localStorage["quiet.shell"]`，src/cloud/web.rs 每次列文件夹时写）。
- **同步 Worker 提前起**：`boot.js` 一开始就起 Worker 并发 `hello`，wasm 还在下载时它已经在读 OPFS、问登录状态；`src/cloud/web.rs` 接手后先补收它这期间发的消息。
- **先开窗口，再等网络**：Worker 读完 OPFS 只要有东西就先发 `ready`（`early`，用户名取 `localStorage["quiet.user"]`），窗口直接画出本地副本，不等登录检查和同步。第一次打开某个库时（OPFS 里没有），Worker 问完登录就开窗口，发 `fetching`（库 id），每下完一个发 `fetched`；这期间文件夹位置是加载层（`crate::loading::begin_remote`，和桌面版打开大文件夹同一套动画），下完淡出、文件出现。
- **过渡动画**：骨架屏淡入（`sk-in`），侧栏行上有一道缓慢移动的光（`sk-light`），wasm 下载时顶部是进度条，下完转成流动条（`.starting`，编译和起窗口这一段）；交接时（`window.quietDrawn`）骨架侧栏立刻撤掉、不淡出（它不透明，交接前盖住 wasm 画的侧栏；两层文字交叉淡出会叠成重影），笔记区的灰行淡出 320 ms。系统开了「减少动态效果」时都不动。
- **开始指南完整才算数**：没登录的第一次打开在 `/Local` 里铺指南，铺完写 `/Local/.whole-<文件夹名>`；没有这个标记的指南文件夹（上次中途关了页面）下次删掉重铺。
- **Service Worker**（`/sw.js`）：页面和本次构建的文件都存在 Cache Storage，再次打开直接从这里出，离线也能开；页面在背后重新取，新构建的文件后台下载，下次打开生效（旧标签页关掉后新 SW 才接管，旧缓存这时才删）。
- 字体：首屏只等 Inter 四个直体和 JetBrains Mono Regular（GPUI 没有代码字体不肯排版），其余斜体、粗体等首帧后再取。ttf 由边缘 brotli 压缩，每个约 200 KB，和 woff2 差不多大，所以没改格式。

2026-12-03 在 staging 实测（M5 Pro，内置浏览器，本机代理下每条新 TLS 连接 0.5–1.5 s）：

| | 之前 | 之后 |
|---|---|---|
| 编辑器 wasm（原始） | 25.5 MB | 20.9 MB |
| 编辑器 wasm（传输） | 11.3 MB（gzip） | 5.56 MB（brotli 11） |
| 首次打开：wasm 下载完 | 约 5–7 s | 4.4 s（下载本身 3.3 s） |
| 首次打开 → 窗口画出 | 约 15 s | 4.8 s（骨架屏在 1.1 s 出现） |
| 再次打开 → 窗口画出 | 2.0 s | 0.4 s（页面 2 ms、wasm 39 ms 从 Service Worker 出） |

晚到包 2.75 MB（brotli）在窗口画出后才下载，不挡登录后的首屏。剩下的大头是 wasm 代码本身（twiggy：quiet_md 3.9 MB、gpui 2.2 MB、fdl_core 2.2 MB、naga/wgpu 约 1.3 MB、图片解码约 1.2 MB）；再往下要拆 wasm（画板、数据表、导入按需加载），wasm-bindgen 目前不支持，暂不做。

### 12.8 限制和后续

- 两个线程都不再常驻大文件和图片（见 12.4「内存」）；常驻的只剩小文件（文档正文、元数据），页面另外留着显示过的图片。
- 后台标签页的定时器会被浏览器压到约每分钟一次：页面里的改动在标签页切走或关闭时（`visibilitychange` / `pagehide`）立即保存并交给 Worker（Worker 的定时器不受影响）；后台时收到的改动等回到前台再显示。关标签页的那一刻，正在写 OPFS 或等静默期的改动可能来不及传上去，下次打开时从 OPFS 补传（已写进去的不会丢）。
- 网页版没有的桌面功能照旧（全局快捷键、打印、在访达中显示等）；数据表不可用（网页版没有 SQLite）。

---

## 13. 代码放哪

```text
cloud/                     服务端（新顶层目录，TypeScript，wrangler）
  api/                     Worker「api」：路由、鉴权中间件、DO（Library、Account，后台任务跑在 Account 的闹钟里）、Cron、给 web 的 Internal 入口
  web/                     Worker「web」：页面（登录、账号、隐私、条款、状态）、Google 回调、网页客户端的静态资源
  shared/                  对象格式、错误码、限制常量（和 Rust 侧保持一致，有对照测试）
  migrations/              D1 迁移
  test/                    vitest + Miniflare
  wrangler.jsonc           dev / staging / prod 三套环境
crates/core/src/remote/
  cloud.rs                 QuietCloudRemote、对象格式、tree 比较、分块上传
  engine.rs                加改名检测、冲突回调（现有文件）
src/cloud/                 桌面端
  auth.rs                  浏览器登录、钥匙串
  runtime.rs               调度、文件监听、WebSocket、状态模型
  ui/                      设置 › 同步、侧栏图标、冲突提示条、版本历史、进度、提示
crates/cli/src/sync.rs     CLI 命令
crates/web-sync/            网页客户端的同步 Worker（quiet_web_sync，wasm）
src/cloud/web.rs           网页客户端的页面一侧（代替 runtime）
web/cloud.html, boot.js, sync-worker.js, build-cloud.sh   网页客户端的页面、Worker 脚本和构建
tools/cloud-harness/       两设备模拟、混沌测试、大文件库生成、压测
```

`store.rs` 预计只读用到现有的「列出顶层文件夹和 key」。需要改的话先报总控排队。

---

## 14. 并行开发：8 条线

每条线有自己负责的目录和对外接口。接口在 Day 1 上午由各线一起定稿，写进 `cloud/shared/` 和 `crates/core/src/remote/cloud.rs` 的类型定义，之后各自开发。

| 线 | 负责 | 对外提供 | 依赖 |
|---|---|---|---|
| **L1 服务端 API** | `cloud/api/`：路由、DO、对象存储、配额、限流、版本索引、GC、删除、导出 | 第 3 节的 HTTP 和 WebSocket API | 对象格式（和 L3 共定） |
| **L2 账号和网页** | `cloud/web/`：Google 登录（服务端）、会话、账号页、隐私、条款、状态页、桌面登录成功页 | 会话 token；网页 | L1 的会话表 |
| **L3 客户端引擎** | `crates/core/src/remote/`：`QuietCloudRemote`、对象格式、tree 比较、改名检测、冲突回调、分块上传、续传 | `SyncRemote` 实现；冲突记录格式 | L1 的 API（开发时用 L7 的假服务端） |
| **L4 桌面同步运行时** | `src/cloud/auth.rs`、`runtime.rs`；CLI | `CloudStatus` 状态模型和事件 | L3、L2 |
| **L5 桌面界面** | `src/cloud/ui/`；组件库面板；翻译 | 界面 | L4 的状态模型（先对着假状态开发） |
| **L6 基础设施和安全** | wrangler 环境、CI 部署、日志、指标、告警、备份、状态检查、安全评审报告 | 三套环境、看板、告警 | L1 |
| **L7 测试和质检** | `tools/cloud-harness/`：Rust 里的内存假服务端、两设备模拟、冲突全表测试、断网和中途杀进程、10 万文件库、压测；桌面 harness 脚本 | 假服务端（L3、L4 开发用）；回归测试 | 对象格式、API |
| **L8 网页客户端** | `crates/web-sync`、`src/cloud/web.rs`、`web/`：Worker 里的同步 XHR 版 `Http`、OPFS、cookie 会话（第 12 节） | app.quiet.md 上的编辑器 | L3、L2；公测后开始 |

L1–L7 在批准后同时开工，L8 在公测前后开始。

---

## 15. 工期（智能体编码天数）

| 天 | 内容 | 里程碑 |
|---|---|---|
| Day 0 | 用户确认本稿；建 Google OAuth 客户端；同意在 Cloudflare 上建 staging 环境和 `staging.*.quiet.md` 的 DNS | — |
| Day 1 | 接口定稿（对象格式、API、状态模型、冲突记录）；L1 路由和 DO 骨架；L3 对象格式和 tree 比较；L7 假服务端；L6 三套环境 | — |
| Day 2–3 | L1 提交、对象、推送、配额；L2 登录和会话；L3 `QuietCloudRemote` 对假服务端和本地 `wrangler dev` 跑通；L4 登录和钥匙串、调度；L5 设置页和侧栏图标（假状态） | **Day 3：两台模拟设备经本地 `wrangler dev` 同步通过；CLI 能登录** |
| Day 4–5 | L4 文件监听和 WebSocket；L5 接上真状态；L1 版本历史、GC、删除和导出；L2 账号页；L6 部署 staging、日志和指标；L7 冲突全表和断网测试 | **Day 5：内部试用**——维护者的 Mac 和 Windows 两台电脑对着 staging 日常使用 |
| Day 6–8 | 冲突提示条、版本历史界面、大文件库和大附件、首次上传和下载进度、各种需要处理的提示；安全评审和修复；压测；隐私政策和条款初稿 | — |
| Day 9 | 修内部试用发现的问题；Beta 更新通道（单独的 `latest-beta/update-*.json`，Beta 用户收到 Beta 版，正式版用户不受影响）；Google 测试用户名单 | **Day 9：封闭测试版**——100 位以内的测试用户 |
| Day 10–12 | 根据封闭测试修问题；告警阈值调好；状态页；条款定稿；提交 Google 品牌验证；部署 prod | — |
| Day 13–14 | Google 验证通过后切正式；开放注册 | **Day 13–14：公开测试**（取决于 Google 品牌验证的时间，这一步不在我们手里，可能要几天到几周） |
| Day 13–17 | L8 网页客户端 | 公测后上线 app.quiet.md 网页编辑 |

---

## 16. 费用估算

按 Cloudflare 的公开价格估算，上线前再核对一次。

**假设每个活跃用户**：

- 云端 250 MB，含历史版本；
- 每天约 50 次提交，每次写约 4 个对象（blob 加路径上的 tree 和 commit）；
- 有推送，不轮询；每天约 300 次 API 请求；
- WebSocket 大部分时间在休眠。

| 项 | 单价 | 100 人 | 1,000 人 | 10,000 人 |
|---|---|---|---|---|
| Workers 付费计划 | $5/月，含 1000 万请求 | $5 | $5 | $5 |
| Workers 请求（≈1 万/人/月） | $0.30/百万 | 含在内 | 含在内 | ≈$27 |
| R2 存储 | $0.015/GB·月，前 10 GB 免费 | ≈$0.2 | ≈$4 | ≈$37 |
| R2 写（A 类，≈6000/人/月） | $4.50/百万，前 100 万免费 | 含在内 | ≈$23 | ≈$270 |
| R2 读（B 类） | $0.36/百万，前 1000 万免费 | 含在内 | 含在内 | ≈$18 |
| Durable Objects（请求、休眠的 WebSocket、存储） | 按量 | ≈$0 | ≈$2 | ≈$20 |
| D1 | 付费计划额度内 | $0 | $0 | ≈$5 |
| Analytics Engine、Logpush（后台任务用 DO 闹钟，不用 Queues） | 按量 | ≈$0 | ≈$1 | ≈$10 |
| 出口流量 | 不收费 | $0 | $0 | $0 |
| **合计（约）** | | **≈$5/月** | **≈$35/月** | **≈$390/月** |

- **一次性**：首次上传每人约 2000 个对象，1 万人约 $90。
- **最大头是 R2 写**。可以把一次提交里的小对象打成一个包写入，读的时候按偏移取，写次数能降到约五分之一；等真的有量再做。

---

## 17. 扩展点一览（这次不做）

| 以后要做 | 现在留的口子 |
|---|---|
| 端到端加密、同步密码 | commit 和库的 `enc` 字段；对象只当字节存，服务端从不解析内容 |
| 付费、订阅 | `users.plan`、`quota_bytes`；配额检查集中在 Account DO |
| 更多登录方式 | `identities` 表 |
| 设备管理 | `sessions` 表已记录设备名、平台、最后活跃时间 |
| 中国大陆 | `region` 字段；整套服务按区域部署，账号按区域路由 |
| 移动端 | `Http` 已有 NSURLSession 实现；同步运行时的状态模型和桌面共用 |
| 共享和协作 | 库归属一个账号；以后加 `library_members` 表 |
