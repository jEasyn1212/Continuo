# M1 接口交接说明（A0）

> A0 的产出：第一批 A1、A2、A3、A5 并行开工、A4 随后、A6 接线所需的全部接口。读这份说明加 [plan-m1.md](plan-m1.md) 就能开工。
> 代码真源在 `crates/continuo-core/src/v2/`，本文是它的导读；两者不一致时以代码签名为准，并告诉集成人修文档。
> 缩写沿用计划：`K` = `crates/continuo-core/src`，`V` = `K/v2`，`C` = `crates/continuo-cli/src`。

## 1. 所有包都要守的规矩

**只改自己的目录和自己的测试文件。** 下表之外的文件一律不动；要改，就找集成人（A0 之后是 A6，第二批起是 D1），由他串行处理。

| 不归任何并行包的文件 | 谁改 |
|---|---|
| `K/lib.rs`、`V/mod.rs`、`V/contract/**`、`V/layout/mod.rs`、`V/adapter/mod.rs`、`V/adapter/transforms/mod.rs`、`V/adapter/first_party/mod.rs`、`V/git/mod.rs` | 集成人 |
| `V/service/**`（含注册表 `handlers.rs`） | A6（第一批），之后 D1 |
| 根 `Cargo.toml`、各 crate 的 `Cargo.toml`、`Cargo.lock`、`THIRD_PARTY_NOTICES.md` | 集成人 |
| `fixtures/format-v1/**` | 只读；测试先复制到临时目录再改 |
| 0.7 旧模块（`native.rs`、`mcp/install.rs`、`sync/control.rs`、`api.rs` 等） | 不改、不调用。复用只能复制提取，在提取处注明 `extracted from K/<file> @ fb30d4a` |

- **桩怎么替换**：每个桩函数的签名就是契约。只替换函数体，签名、公开类型、公开字段不变。私有字段、私有函数、自己目录下新增的私有子模块随便加（例如 `V/writer/journal.rs`，在 `V/writer/mod.rs` 里 `mod journal;`——`writer/mod.rs` 归 A3，可以改）。
- **签名不够用**：先在自己目录内用私有辅助解决；真要改公开签名或契约类型，发给集成人，不要自己改 `contract/`。
- **依赖**：不加新依赖。现有可用：`serde`、`serde_json`、`serde_yaml`、`toml`、`toml_edit`、`sha2`、`base64`、`uuid`、`fs2`、`tempfile`、`libc`（unix）、`url`。确实需要新库，找集成人核许可、登记 `THIRD_PARTY_NOTICES.md`。
- **错误**：一律用 `contract::Code`（第 3 节），`Code::X.err("消息")`。消息和 `details` 里不放密钥值、原生文件原文、带凭据的地址。桩和未接线分支只返回 `contract::not_implemented(...)`，返回前不碰文件、Git、网络。
- **测试**：只用临时目录、临时 HOME、临时 bare 仓。不读写真实 agent 目录、`~/.continuo`、`CONTINUO_DATA_DIR`、真实私有仓。Git 子进程带 `GIT_ASKPASS`、`GIT_TERMINAL_PROMPT=0`、`-c core.autocrlf=false`、禁 hooks。测试文件见各包「测试放哪」，集成测试放 `crates/continuo-core/tests/v2_<包>.rs`，不和别人共用文件。
- **本机状态目录分开写**（`contract::LocalPaths`，根是 `~/.config/continuo/`）：

| 路径 | 方法 | 归属 |
|---|---|---|
| `local.toml` | `local_toml()` | A6 |
| `staging/` | `staging()` | A5 |
| `state/writer/` | `writer_state()` | A3 |
| `state/git/` | `git_state()` | A5 |
| `state/import/` | `import_state()` | A4（需要时） |
| `state/transaction.lock` | `lock_file()` | `TxLock`，由服务层拿 |
| `out/`、`adapters/` | `out()`、`adapters()` | 第一批不用 |

- **事务锁**：整个本机只有一把锁 `TxLock`。服务层在每个修改操作的 `commit` 阶段拿一次，传给 `Writer` 和 `Staging` 的方法（参数 `&TxLock` 就是「持有锁」的证明）。包内代码不要自己再去拿锁，否则会自锁。

## 2. 契约速览（`V/contract/`）

| 类型 | 文件 | 谁产出 → 谁消费 |
|---|---|---|
| `ResolvedTarget`（+ `ResolvedNote` 等） | `target.rs` | A1 `layout::single::resolve` → A2 `render`、A6 |
| `ImportSet`、`ImportItem`、`SourceRef`、`Column`、`SecretHandle` | `import.rs` | A2 `import` → A4 |
| `Plan`、`FileOp`、`Degradation`、`Budget` | `plan.rs` | A2 `render` → `transforms::changeset` |
| `NodeState`、`FileChange`、`Changeset` | `plan.rs` | `transforms::changeset` → A3 `Writer::apply` |
| `Effects`、`EffectKind`、`Tier` | `effects.rs` | A2 报告 → 服务层确认关口 |
| `Receipt`、`ReceiptEntry`、`RecoveryReport`、`OwnedState` | `receipt.rs` | A3 → A6；`OwnedState` 给 B8 |
| `RepoChangeset`、`RepoFileChange`、`RepoBlob` | `repo.rs` | A1、A4 → A5 `Staging::commit` |
| `Adapter`、`AdapterInfo`、`HostEnv`、`Instance`、`Capabilities` | `adapter.rs` | A2 实现 → A4、A6 |
| `ReadOnlyView`、`ScopedView`、`MemoryView`、`Stat` | `view.rs` | 宿主建 → 适配器只读 |
| `Operation`、`Access`、`Confirm`、`catalog()`、`BATCH_ONE` | `catalog.rs` | 所有入口 |
| `Caller`、`Origin`、`Policy`、`LocalConfirmer`、`ApprovedBinding` | `caller.rs` | 入口构造 → 服务层 |
| `ConfirmationBinding`、`authorize`、`Confirmation` | `confirm.rs` | 服务层 |
| `Code`、`not_implemented` | `error.rs` | 所有人 |
| `LocalPaths`、`LegacyDirs`、`TxLock` | `paths.rs` | 服务层、A3、A5 |
| 第一批响应体 `Version`、`Describe`、`Init`、`Scan`、`ImportPreview`、`ImportCommit`、`PlanPreview`、`Apply`、`Rollback`、`SyncRun` | `api.rs` | A4、A6 |

公共小工具：`sha256_hex(bytes)`（全部摘要都用它，小写十六进制）、`digest_json(value)`（契约类型只用有序容器，JSON 编码稳定）、`is_id`、`is_sha256`。

几条贯穿所有包的语义：

- **原生路径是本机绝对路径**，只出现在 `Plan`、`Changeset`、`Receipt` 和本机状态里，永远不进数据仓。数据仓路径一律仓内相对、`/` 分隔。
- **`NodeState::sha256()`** 覆盖类型、执行位和字节：文件 `SHA256("F" ‖ 00/01 ‖ 字节)`，软链 `SHA256("L" ‖ 目标)`，目录 `SHA256("D")`。回执、回滚、漂移都用这个，不要自己另算。
- **零写入**：`FileChange::is_noop()` 是 `before == after`。同一份计划第二次物化后全是 no-op，`Writer::apply` 必须一个字节都不写（含本机状态）。
- **效果**：适配器如实报告；`Effects::tier()` 无效果 → `Auto`，有 `Unknown` → `Pause`（阻断，不能确认），其余 → `Confirm`。「先停下来问」来自手改和双改，第二批（B8、C1、C4）加。

### 2.1 数据怎么流（第一批闭环）

```mermaid
sequenceDiagram
    participant CLI as CLI / App / Web / MCP
    participant S as Service::call (A0 → A6)
    participant A1 as library + layout::single (A1)
    participant A2 as Adapter (A2)
    participant T as transforms::changeset (A0)
    participant A3 as Writer (A3)
    participant A4 as import (A4)
    participant A5 as git (A5)

    CLI->>S: import.preview {agent, root}
    S->>A2: builtin(agent) / detect / read_scope
    S->>A4: preview(ImportRequest)
    A4->>A2: import(instance, ScopedView)
    A4->>A1: put_note / put_set / layout::single::generate
    A4-->>S: ImportPreview {digest, items, changes}
    CLI->>S: import.commit {..., preview: digest}
    S->>A4: commit(request, digest) → RepoChangeset
    S->>A5: TxLock → Staging::commit(changes) → checkout(worktree)
    CLI->>S: local.plan
    S->>A1: Library::open(worktree) → resolve(layout) → ResolvedTarget
    S->>A2: render(instance, target) → Plan
    S->>T: changeset(plan, ScopedView) → Changeset + binding digest
    CLI->>S: local.apply {plan: digest}
    S->>S: prepare（重算）→ authorize（按真实效果）
    S->>A3: TxLock → recover? → apply(changeset) → Receipt
    CLI->>S: local.rollback
    S->>A3: rollback(receipt id) → Receipt
    CLI->>S: sync.run
    S->>A5: Staging::push（推送前扫全部外发历史，只快进）
```

## 3. 服务层：所有入口走同一条路

`Service::call(&Caller, method, params)` 的固定顺序，每一步失败都不产生副作用：

1. 方法在目录里，否则 `unknown_method`；
2. 调用方 `Policy` 覆盖该操作的 `write / network / admin`，否则 `permission_denied`；
3. 输入不超过 1 MiB（`input_too_large`）；**任何层级的参数名含 `confirm` 或 `approv` 一律 `invalid_params`**；按目录里的 schema 校验（字符串非空、`format: id / sha256`、枚举、整数范围、字符串数组去重，禁止多余字段）；
4. `Confirm::Always` 的操作，调用方不能确认 → `needs_local_confirmation`；
5. 注册表里没有处理函数 → `not_implemented`（`details.owner` 写明哪个包）；
6. 读操作直接执行；修改操作先 `prepare`（无副作用，算出真实计划、`ConfirmationBinding`、效果和摘要），再 `authorize`，通过后 `commit`。

**调用来源**：入口自己构造 `Caller`，参数影响不了它。

| 构造 | 来源 | 能否本机确认 |
|---|---|---|
| `Caller::app(policy, confirmer)` | App | 能（对话框，或 `ApprovedBinding` 预批准某个摘要） |
| `Caller::cli_interactive(policy, confirmer)` | 有终端的 CLI | 能（终端提示） |
| `Caller::cli_batch(policy)` | 无终端 CLI | 不能 |
| `Caller::web(policy)` | 浏览器经本机桥接 | 不能，引导去 App 或交互 CLI |
| `Caller::mcp(policy)` | MCP | 不能 |
| `Caller::background(policy)` | launchd、App 定时 | 不能 |

**权限三项**：`write` = 持久改动（库、本机状态、原生文件）；`network` = 访问 Git 远端；`admin` = 碰库以外的本机东西（原生 agent 配置的读写、设备、信任、`local.toml`）。读永远允许。`Policy::READ_ONLY` / `Policy::FULL` 是两个常用值。

**本机确认**（`contract::confirm`）：确认从不来自参数。`ConfirmationBinding::new(method, scope, before, target_version, operations)` 的摘要绑定「旧内容摘要、目标版本、展开后的操作、影响范围」，其中任何一项变了摘要就变，旧的批准得到 `confirmation_stale`。约定：

- `local.plan` 返回的 `binding` 用 `method = "local.apply"` 计算，`local.apply` 的 `prepare` 用同样的输入重算，两边才对得上；
- `before` 取计划所依据的本机现状（例如 `Changeset` 里每个 `(path, before.sha256)` 的 `digest_json`），`target_version` 取 `ResolvedTarget::digest()` 或提交号，`operations` 取 `Changeset::digest()` / `RepoChangeset::digest()`，`scope` 取落点 ID 或仓内路径；
- `needs_local_confirmation` 的 `details` 带 `binding`、`summary`、`effects`，App 拿去展示后用 `ApprovedBinding::new(binding)` 再调一次。

**错误码**（`contract::Code`，字符串稳定）：

| 码 | 含义 |
|---|---|
| `unknown_method` / `invalid_params` / `input_too_large` | 方法不存在 / 参数不合 schema 或企图夹带确认 / 超 1 MiB |
| `permission_denied` | 入口策略没开 write、network 或 admin |
| `needs_local_confirmation` / `confirmation_stale` / `confirmation_declined` | 要本机确认 / 批准的是旧摘要 / 被拒 |
| `not_implemented` | 契约里有、还没实现，保证无副作用 |
| `blocked` | 计划含阻断降级、效果判断不了、或超出本批范围（脚本、外部引用、多落点、人格组合、密钥……） |
| `plan_changed` | 预览摘要和当前输入不符，重新预览 |
| `external_change` | 磁盘字节不是任何已知状态，保留现场 |
| `journal_pending` | 有未完成的写前日志，先恢复 |
| `busy` | 本机事务锁被占 |
| `not_found` / `already_exists` | |
| `invalid_format_v1` | 数据仓不合格式 v1（沿用 `format_v1` 的码） |
| `repo_mismatch` | `repo_id` 和受信任的库不同 |
| `out_of_scope` | 路径越出声明的根、经软链跳出、不是绝对路径 |
| `too_large` | 超读取或存储上限 |
| `legacy_path_refused` | 路径是、包含或位于 0.7 数据目录 |
| `scan_rejected` | 提交前或推送前检查拦下，`details.findings` 只列路径和规则 |
| `push_rejected` | 远端已前进或竞推，什么都没强推 |
| `git_failed` / `io_error` / `internal_error` | |

**响应包裹**：`service::envelope(result)` → `{"api_version":"2","ok":true,"data":…}` 或 `{"api_version":"2","ok":false,"error":{"code","message","details"?}}`。

**0.7 目录**：`ServiceEnv::new(home, LegacyDirs::from_env(home))` 构造时不碰磁盘，拒绝落在 `~/.continuo` 或 `CONTINUO_DATA_DIR` 里（或包含它们）的配置根。`CONTINUO_DATA_DIR` 只读出来用于拒绝，从不用来选路径。处理函数拿到的任何路径（仓库、根、暂存区）先过 `ctx.env.check_path(path)`。

## 4. 各包要做什么

### A1 · 最小库读写、组合和布局展开

- **只改**：`K/format_v1/`（含 `assets.rs`、`lists.rs`；A0 只加了 `pub fn is_id` 和 `pub const GITATTRIBUTES`，请保留）、`V/library/`、`V/layout/single.rs`（可加 `V/layout/single/` 放私有子模块）。
- **测试放哪**：`crates/continuo-core/tests/v2_library.rs`；格式层改动顺带维护 `tests/format_v1.rs`。
- **要实现**（`V/library/mod.rs`、`V/layout/single.rs`）：

| 函数 | 输入 → 输出 | 约定 |
|---|---|---|
| `Library::open(root)` | 树根 → `Library` | 读 `continuo.toml`，`format` 必须是 1、`repo_id` 是 UUIDv4；不合 → `invalid_format_v1` |
| `Library::init_changeset(repo_id, common)` | → `RepoChangeset` | 三个新文件：`continuo.toml`、空的 `sets/<common>.toml`、`.gitattributes`（= `format_v1::GITATTRIBUTES`）。全部 `before: None`，`message` 以 `init:` 开头。结果必须通过 `format_v1::validate`。`repo_id` 由调用方生成 |
| `root / repo_id / common` | | 访问器 |
| `note(id)` | → 整篇 Markdown，缺 → `None` | `.md.age` → `blocked` |
| `set(id)` | → `format_v1::Set`，缺 → `None` | 数组顺序不变 |
| `put_note(id, markdown)` | → `RepoFileChange` | 字节原样；`before` = 当前文件 `sha256_hex`，新文件 `None` |
| `put_set(id, &Set)` | → `RepoFileChange` | 用 `Set::canonical_toml()` 的规范形式 |
| `validate()` | | 整树 `format_v1::validate` |
| `materialize(root, &RepoChangeset)` | 写进普通目录 | 测试和新树用；逐个核对 `before`；绝对路径、`..`、越出 `root` → `out_of_scope` |
| `layout::single::generate(layout, &TargetSpec)` | → `RepoFileChange` | `layouts/<layout>.toml`，恰好一条 `[[targets]]`；`home` 必须是 `~/…` 或 `${var:…}/…` |
| `layout::single::resolve(&Library, layout, home, vars)` | → `ResolvedTarget` | 见下 |

- **`resolve` 的第一批范围**：布局恰好一条绑定，无 `native_profiles`、无 `set`；共用组合只允许 `always`；条目都是明文 `.md`。超出的（多落点、人格、`on_demand`、`manual`、`skills`、`mcp`、加密）返回 `blocked`，缺条目或错库返回 `invalid_format_v1`。`home` 展开 `~/`、`${home}`、`${var:名}`（`vars` 是 `local.toml` 覆盖，优先于布局 `vars`），结果是绝对路径。`install` 按「落点 `install` > `skills.per_agent` > `skills.install` > `symlink`」取。`ResolvedNote.body` 是 frontmatter 之后的原样字节，`title` 取 frontmatter `title` 否则 ID，`sha256` 是整篇文件的 `sha256_hex`，`layer = Common`。`id` 就是绑定 ID。
- **验收**（计划 A1 行）：初始化共用集，写入再读取，保持顺序、引用和格式号；生成并重读单布局，展开成一个 `ResolvedTarget`；缺条目、错库、多落点拒绝。

### A2 · 首份声明式清单与标记变换

- **只改**：`V/adapter/manifest/`、`V/adapter/transforms/marked.rs`、`V/adapter/first_party/claude-code/`。
- **`first_party/claude-code/` 是数据目录，不是 Rust 模块**（目录名带连字符）。里面放 `manifest.toml`（已有 A0 占位，只含 `id / name / api` 三个外层字段）和契约样例 `samples/`。`first_party/mod.rs` 用 `include_str!` 编进来；`adapter::builtin("claude-code")` = `manifest::load(那份文本)`。
- **测试放哪**：`crates/continuo-core/tests/v2_adapter.rs`，样例读 `first_party/claude-code/samples/`。纯翻译测试用 `MemoryView`，真实文件系统行为用临时目录 + `ScopedView`。
- **要实现**：

| 函数 | 约定 |
|---|---|
| `manifest::load(text) -> DeclarativeAdapter` | 解析、校验清单（adapter API 1）。清单正文的字段由 A2 定义，写在 `manifest/` 的模块文档里。未知键、未知变换名、未声明的行为一律拒绝（`invalid_params` 或 `blocked`），不忽略 |
| `impl Adapter for DeclarativeAdapter` | 见下表 |
| `marked::extract(text, start, end)` | 取标记之间的正文，无块 → `None`；标记重复、嵌套、不成对 → `blocked` |
| `marked::splice(current, start, end, body)` | 返回新全文：有块替换、无块追加、`body: None` 连标记一起删；块外字节一个不变；`current: None` 表示文件不存在 |

| `Adapter` 方法 | 第一批 Claude Code 的约定 |
|---|---|
| `info()` | `id = "claude-code"`，`api = 1` |
| `read_scope(instance)` | 清单声明的路径，以 `instance.home` 为根展开（第一批只有 `<home>/CLAUDE.md`）。宿主只用它建 `ScopedView` |
| `detect(host, view)` | 在 `host.roots`（空则用清单默认根，相对 `host.home`）里找声明的指令文件或根目录，存在就出一个 `Instance`。不跑 `--version`，不读环境变量 |
| `capabilities(instance)` | `Instructions`：读、写、可收回 |
| `import(instance, view)` | 读 `CLAUDE.md`：`<!-- continuo:start -->` 块内归 `Managed`；块外的正文出一个 `External` 的 `Note` 候选（`load = Always`，`column = Common`，ID 由 A2 定规则且合 `is_id`）。`SourceRef.sha256` 是整个文件字节的 `sha256_hex` |
| `render(instance, target)` | 只看 `target.always`，拼成块正文（拼法确定、可复现），出一个 `FileOp::MarkedBlock { path: <home>/CLAUDE.md, start: START, end: END, body }`；填 `budget.resident_chars`。正文里出现 Claude Code 动态命令（`` !`…` ``）报 `DynamicCommand`，`@路径` 导入报 `ExternalReference`。`instance.read_only` → 出含 `Blocked` 降级的计划。完全不读文件 |
| `read_owned(instance, view, receipt)` | 对回执里 `locator == START` 的条目取当前块正文 |

- **注意**：第一批 import 不搬动块外原文（那是 C5 接管做的事），所以「导入 → 应用」后文件里是「原文 + 新受管块」，A6 第 3 步检查的就是这个新块。认旧工具的标记块（my-hub、my-skills）也归 C5。
- **验收**（计划 A2 行）：虚构根的指令导入再渲染，块外字节不变；仅宿主读白名单，未知行为拒绝；变换只出计划。至少测往返、未知内容不变、重复渲染同一计划、越界路径拒绝（经 `transforms::changeset`）、清单未知键拒绝。

### A3 · 统一事务写入器

- **只改**：`V/writer/`。**测试放哪**：`crates/continuo-core/tests/v2_writer.rs`。
- **输入**：`Changeset`（`V/adapter/transforms/mod.rs` 已经把 `Plan` 物化成逐节点的 `before → after`）。写入器只认字节，不认 `MarkedBlock` 之类的意图。
- **要实现**（`V/writer/mod.rs`，`Writer::new(&LocalPaths)` 和 `dir()` 已写好，不碰磁盘）：

| 方法 | 约定 |
|---|---|
| `apply(&TxLock, &Changeset) -> Receipt` | 有未完成日志 → `journal_pending`。逐节点复核当前 `NodeState == before`，任何一个不符 → `external_change`，一个字节都不写。然后：备份 `before` → 写前日志落盘（含前后字节、fsync）→ 逐节点同目录临时文件、fsync、rename、目录 fsync、回读核对 `sha256` → 回执落盘 → 删日志。执行位、软链、目录、删除都按 `NodeState` 处理；不顺着父目录的软链写，拒绝硬链和特殊文件（`out_of_scope`） |
| 零写入 | `changes.is_noop()` 时不建日志、不备份、不存回执、不建目录，返回 `writes: 0`、每条 `written: false` 的回执（`id` 是新 UUID 但不保存） |
| `rollback(&TxLock, id) -> Receipt` | 回执 `id` 里每个写过的节点当前必须等于 `after`，否则 `external_change` 且什么都不动；按备份恢复 `before`（原来不存在就删）。返回回滚自己的回执，`reverts = Some(id)`。同样走日志 |
| `recover(&TxLock) -> RecoveryReport` | 无日志 → `Recovery::None`。每个节点要么等于 `before` 要么等于 `after`，否则 `Blocked { paths }`、日志保留、什么都不动。全部是 `after` → 补写回执，`Completed`；否则把已是 `after` 的退回 `before`，`RolledBack` |
| `receipt(id)` / `receipts()` | 读已存回执；`receipts()` 从旧到新 |

- 状态只写在 `LocalPaths::writer_state()` 下，目录 0700、文件 0600；序列化格式归 A3。保留期（50 次、30 天）第二批 C4 再加，第一批全留。
- 从 `native.rs`（日志顺序、`write_change`、恢复）和 `mcp/install.rs`（临时文件、fsync、rename、拒绝软链和硬链、回读）复制提取，不调用、不修改它们。
- 故障注入：在 `writer/` 里自己加测试用钩子（例如 `#[doc(hidden)] pub fn with_fault(...)`），覆盖每一步。
- **验收**（计划 A3 行）：每一步故障注入；第三种字节保留现场；二次零写。

### A5 · 单端 Git 与发布检查

- **只改**：`V/git/control/`、`V/git/scan/`、`V/git/publish/`。**测试放哪**：`crates/continuo-core/tests/v2_git.rs`。
- **要实现**：

| 位置 | 函数 | 约定 |
|---|---|---|
| `control` | `Git::run(repo, args, stdin) -> stdout` | 每次都带 `GIT_TERMINAL_PROMPT=0`、`GIT_ASKPASS`、`-c core.autocrlf=false`、hooks 指向空目录；限时、限输出、进程组清理（从 `sync/control.rs` 复制提取）。失败 → `git_failed`，诊断不回显凭据 |
| `scan` | `precommit(&RepoChangeset, base)` | 提交前查确认过的精确字节：假密钥值（模式规则由 A5 定，如私钥头、常见令牌前缀、`Bearer` 后的长串）、绝对本机路径、非白名单路径、未审二进制。发现 → `scan_rejected`，`details.findings` 是 `Finding { path, rule, commit }` 列表，不带命中的字节 |
| `scan` | `outgoing(git, repo, remote, head)` | 推送前查 `remote..head` 的全部提交，规则同上；「先污染再删」的历史也要拦下 |
| `publish` | `Staging::new(&LocalPaths, Git)` | 已写好，不碰磁盘 |
| `publish` | `init(&TxLock)` | 在 `staging/` 建库，分支 `main`，固定配置，无 hooks |
| `publish` | `head()` | `main` 当前提交，首提交前 `None` |
| `publish` | `commit(&TxLock, &RepoChangeset) -> oid` | 逐个核对 `before` 等于 `main` 树里的现值；跑 `precommit`；用隔离索引（`GIT_INDEX_FILE` 放 `git_state()` 下）只暂存这些字节（`hash-object -w --stdin` + `update-index --cacheinfo`），模式只有 `100644` / `100755`；`commit-tree` 后用带旧值的 `update-ref` 推进 `main`。绝不 `git add -A`。作者身份固定写进环境变量，不依赖全局配置（临时 HOME 没有 `user.name`） |
| `publish` | `checkout(&TxLock, worktree, oid)` | 把活跃工作树置为该提交的分离检出（不存在就建）。工作树根下的 `.git` 允许，其余目录不得出现 Git 元数据 |
| `publish` | `set_remote(&TxLock, url)` | 地址不得带凭据 |
| `publish` | `push(&TxLock) -> Pushed` | 先 `outgoing`，再只快进推 `main`；远端已前进或竞推 → `push_rejected`，绝不 `--force`。成功后把可信远端提交记在 `git_state()` |

- 白名单和整树规则可直接用 `format_v1::validate(root, None)`（只读），固定属性用 `format_v1::GITATTRIBUTES`。不要改 `format_v1/`（归 A1）。
- 隔离引用 `refs/continuo/quarantine/`、拉取、合并归 C1，第一批只拒绝。
- **验收**（计划 A5 行）：生成固定 Git 属性，跨换行配置复验索引；隔离索引只暂存确认过的白名单字节；假值、绝对路径、软链、未审附件和未知路径提交前拒绝；先污染再删的本地历史推送前仍拦下；普通快进推临时 bare 仓，竞推失败停。

### A4 · 只读导入与审核（A1、A2 通过后开工）

- **只改**：`V/import/`。**测试放哪**：`crates/continuo-core/tests/v2_import.rs`。
- **要实现**：`import::preview(&ImportRequest) -> api::ImportPreview`，`import::commit(&ImportRequest, expected) -> RepoChangeset`。`ImportRequest` 由服务层填：`library`、`adapter`、`instance`、`view`（按 `read_scope` 建的 `ScopedView`）、`home`（用户主目录，用来把根写成 `~/…`）、`layout`（库里还没有布局时新建的布局 ID）、`select`。
- **约定**：
  - 调 `adapter.import`，`External` 的 `Note` 进预览；`Managed`、`OtherTool` 和 `skipped` 原样列出不导入。带 `secrets` 的条目、技能、MCP 第一批 → 放进 `Attention` 栏不导入，或整体 `blocked`。
  - 每条笔记变成 `notes/<id>.md`（字节原样），追加到共用组合 `always`（保持原顺序、不重复）。库里没有布局时用 `layout::single::generate(request.layout, TargetSpec { id: <agent>, agent, home: "~/…" })`；根不在 `home` 下 → `blocked`。
  - 同 ID 已存在：内容相同就跳过，不同就进 `Attention` 不导入，不靠名字合并。
  - `ImportPreview.digest` 覆盖所有来源文件的 `sha256`、选择范围和整个 `RepoChangeset`（其中已含库文件的 `before`）。`commit` 重算，和 `expected` 不同 → `plan_changed`。
  - `RepoChangeset.message` 形如 `import: claude-code (1 note)`。
  - 只交付变更集，原生文件零写（测试里对原生根做前后快照）。
- **验收**（计划 A4 行）：扫描勾选的根，预览来源、目标与内容摘要；确认后只交付真源变更集，原生文件零写；预览后改字节必须重来。

### A6 · 串起本机服务与 CLI（A1–A5 之后单人）

- **只改**：`V/service/`（注册表 `handlers.rs` 和新增的同级文件）、`C/bin/continuo-v2.rs`（`src/bin/` 下自动识别为二进制，不用改 `Cargo.toml`；要用 `C/v2/` 就 `#[path = "../v2/mod.rs"] mod v2;`）、`C/v2/`、`crates/continuo-cli/tests/v2_smoke.rs`。A6 同时是第一批的集成人，可串行改契约，改了同步本文。
- **要实现**：`contract::catalog::BATCH_ONE` 里除 `system.*`（A0 已注册）外的 8 个操作。参数看目录 schema，响应用 `contract::api` 里对应的类型。

| 操作 | 种类 | 做法 |
|---|---|---|
| `repo.init` | 修改 | `check_path(repo)`；`TxLock`；`Staging::init`；新 UUIDv4；`Library::init_changeset` → `Staging::commit` → `checkout(repo)`；有 `remote` 就 `set_remote`；写 `local.toml`（`repo`、`device`、`layout`、`key` 等，格式见格式 v1 第 4 节）。返回 `api::Init` |
| `local.scan` | 读 | 对 `adapter::builtin_ids()` 逐个 `detect(HostEnv, ScopedView)`。返回 `api::Scan` |
| `import.preview` | 读 | 从 `local.toml` 找活跃工作树，`Library::open`；`builtin(agent)`；按 `root` 找 `Instance`；按 `read_scope` 建 `ScopedView`；`import::preview` |
| `import.commit` | 修改 | `prepare`：`import::commit(request, preview)` 得变更集，绑定 `scope = 仓内路径`、`before = staging head`、`target_version = preview`、`operations = RepoChangeset::digest()`。`commit`：`TxLock` → `Staging::commit` → `checkout`。返回 `api::ImportCommit` |
| `local.plan` | 读 | `Library::open` → `layout::single::resolve` → `builtin(agent).render` → `transforms::changeset(plan, ScopedView)` → 按第 3 节约定算 `binding`（`method = "local.apply"`）。返回 `api::PlanPreview`（含文本 diff） |
| `local.apply` | 修改 | `prepare` 与 `local.plan` 同算法，参数 `plan` 给了却不等于 `binding` → `plan_changed`；`commit`：`TxLock` → 有日志先 `recover` → `Writer::apply`。返回 `api::Apply` |
| `local.rollback` | 修改 | 取参数 `receipt`，或该落点最近一份 `writes > 0` 的回执；`commit`：`TxLock` → `Writer::rollback`。返回 `api::Rollback` |
| `sync.run` | 修改 | `TxLock` → `Staging::push`。返回 `api::SyncRun` |

- **第一批的临时规则**：计划要求第一批遇到脚本、外部引用、未知效果直接阻断，所以 A6 在 `prepare` 里把非空 `Effects` 一律转成 `blocked`（C4 接入分级后撤掉这条）。确认关口本身在 A0 已测。
- **CLI**：`continuo-v2 init / scan / import [--preview] / plan / apply / rollback / sync`，全部经 `Service::call`；标准输入是终端用 `Caller::cli_interactive`（终端提示确认），否则 `Caller::cli_batch`；输出 `envelope` JSON；任何错误非零退出；协议和日志不出现密钥原文。
- **必须守**：读处理函数不写任何东西（A0 的测试会用样例参数调用所有读处理函数并比对临时 HOME 快照）；修改一律 `Handler::Mutate`，`prepare` 无副作用（`Confirm::Always` 的操作 A0 测试也会跑它们的 `prepare`）；每个 `commit` 只拿一次 `TxLock`。
- **验收**：计划「A6 通过脚本的断言顺序」五步。

## 5. 第一批之后

- 目录里每个操作的 `owner` 就是将来实现它的包（`B1 / B2 / B3 / B8 / C1–C5 / M2 / M3`）。处理函数统一由集成人注册到 `V/service/handlers.rs`；没注册之前调用得到 `not_implemented`，`system.describe` 里 `implemented: false`。
- 第二批新增模块（`adapter/host/`、`adapter/planner/`、`compose/`、`drift/`、`vendor/`、`secrets/`、`effects/`、`effective/`、`sync/`、`takeover/`、`git/{incoming,history,conflict}/`、`first_party/{codex,hermes}/`）的 `mod` 声明和 `include_str!` 登记都由集成人加。
- `Confirm::Always` 的八个操作（`secret.set`、`secret.grant`、`device.approve`、`device.confirm_recipient`、`recovery.create`、`merge_driver.register`、`adapter.install`、`adapter.trust`）在服务层入口就拦掉不能确认的调用方。密钥值和恢复口令永远不作参数，由能确认的入口在本机收集。

## 6. 和计划不一样的地方

1. **`first_party/claude-code/` 做成数据目录**（清单 + 样例），由 `first_party/mod.rs` 编进来。Rust 模块名不能带连字符，这样 A2 也不用碰 `mod.rs`。
2. **A0 动了一点 `format_v1/`**：加了 `pub fn is_id` 和 `pub const GITATTRIBUTES`（原来是函数里的局部常量，行为不变）。A1 和 A5 都要用它们，提前放出来，A5 就不必改 A1 的目录。
3. **`Plan → Changeset` 的物化由 A0 做**（`V/adapter/transforms/mod.rs`）。计划没指定谁把 `MarkedBlock` 变成字节；放在 A0 后，A2 只写 `marked.rs`，A3 只认字节，两包不互相依赖。
4. **目录是 49 个操作**：终稿约 45 个，加了 `system.describe`、`system.version`、`repo.init`、`repo.join`（CLI 的 `init / join`）和计划接口表里的 `library.encrypt`。
5. **工作区清单没改**：第一批不需要新依赖，`src/bin/continuo-v2.rs` 会被 Cargo 自动识别。
6. **A0 退出项 ⑧ 只做到接口层**：密钥只以 `SecretHandle` 出现、参数里不能带密钥值和确认、`secret.set` 必须本机确认；「换地址后未重批不流向新地址」的实际校验是 C3。
7. **A4 的签名改成 `ImportRequest` 结构**：生成首个布局需要用户主目录和布局 ID，原计划的接口没有。

**并行边界里发现的冲突和处理**：A1、A5 都要格式层的 ID 规则和属性模板（见 2）；A2、A3 都会去做意图到字节（见 3）；A3、A5、A6 都要锁（统一成服务层拿一把 `TxLock`，下游只收 `&TxLock`）；本机状态目录按包拆开；测试文件按包拆开。其余边界照计划可以并行。

**剩余风险**：契约在实现时仍可能要改（例如零写入回执是否保存、`ResolvedMcp` 字段），按规矩走集成人；`ScopedView` 先解析再打开，读取有极短的竞态窗口，写入器会在锁内复核；0.7 目录检查是纯字面比较，指向 `~/.continuo` 的软链别名拦不住；App 是否只在真用户点击后构造 `Caller::app`，要在 D1 接入时审；参数名过滤是规则匹配，以后的参数名不能含 `confirm` / `approv`。
