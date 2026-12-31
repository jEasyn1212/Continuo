# M1 接口交接说明（A0）

> A0 的产出：第一批 A1、A2、A3、A5 并行开工、A4 随后、A6 接线所需的全部接口。读这份说明加 [plan-m1.md](plan-m1.md) 就能开工。
> 代码真源在 `crates/continuo-core/src/v2/`，本文是它的导读；两者不一致时以代码签名为准，并告诉集成人修文档。
> 缩写沿用计划：`K` = `crates/continuo-core/src`，`V` = `K/v2`，`C` = `crates/continuo-cli/src`。
> 修订记录：570b7a6 是 A0 初版；a3acd9f 按 Codex 交叉审查（19 项明细 + 9 项偏差结论）和 A1、A2、A3、A5 的反馈修订，第一批据此 rebase；集成分支 `jEasyn1212/m1-batch1` 合入 A1、A2、A3、A5 时又补了几处，见 0.11；A4 合入后 A6 在同一分支接线并跑通闭环，见 0.12。

## 0. 本轮接口变更（570b7a6 → 本版）

逐条列出改了的类型、函数和签名。A1、A2、A3、A5 按这一节 rebase；没列出的公共接口没有变。

### 0.1 读取范围（`V/contract/view.rs`，审查第 1、10 项）

| 变更 | 旧 | 新 |
|---|---|---|
| 新类型 | — | `PathScope { root, files, trees, exclude }`：根是绝对路径；`files` 是根下准许读的单个文件，`trees` 是准许读的子树（`""` = 整个根），`exclude` 优先。构造器 `PathScope::new(root).file(rel).tree(rel).exclude(rel)`；方法 `validate()`、`relative(path)`、`allows(path)`（可读、可列）、`reaches(path)`（根本身和通往准许条目的目录，只能 `stat`）；自由函数 `view::allowed(&[PathScope], path)` |
| 新类型 | — | `FieldRule { path, format, portable, secret }`：结构化原生文件的字段白名单，由适配器在 `InstanceScope.fields` 里声明，宿主过滤（实现归 B3，第一批调用得 `not_implemented`） |
| 构造 | `ScopedView::new(roots: &[PathBuf])` | `ScopedView::new(scopes: &[PathScope])` |
| 访问器 | `roots()` | `scopes()`；新增 `with_fields(&[FieldRule])`；`with_limit(bytes)` 不变；新增常量 `DEFAULT_LIMIT`（8 MiB）、`MAX_ENTRIES`（10 000）、`MAX_LINKS`（8） |
| 语义 | 先 canonicalize 再打开 | 构造时打开并固定每个根的目录句柄；逐段 `openat(O_NOFOLLOW)` 读、`stat`、列目录。链接只有在**目标也被某个 scope 准许**时才跟随（最多 8 跳），跨根必须是调用方显式给出的第二个 scope。`stat` 报告链接本身。非 Unix 平台一律 `blocked` |
| 凭据筛查 | 无 | `read` 读到疑似凭据（`redact` 规则）→ `blocked`，`details` 只有 `{rule}`，不带命中的字节。`MemoryView` 同样筛查 |
| `Stat` | `{kind, len, executable, link}` | 新增 `mode: u32`（`st_mode & 0o7777`） |
| `MemoryView` | `file / executable / dir / symlink` | `file` 记为 0644、`executable` 记为 0755；新增 `file_mode(path, bytes, mode)` |

### 0.2 路径与锁（`V/contract/paths.rs`，审查第 2、13 项）

| 变更 | 旧 | 新 |
|---|---|---|
| 新类型 | — | `PathGuard`：`new(home, LegacyDirs) -> Result<Self>`（零 I/O，`home` 必须绝对且规范）、`home()`、`legacy()`、`refuse(path)`（字面）、`verify(path)`（只读 I/O）、`create_dir_all(path)`（逐级建 0700，遇链接或非目录拒绝） |
| 拿锁 | `TxLock::acquire(&LocalPaths)` | `TxLock::acquire(&PathGuard, &LocalPaths)`；新增 `guard()`、`paths()` |
| 锁语义 | 先建目录、改权限，再开文件 | 先 `verify`；目录只在新建或权限不符时设 0700；锁文件 `O_NOFOLLOW`、0600，是链接 → `out_of_scope` |
| 旧目录 | 相对 `CONTINUO_DATA_DIR` 被丢掉 | `LegacyDirs::new` / `from_env` 把相对值和 `~/` 值分别对 home 和当前目录展开；新增 `LegacyDirs::with_cwd(home, data_dir, cwd)` |
| 本机状态 | — | 新增 `LocalPaths::repo_state()` = `state/repo.toml`（初始化时的可信仓与 `repo_id`，见第 4 节 A6） |

`PathGuard::verify` 的规则：先字面拒绝；已存在的每一段若是软链，只有位于 home 或其上层、或属主是 root（macOS 的 `/var`、`/tmp`）才放过，其余一律 `out_of_scope`；任何一段按设备号和 inode 等于 0.7 目录 → `legacy_path_refused`；物理路径落在 0.7 目录里或包含它 → `legacy_path_refused`。

### 0.3 适配器（`V/contract/adapter.rs`、`target.rs`，审查第 3 项与 A2 反馈）

| 变更 | 旧 | 新 |
|---|---|---|
| trait | `read_scope(&Instance) -> Vec<PathBuf>` | **删掉**，换成 `scope(&Instance) -> Result<InstanceScope>` |
| trait | — | 新增 `detect_scope(&HostEnv) -> Result<Vec<PathScope>>`：`host.roots` 为空时用清单默认根（相对 `host.home`），宿主只按它建探测视图（A2 的 `DeclarativeAdapter::detect_roots` 并进来） |
| 新类型 | — | `InstanceScope { read: Vec<PathScope>, write: Vec<PathScope>, fields: Vec<FieldRule> }`。读、写分开；多根（Claude 的 `~/.claude.json`、Codex 共享技能根、Hermes 的排除路径）都用多个 `PathScope` 表达 |
| 能力 | `Capabilities::get(resource)` | `get(scope, resource)`；新增 `of(resource)` 列出所有作用域 |
| `read_owned` | 签名不变 | 返回的 `OwnedRegion` 见 0.4 |
| `ResolvedOnDemand` | 无路径 | 新增 `path: PathBuf`（宿主算好的落点，render 不用自己拼） |
| `ResolvedSkill` | 只有仓内 `root` 和 `sha256` | 新增 `source: PathBuf`（宿主解析的已批准副本目录）、`files: Vec<SkillFile>` |
| 新类型 | — | `SkillFile { path, sha256, executable, len }`（技能目录的内容清单，render 据此报效果，不读字节） |
| 摘要 | `ResolvedTarget::digest() -> String` | `-> Result<String>` |

### 0.4 计划、片段与回执（`plan.rs`、`receipt.rs`，审查第 4、5、6、7 项）

| 变更 | 旧 | 新 |
|---|---|---|
| `Plan.ops` | `Vec<FileOp>` | `Vec<PlanOp>`；新类型 `PlanOp { op: FileOp, sources: Vec<FragmentSource> }`，`PlanOp::new(op, sources)`，`impl From<FileOp> for PlanOp` |
| `Plan.effects` | `#[serde(default)]`，缺了算无效果 | **必填**，缺字段解码失败 |
| `FileOp::WholeFile` | `{path, content, executable}` | 新增 `private: bool`（去掉组和其他人的权限位，0600 / 0700） |
| `NodeState::File` | `{content, executable: bool}` | `{content, mode: u32}`；新增 `file_mode(content, mode)`、`mode()`、`executable()`；`file(content)` = 0644 |
| `NodeState::sha256()` | `SHA256("F" ‖ 00/01 ‖ 字节)` | `SHA256("F" ‖ mode 的 4 字节大端 ‖ 字节)`；软链 `SHA256("L" ‖ 目标原始字节)`；目录 `SHA256("D")`，不含权限（`DirMode` 也一样，§12.17） |
| `NodeState` 相等 | 派生（软链按 `PathBuf` 比较，`demo` == `demo/`） | 手写：文件比 mode 和字节，软链比**目标原始字节**；`Dir` 和任何 `DirMode` 相等，两个 `DirMode` 才比权限位 |
| 新类型 | — | `FragmentSource { kind, id, layer, sha256 }`、`Fragment { locator, sources, readers, sha256 }`、`type Ownership = BTreeMap<PathBuf, Vec<Fragment>>` |
| `FileChange` | `{path, locator, readers, before, after}` | `{path, before, after, fragments: Vec<Fragment>}`：每个物理文件仍只写一次，但可挂多条片段 |
| `Changeset` | `{changes}` | 新增 `reverts: Option<String>`（回滚计划指向被回滚的回执）；新增 `ownership_changed(&Ownership)` |
| 摘要 | `Changeset::digest() -> String` | `-> Result<String>` |
| `ReceiptEntry` | `{path, locator, readers, before, after, backup, written}` | `{path, before, after, backup, baseline, written, fragments}`；`baseline` 是写入器内部对 `after` 节点副本的引用（B8 对照手改、C4 恢复片段用） |
| `OwnedRegion` | `{path, locator, recorded, current}`（`recorded` 整文件摘要、`current` 片段正文） | `{path, locator, recorded, current, text}`：`recorded`、`current` 都是**片段摘要**（同 `Fragment.sha256` 规则），`text` 是当前片段正文（命中凭据规则时不给） |
| 导出 | `Budget` 只在 `contract::plan` | `contract` 根导出 `Budget`、`node_sha256`、`Fragment`、`FragmentSource`、`Ownership`、`PlanOp` |

`Fragment.sha256` 的规则：标记块 = `sha256_hex(marked::extract 返回的正文)`；整节点 = `NodeState::sha256()`；结构化键 = 规范 JSON 值的 `sha256_hex`（B3）。

### 0.5 物化与效果（`V/adapter/transforms/mod.rs`，审查第 4、5、6、7 项）

| 变更 | 旧 | 新 |
|---|---|---|
| 物化 | `changeset(plan, view)` | `changeset(plan, write: &[PathScope], view)`：每个操作路径必须在写范围内，否则 `out_of_scope`；路径和链接目标必须是 UTF-8，否则 `out_of_scope` |
| 合并 | 同路径重复 → `blocked` | 整节点操作（文件、目录、链接、删除、插件包）必须独占路径；片段操作（标记块、结构化键）按计划顺序折叠，同一 `locator` 出现两次 → `blocked`；每个操作留一条 `Fragment`，`readers = [plan.target]`，`sources` 取自 `PlanOp.sources` |
| 模式 | 只有执行位，其余权限由写入器自定 | 新文件 0644（可执行 0755）；已有文件保留原权限，只增减执行位；`private` 去掉组和其他人位。标记块保留原模式，新建时 0644 |
| 新函数 | — | `materialize(op, current)` 公开；`fragment_sha256(op, after) -> Result<Option<String>>`；`current_node(view, path)` 读 `Stat.mode` |
| 新函数 | — | `derive_effects(&Changeset, &Ownership) -> Effects`：宿主从最终差异补算删除（`Deletion`）、链接（`ExternalReference`）、执行位与可执行内容（`ExecutableBit`、`ExecutableContent`）、文件或目录的权限放宽、片段新增读者（`VisibilityExpansion`）、目录和文件互换（`Unknown`；登记过的技能目录和软链互换除外，§12.17） |

### 0.6 数据仓变更集（`V/contract/repo.rs`、`V/import/mod.rs`、`api.rs`，审查第 8 项）

| 变更 | 旧 | 新 |
|---|---|---|
| `RepoChangeset` | `{message, changes}` | 新增 `parent: Option<String>`：预览时 staging `main` 的提交号，首提交为 `None` |
| `RepoFileChange.before` | `Option<String>`（字节摘要） | `Option<RepoEntry>` |
| 新类型 | — | `RepoEntry { sha256, executable }`，`RepoEntry::of(bytes, executable)`；`RepoBlob::entry()` |
| 摘要 | `RepoChangeset::digest() -> String` | `-> Result<String>` |
| `ImportItem` | 无效果 | 新增必填 `effects: Effects` |
| `ImportRequest` | — | 新增 `parent: Option<&str>`，`view` 改由 `adapter.scope(instance).read` 建 |
| `api::ImportPreview` | — | 新增 `parent: Option<String>`、`effects: Effects` |
| `api::Apply.receipt` | `String` | `Option<String>`：字节和所有权都没变时 `None`（不再返回一个没存的 UUID） |
| `api::FileSummary.diff` | — | 文档约定：经 `redact` 脱敏，命中凭据规则的文件在出 diff 之前已被阻断 |

### 0.7 写入器与 Git（`V/writer/mod.rs`、`V/git/publish/mod.rs`，审查第 5、8、13 项）

| 变更 | 旧 | 新 |
|---|---|---|
| `Writer::apply` | `-> Result<Receipt>` | `-> Result<Option<Receipt>>`：字节和所有权都没变 → `None`，不建任何状态；只有所有权变了 → 存一份 `writes: 0` 的回执；按 `NodeState.mode` 精确写入和回读 |
| 回滚 | `rollback(&TxLock, id) -> Receipt` | **删掉**，换成只读的 `rollback_plan(id) -> Result<Changeset>`（`reverts = Some(id)`），由服务层授权后走同一个 `apply` |
| 新方法 | — | `Writer::ownership() -> Result<Ownership>`：每个路径取最新一份列出它的回执里的片段 |
| 锁校验 | — | 写入器和 Staging 拒绝为别的 `LocalPaths` 拿的锁（`lock.paths()` 不同 → `internal_error`） |
| `Staging::commit` | 只比对每个文件的 `before` | 必须在 `changes.parent` 上提交：`main` 已不是它 → `plan_changed`；`before` 按字节**和执行位**比对父树；`update-ref main <new> <parent>` |
| 新方法 | — | `Staging::recover(&TxLock) -> Result<()>`：服务层在每个修改操作拿锁后调用（`git_state()` 存在时） |
| 新方法 | — | `Staging::remote() -> Result<Option<String>>`：只读；`sync.run` 没有远端就不调 `push` |
| `set_remote` | 任意不带凭据的地址 | 第一批只接受本地 bare 仓（绝对路径或 `file://`），其余 `blocked`，等 C1 核实私有性 |

### 0.8 确认、脱敏与目录（`confirm.rs`、`effects.rs`、`catalog.rs`、新 `redact.rs`，审查第 10、11、12 项）

| 变更 | 旧 | 新 |
|---|---|---|
| 新模块 | — | `contract::redact`：`Suspect { start, end, rule }`、`suspects(&[u8]) -> Vec<Suspect>`、`suspect(&[u8]) -> Option<Suspect>`、`redact(&str) -> String`（命中段换成 `[redacted]`）。规则按形状匹配：PEM 私钥、`ghp_` 等 GitHub 令牌、`github_pat_`、`glpat-`、`xox?-`、`sk-`、`AIza`、`npm_`、`AKIA`、`Bearer` 长串 |
| `ConfirmationBinding::digest()` | `-> String` | `-> Result<String>` |
| `authorize` | 原样给确认方 | `summary` 和每条 `effect.detail` 先过 `redact`；`Pause` 的 `blocked` 错误不再带效果明细 |
| `digest_json` | `-> String`，编码失败 panic | `-> Result<String>`，失败返回 `invalid_params` |
| `EffectKind` | — | 新增 `RemoteChange`（新远端、远端变更、首推） |
| 目录 | `local.takeover {plan?, revert?}`（WA、`IfHighRisk`） | 拆成三个：`local.takeover_preview`（RA、`Never`）、`local.takeover {plan}`（WA、`Always`）、`local.takeover_revert {batch}`（WA、`Always`）。目录共 **51** 个操作 |
| 目录 | `device.list`、`adapter.list` 是 R；`layout.save_from_local` 是 W | 前两个改 RA，后一个改 WA |
| 目录 | — | `repo.init` 说明改为「建空库和 staging，记录可信仓；`local.toml` 在首个布局之后写；第一批远端只能是本地 bare 仓」 |

### 0.9 服务层（`V/service/`，审查第 8、10 项）

| 变更 | 旧 | 新 |
|---|---|---|
| `Handler::Mutate.commit` | `fn(&Ctx, Prepared, Option<Confirmation>)` | `fn(&Ctx, Tx, Prepared, Option<Confirmation>)` |
| 新类型 | — | `Tx { lock: TxLock, writer: RecoveryReport }`：服务层已持有的锁和恢复结果。`commit` 不得再拿锁 |
| 修改流程 | `prepare → authorize → commit`（锁由 commit 自己拿） | `prepare → authorize → 拿锁 → recover（写入器、Git，各自状态目录存在才跑）→ 再 prepare → 两次的 binding 与 effects 必须相同（有确认 → confirmation_stale，无确认 → plan_changed）→ commit(第二次的结果)` |
| `ServiceEnv` | `check_path` | 新增 `guard()`、`verify_path(path)`（物理核验）、`lock()`（`TxLock::acquire(guard, paths)`） |
| 新方法 | — | `#[doc(hidden)] Service::call_with(caller, method, params, handler)`：只给契约测试走真实修改路径，入口一律 `call` |
| 校验错误 | 回显字段名和取值 | 固定消息：`a required field is missing {field}`（schema 里的已知名）、`unknown field {allowed}`、`invalid value {field}`；含 `confirm`/`approv` 的参数名不回显 |

### 0.10 各包 rebase 要改的地方

| 包 | 要改 |
|---|---|
| A1 | `RepoFileChange.before` 填 `RepoEntry::of(bytes, executable)`；`materialize` 按 `RepoEntry` 比对；`digest()` 改 `?`；`init_changeset` 和 `put_*` 的调用方补 `parent`（`RepoChangeset` 由 A4/A6 填） |
| A2 | `read_scope` → `scope()`（`InstanceScope`）；`detect_roots` → trait 方法 `detect_scope`；`Capabilities::get(scope, resource)`；`ImportItem.effects`；`Plan.ops` 用 `PlanOp::new(op, sources)`，`sources` 取自 `target.always`；`read_owned` 按片段摘要填 `OwnedRegion{recorded, current, text}`；测试里 `ScopedView::new(&[PathScope])`、`changeset(plan, &scope.write, view)` |
| A3 | `NodeState::File{mode}` 精确写入和回读（不再统一 0600/0700）；`FileChange.fragments` 代替 `locator/readers`；回执加 `baseline`、`fragments`；`apply -> Option<Receipt>`，只改所有权时存 `writes: 0` 回执；`rollback` → `rollback_plan`；实现 `ownership()`；用 `lock.paths()` 校验、用 `lock.guard()` 核验路径，不再从环境变量读 HOME；`digest_json` 改 `?` |
| A5 | `commit` 校验 `parent` 并以它为 `update-ref` 旧值；`before` 比对 `RepoEntry`（含执行位）；实现 `recover` 和 `remote`；`set_remote` 第一批只收本地 bare 仓；拒绝别的 `LocalPaths` 的锁 |

### 0.11 集成时追加（`jEasyn1212/m1-batch1`）

合 A1、A2、A3、A5 时补的接口和语义。都在集成分支上，第一批之后的包以这里为准。

| 变更 | 旧（a3acd9f） | 新 |
|---|---|---|
| 新方法 | — | `PathGuard::verify_node(path)`：给写入器要替换的原生节点用（例如 `~/.claude.json`）。父目录链按 `verify` 核验，但父目录里**可以有** 0.7 目录作同级（home 下同时有 `.claude.json` 和 `.continuo`）；叶子本身可以是软链（被替换，不被跟随）；叶子不得是 0.7 目录、不得在里面、不得包含它（`legacy_path_refused`）。`verify` 不变，仍用于目录、远端路径和工作树 |
| 写入器核验 | `lock.guard().verify(path)` | `lock.guard().verify_node(path)`；`recover` 里核验失败（父目录被换成链接等）的路径进 `Blocked { paths }`，日志保留，不报错退出 |
| 写入器权限 | 按 `after.mode` 写 | 同左，另外要改、要删的文件或目录，原来或之后带 `0o7000`（setuid、setgid、sticky）的 → `blocked`，一个字节都不写。不改的文件带着没关系。预览时就查，见 §12.16 |
| 写入器状态 | — | 回执、日志、备份、基线文件都是 0600；`apply` 先存 `after` 基线再存回执（基线存失败 → 回执不存、日志保留，`recover` 补完） |
| `rollback_plan` | 写过的节点：`before` = 记录的 `after`，`after` = 备份 | 写过的节点同左，但**生成计划时**当前字节已不是记录的 `after` → `external_change`；没写过的节点（只改了所有权）若片段和该回执之前一样就跳过，否则 `before = after =` 当前节点、`fragments` = 该回执之前的所有权，只回退所有权 |
| A1 `entry()` | — | `Library` 内部按字节和 Unix 执行位读出 `RepoEntry`（50 MB 上限），`put_*` 和 `materialize` 都按它比对 `before` |
| A2 `import` | —（`ScopedView::read` 对疑似凭据报 `blocked`，见 0.1） | 把这个 `blocked` 当跳过而不是失败：该文件跳过，`SkipReason::NotRead`、说明「looks like it contains a credential」，不带命中字节；其余照常导入 |
| `Staging::push` | 有远端就推 | 推之前也查「本地 bare 仓」，绕过 `set_remote` 直接改 git config 设的网络地址同样 `blocked` |
| `Staging::recover` | 「清理或完成」 | 只**清理**：删 `git_state()` 下的 `tree-*` 目录、`index-*` 和 `.remote-*` 文件；`remote.json`（可信远端提交）保留。`commit` 和 `push` 的 `update-ref`、记账本身是原子的，没有要「完成」的半步 |
| `Staging::checkout` / `set_remote` | — | 工作树路径、本地远端路径先过 `lock.guard().verify` |

### 0.12 A6 接线（第一批闭环）

A6 没有改契约类型；下面是服务层和 CLI 的约定，D1 接手时以此为准。

| 项 | 做法 |
|---|---|
| 服务层文件 | `V/service/{state,repo_ops,import_ops,native_ops}.rs`，注册表 `handlers.rs` 登记 `BATCH_ONE` 的 8 个操作 |
| `state/repo.toml` | `repo`（活跃工作树绝对路径）、`repo_id`、`device`，文件 0600、目录 0700；`repo.init` 在检出并校验库之后才写。之后每个操作都 `Library::open` 再比 `repo_id`，`local.toml` 的 `repo`、`device` 也必须一致，否则 `repo_mismatch` |
| `local.toml` | 只在 `import.commit` 检出后、该提交里已有 `layouts/<layout>.toml` 时写；首次建布局的导入在提交前就用候选树校验（`Staging::commit_with_local`），写前再用隔离导出的提交树校验（`Staging::validate_local`，不看活跃树里的未跟踪文件）；`key` 先写占位 `keychain:continuo`（C2 换成设备密钥）。没有可导入项时 A4 不建布局，`local.toml` 也不写。`disabled` 含当前落点 → `blocked`；不认识的落点名 → `invalid_format_v1`；`set_override`、`skills.per_target`、`merge_drivers`、`projects`、`trusted_adapters`、`auto_apply = "text"` 第一批不支持 → `blocked`（见 0.13 第 15 项） |
| 布局 | 首次导入的布局 ID 是 `default`，落点 ID 等于 agent ID（A4 生成）；`local.plan` 只认 `local.toml` 选中的布局，没有就 `not_found` |
| 路径参数 | 绝对路径或 `~/…`；含 `..` → `out_of_scope`，相对路径 → `invalid_params`；读写前一律 `check_path` + `verify_path`，原生节点再过 `verify_node` |
| 效果 | 导入：A4 的 `commit` 已把非空效果转成 `blocked`，服务层不重复。应用：`local.apply` 的 `prepare` 把补算后的非空效果转成 `blocked`（`details.effects` 只列 `kind`、`path`、`entry`），发生在确认之前，交互终端答 y 也过不去。回滚：按真实效果走 `authorize`，删掉 apply 新建的文件要本机确认 |
| `repo.init` 的远端 | 只接受已存在的本地 bare 仓（绝对路径或 `file://`）：网络地址 → `blocked`，不存在或不是 bare → `not_found`，含空白等 `set_remote` 会拒绝的形状 → `invalid_params`，都在确认之前。有远端时效果报 `RemoteChange`，非交互调用方只得到 `needs_local_confirmation`（带 `binding`）。确认后写 `state/remote.toml`（`repo_id`、`url`、远端目录的物理路径） |
| `sync.run` | 先要求 `main` 是可信库（`repo_id`）、活跃树检出在 `main`、建了布局的导入已写 `local.toml`、没有未完成的导入记录（`state/import/pending.toml`），否则 `repo_mismatch` / `blocked`。没有远端 → `remote: null, pushed: false`；有远端 → 必须是 `state/remote.toml` 批准的 URL 且仍指向同一目录，否则 `blocked`；然后 `Staging::push_exact(锁内确定的 head, 批准的 URL)`，`pushed` 取 `Pushed.updated` |
| 锁与写入器 | 服务层的 `TxLock` 和 `Writer`、`Staging` 都从 `ServiceEnv::paths()` 构造，是同一套 `LocalPaths` |
| CLI | `crates/continuo-cli/src/bin/continuo-v2.rs` + `src/v2/mod.rs`：`init / scan / import (--preview | --digest SHA) / plan / apply / rollback / sync / describe / version`。stdout 只有一行 envelope JSON（无参数也是：`usage`，退出 2；`--help` 输出文字、退出 0）；失败非零退出（用法错误 2，其余 1）。stderr 打印的也是脱敏后的 envelope：错误码和消息，`journal_pending` 再列日志 ID、未解决的路径（home 写成 `~`）和下一步；计划的 `manual_steps` 以 `note:` 行打印。stdin 是终端时用 `Caller::cli_interactive`，在终端显示脱敏摘要、效果和 binding 后问 `Confirm? [y/N]`；否则 `Caller::cli_batch`。没有任何参数或开关能代替确认 |
| 依赖 | `continuo-cli` 加了 unix 开发依赖 `libc`（core 早已直接依赖、许可已登记），只给 `v2_smoke.rs` 开伪终端、真跑一次交互确认；运行时依赖没变 |

### 0.13 第一批交叉审查修订（5223f3d → 本版）

Codex 对 `m1-batch1`（5223f3d）的交叉审查共 20 项，全部在本版处理。每项的实跑反例都写成了测试；测试文件缩写：`S` = `continuo-core/tests/v2_service.rs`（新）、`G` = `v2_git.rs`、`W` = `v2_writer.rs`、`I` = `v2_import.rs`、`C` = `v2_contract.rs`、`K` = `continuo-cli/tests/v2_smoke.rs`。

| 项 | 改法 | 测试 |
|---|---|---|
| 01 | `local.plan` / `local.apply` 先要求 `main` 是可信库、活跃树检出在 `main`（`state::reviewed_head`）；`continuo.toml`、选中布局、共用组合和它引用的每条笔记（`.md`、`.md.age`）的字节和执行位都必须等于审核过的提交（`Staging::unreviewed`），否则 `blocked` 并列出路径。A1 展开时对每条笔记做宿主凭据筛查，疑似凭据 → `blocked`，原值不交给适配器。展开后的落点必须是本机批准过的（`state/targets.toml`：建布局的导入把它读的那个根登记为批准落点），否则 `blocked`。锁内重算走同一条路 | S `unreviewed_worktree_changes_never_reach_a_native_file`、`reviewed_changes_still_need_an_approved_root_and_a_screened_note`；K 第 4 个用例 |
| 02 | `transforms::check_owned`：每个片段按路径和 locator 找本机最新有效所有权，当前块正文摘要 ≠ 记录 → `external_change`（块内手改），记录有而块没了 → `external_change`，块在而本机无记录 → `blocked`。块外字节照旧保留 | S `hand_edits_inside_a_managed_block_are_never_overwritten`、`a_managed_block_this_machine_has_no_record_of_is_not_taken_over`；K `managed_blocks_errors_and_usage_through_the_cli` |
| 03 | `transforms::fragment_effects`：按原所有权逐片段比，片段消失或摘要转空 → `Deletion`，保留的片段里最后一个在用来源被移除 → `Deletion`（带 `entry`）。只用于 apply；显式 rollback 仍只按 `derive_effects` 授权 | S `removing_the_last_reference_is_a_deletion_that_waits_for_confirmation`（普通修改 auto、无变化零写、删引用 confirm 并被首批闸门拦下） |
| 04 | 格式解析错误不再引用输入：未知字段只报 `unknown field; expected …`，`Local::check` 的消息不带值。`service::envelope` 把整个信封（键和值）过 `redact`，CLI 两条流都从脱敏后的信封打印；确认请求的效果 `path`、`entry` 也脱敏；Git 诊断尾部再过一遍凭据筛查 | S `credential_shaped_values_never_reach_an_envelope_or_a_prompt`；K `managed_blocks_errors_and_usage_through_the_cli`（两条流） |
| 05 | `scan::Host` 由宿主提供本机根（HOME、配置根、活跃树，及各自物理路径）；提交前和推送前的规则都拒绝正文里出现这些根（边界判定：前后不是路径字符，`file:///` 也算），`~/` 写法不受影响 | `rules.rs` 单测 `this_machines_own_directories_are_caught`；G `this_machines_roots_never_enter_a_commit_or_a_push`；S `this_machines_home_never_enters_a_commit_or_the_remote` |
| 06 | `scan::outgoing_with` 对每个外发提交（按树去重）导出整棵树做 `format_v1::validate`，失败 → `scan_rejected`，规则 `invalid_format_v1`，带提交号 | G `every_outgoing_commit_passes_the_format_check_not_only_the_head` |
| 07 | `Staging::push_exact(lock, head, remote)`：扫描和推送都用同一个对象 ID（refspec `<oid>:refs/heads/main`），扫描前后 `main` 必须仍是它；配置的远端 URL 在扫描前必须是调用方批准的那个、扫描后必须仍是扫描前读到的那个（并再过一次路径核验），否则 `plan_changed`，什么也不发；推送参数固定为该 URL 和该对象 ID；只给实际发出的提交记账。`sync.run` 传锁内确定的 head 和批准的 URL | G `publishing_sends_exactly_the_commit_that_was_scanned`、`a_remote_changed_while_publishing_receives_nothing`（复核 R2；测试同步点 `with_hook("push:scanned")`） |
| 08 | `state/remote.toml` 记批准的远端（`repo_id`、URL、物理路径），只在 `repo.init` 确认后写。`sync.run` 发现配置的 URL 不同、指向的目录变了（含换成链接）或没有批准记录 → `blocked`（链接本身可能先被路径核验以 `out_of_scope` 拒绝） | S `a_changed_remote_is_not_pushed_to` |
| 09 | `Host.repo_id`：提交候选树和每个外发提交的 `continuo.toml` 都必须是可信 `repo_id`，否则 `repo_mismatch`（带提交号）；导入预备、同步、计划都先核对 `main` 的 `repo_id`；`repo.init` 保存记录前比对生成值和检出值 | G `a_commit_of_another_library_is_never_published`；S `staging_that_holds_another_library_is_refused_everywhere` |
| 10 | `Staging` 的读操作先用服务的 `PathGuard`（`with_guard`）、加锁操作用锁的 guard 核验 staging 和 `state/git`；建状态目录走 `guard.create_dir_all` 并确认不是链接再 chmod；恢复只清理经核验的真实目录；推送前核验本地远端路径 | G `git_state_reached_through_a_link_is_refused_and_left_alone`（链到别处、链到 0.7 目录：拒绝，文件和权限不变） |
| 11 | 物化后任一要写的文件超过读视图上限（`ScopedView::DEFAULT_LIMIT`，含等号可读）→ `too_large`，零写入 | S `a_rendered_file_this_machine_cannot_read_back_is_never_written`（上限下连续应用和回滚、上限上一字节拒绝）；C `the_read_limit_is_inclusive` |
| 12 | `ImportRequest.layouts`：服务层从审核过的父提交读已有布局 ID；只在父树里没有选中布局时生成它。工作树里的未跟踪文件不算 | I `layouts_are_judged_by_the_parent_tree`；S `untracked_layout_files_do_not_suppress_the_first_layout` |
| 13 | 提交前查检出冲突（本地改动或未跟踪文件落在要写的路径 → `external_change`，不提交）；首份 `local.toml` 在候选树和隔离导出树上校验，不看活跃树邻接文件；检出或写本机记录失败时错误带 `{stage, commit, next}`。换知识库目录之前要先看已批准的连接会不会读到新版本的代码（§12.7），生效清单读不了就说不清，所以停在 `checkout`：提交已在 `main`，知识库目录还是旧版本，同一个请求重来就做完。**续做（复核 R1 后）**：`import.commit` 在 `main` 移动之前写 `state/import/pending.toml`（`repo_id`、审核时的 parent、预览摘要、agent、根、选择范围、要写进 `local.toml` 的布局、提交号，以及每个要写的文件的摘要和执行位），检出、批准落点、写 `local.toml` 都完成后才删。只有记录存在、且 `main` 正是它描述的提交（唯一父提交是记录的 parent，与 parent 不同的路径都是导入写的，每个写的文件字节和执行位都一致；有提交号时还要相等），才能续做；续做请求的 agent、根、选择范围和摘要必须与记录完全一致，否则 `blocked`，`details` 给出原请求（根写成 `~/…`）。没有记录而活跃树落后 `main` 或缺 `local.toml`，或记录存在但 `main` 不是它的提交，一律 `blocked`：不检出、不批准、不写 `local.toml`、不推送。布局目标不是记录里的根时也 `blocked`，不写 `local.toml`。记录存在时 `sync.run` 和 `import --preview` 一直暂停。提交失败且 `main` 未动时删除记录 | S `an_interrupted_import_is_finished_by_the_request_that_started_it`（实跑 A）、`another_root_or_digest_never_finishes_an_interrupted_import`（实跑 B）、`a_commit_no_import_made_is_never_finished_or_published`（实跑 C）、`a_recorded_import_is_matched_by_its_commit_content`、`an_untracked_neighbour_does_not_break_an_import_or_get_published`、`local_edits_in_files_an_import_writes_stop_it_before_the_commit`；K 闭环在导入前放 `.DS_Store` |
| 14 | `repo.init` 的预备阶段和 `set_remote` 共用 `check_remote_url`，含空格等形状在确认前就 `invalid_params`，不留半成品。已建半成品的续做归 C1（见 §6） | S `init_refuses_a_remote_it_could_not_set_before_anything_exists` |
| 15 | 见 0.12 `local.toml` 一行 | S `paused_unknown_and_unsupported_local_choices_stop_the_plan` |
| 16 | `rollback --receipt X --target T`：回执的所有片段读者都必须是 T，否则 `not_found`，原生和回执都不动 | S `a_named_receipt_must_belong_to_the_named_target` |
| 17 | A4 审核视图对每个读到的源记录节点类型和权限位，一并进摘要；执行位非零 → 该项加 `ExecutableBit` 效果，进「需处理」列，提交被拒 | I `an_executable_source_is_an_effect_and_a_chmod_invalidates_the_review` |
| 18 | 写到一半被杀时，macOS 可能留下长度已经加上、内容却是系统缓存里别的字节的临时文件，看内容认不出来。所以临时文件先以权限 000 建出来（`O_EXCL`，不跟软链），写内容、落盘，再改成最终权限、落盘，然后才改名：权限还是 000 的，就是没写完的，除了写它的进程谁也打不开过。恢复时，在日志记的那个目录里、名字和日志给的完全一致、是本人的普通文件、只有一个名字、权限 000、没有另外授权的 ACL、长度不超过要写的内容，才算没写完的，删掉它再继续；少一条就按内容核对（和日志里的前态或后态一样，或是旧版本留下的开头一段，后面可以跟着空字节，总长不超过原文），认不出仍然 `Blocked`，什么都不动。这条只用来删临时文件，正式文件能不能动照旧按日志判断（§12.16）；删不掉的和别的退不回去的一样记进 `stuck`。服务层对 Mutate 操作在首次 `prepare` 前就先恢复（本机还没有状态时什么也不建）；`Blocked` 和退不回去映射成 `journal_pending`，`details` 带 `journal`、`paths`（home 写成 `~`）、`moved`（写到一半时被挪走或换掉的目录，§12.17）和 `next`，CLI 打印到 stderr | W `real_process_exit_at_each_write_step_recovers_without_a_manual_step`（真实子进程在每个写入点被 `SIGKILL`，各三遍）、`a_kill_in_the_middle_of_the_content_recovers_without_a_manual_step`（内容写到一半时杀，24 遍）、`a_foreign_temporary_file_still_blocks_recovery`（像但差一条的都停住、不删）、`a_file_named_almost_like_a_temporary_one_stays`、`writer_races::an_unfinished_temporary_file_says_nothing_about_the_file_it_was_for`；S `an_unresolvable_interrupted_write_says_where_and_what_next` |
| 19 | `ScopedView` 的字段规则同时按请求路径和每一步解析后的真实路径匹配（规则路径也换算到根的真实路径），链接和目录链接到达同一结构化文件时规则相同（B3 之前一律 `not_implemented`） | C `field_rules_follow_links_to_their_target` |
| 20 | 无参数和其他用法错误一样输出一行 JSON（`usage`，退出 2），`--help` 仍是文字 | K `managed_blocks_errors_and_usage_through_the_cli` |

另按协调人对 A6 自报问题的结论：导入原文在块外重复留给 C5，但 `local.plan` 已在 `manual_steps` 里提示「原文仍在，接管前会出现重复」（CLI 同时打到 stderr）；C5 的要求写进 §6。提示只比较受管块之外的文字（`marked::splice` 去掉块和标记行后再找笔记正文），块内副本和标记行里的同名词不算（复核 R3，S `the_duplicate_hint_only_counts_text_outside_the_managed_block`）。

**和报告做法不同的地方（理由）**

- **04「错误详情用白名单」**：没有逐个错误点建白名单，改成在 `service::envelope` 对整个信封统一过凭据筛查，再让格式解析器不引用输入。理由：白名单要求每个现有和将来的错误点都照做，漏一个就回显；信封出口只有一个，所有入口（CLI、MCP、Web、App）都经过它。白名单留给 D1 审入口时按需补充。
- **13「记录可恢复的阶段」**：2afb9e3 曾只靠状态推断中断，复核（R1）证明这不足以认定是哪次审核产生的提交，现已改为持久化导入记录（见上表第 13 项）。仍然不另存「阶段」：要补哪一步（检出、批准落点、`local.toml`）照旧由实际状态决定，记录只负责证明提交来自哪次审核、该由哪条请求续做。
- **11「受限的流式比对」**：选了提前拒绝（`too_large`、零写入），不做流式比对。流式比对要改读视图和变换的接口，属于审查 17 的分块读（§6，B9 前）。
- **10「限定在已验证的目录句柄下清理」**：先按路径核验（链接、0.7 身份）再按路径清理，都在 `TxLock` 内；没改成 `openat`/`unlinkat` 句柄清理。剩余窗口要求有人在持锁期间改写 `~/.config/continuo/state`，记入 §9，句柄化清理记入 §6（C1）。

## 1. 所有包都要守的规矩

**只改自己的目录和自己的测试文件。** 下表之外的文件一律不动；要改，就找集成人（第一批是 A0 修订人，之后 A6，第二批起是 D1），由他串行处理。

| 不归任何并行包的文件 | 谁改 |
|---|---|
| `K/lib.rs`、`V/mod.rs`、`V/contract/**`、`V/layout/mod.rs`、`V/adapter/mod.rs`、`V/adapter/transforms/mod.rs`、`V/adapter/first_party/mod.rs`、`V/git/mod.rs` | 集成人 |
| `V/service/**`（含注册表 `handlers.rs`） | A6（第一批），之后 D1 |
| 根 `Cargo.toml`、各 crate 的 `Cargo.toml`、`Cargo.lock`、`THIRD_PARTY_NOTICES.md` | 集成人 |
| `crates/continuo-core/tests/v2_contract.rs` | 集成人（公共类型的结构体字面量统一由集成人一次更新） |
| `fixtures/format-v1/**` | 只读；测试先复制到临时目录再改 |
| 0.7 旧模块（`native.rs`、`mcp/install.rs`、`sync/control.rs`、`api.rs` 等） | 不改、不调用。复用只能复制提取，在提取处注明 `extracted from K/<file> @ fb30d4a` |

- **桩怎么替换**：每个桩函数的签名就是契约。只替换函数体，签名、公开类型、公开字段不变。私有字段、私有函数、自己目录下新增的私有子模块随便加。
- **签名不够用**：先在自己目录内用私有辅助解决；真要改公开签名或契约类型，发给集成人，不要自己改 `contract/`。
- **依赖**：不加新依赖。现有可用：`serde`、`serde_json`、`serde_yaml`、`toml`、`toml_edit`、`sha2`、`base64`、`uuid`、`fs2`、`tempfile`、`libc`（unix）、`url`。确实需要新库，找集成人核许可、登记 `THIRD_PARTY_NOTICES.md`。
- **错误**：一律用 `contract::Code`（第 3 节），`Code::X.err("消息")`。消息和 `details` 里不放密钥值、原生文件原文、带凭据的地址、调用方给的未审字符串（参数名、参数值）。要展示给人看的文字先过 `contract::redact::redact`。桩和未接线分支只返回 `contract::not_implemented(...)`，返回前不碰文件、Git、网络。
- **测试**：只用临时目录、临时 HOME、临时 bare 仓。不读写真实 agent 目录、`~/.continuo`、`CONTINUO_DATA_DIR`、真实私有仓。Git 子进程带 `GIT_ASKPASS`、`GIT_TERMINAL_PROMPT=0`、`-c core.autocrlf=false`、`core.hooksPath=/dev/null`。集成测试放 `crates/continuo-core/tests/v2_<包>.rs`，不和别人共用文件。
- **本机路径一律过 `PathGuard`**：读、锁、写、Git 共用同一个 `PathGuard`（服务层 `ctx.env.guard()`，下游从 `lock.guard()` 取）。字面检查 `refuse`，碰磁盘前 `verify`，建目录用 `create_dir_all`。
- **本机状态目录分开写**（`contract::LocalPaths`，根是 `~/.config/continuo/`）：

| 路径 | 方法 | 归属 |
|---|---|---|
| `local.toml` | `local_toml()` | A6（首个布局建好后才写） |
| `staging/` | `staging()` | A5（bare 仓） |
| `state/repo.toml` | `repo_state()` | A6（初始化时的可信仓和 `repo_id`） |
| `state/writer/` | `writer_state()` | A3 |
| `state/git/` | `git_state()` | A5 |
| `state/import/` | `import_state()` | A4（需要时） |
| `state/transaction.lock` | `lock_file()` | `TxLock`，由服务层拿 |
| `out/`、`adapters/` | `out()`、`adapters()` | 第一批不用 |

- **事务锁**：整个本机只有一把锁 `TxLock`。拿着它的时候不启动 agent 的程序，也不等它回答（§12.27「锁外问，锁内核对」）。服务层在每个修改操作 `authorize` 之后拿一次，先跑恢复、再重算计划，然后把锁放进 `Tx` 交给 `commit`；`commit` 再传给 `Writer` 和 `Staging`（参数 `&TxLock` 就是「持有锁」的证明，它们会核对 `lock.paths()` 是自己的那套路径）。包内代码不要自己再去拿锁，否则会自锁（`busy`）。
- **同步轮次锁**：`RoundLock`（`state/sync-round.lock`）保证同一时间只有一个操作在和远端打交道，不保护任何本机状态。`sync.run` 从头到尾持有它；换远端、加入、裁决、重建、修复、发布密钥、批准或撤销设备、确认收件人这些操作（`service::excludes_rounds`）也要先拿它，等人确认时两把锁都放开。顺序固定：先轮次锁，后 `TxLock`；拿着 `TxLock` 时不许再去拿轮次锁。被占时最多等 60 秒，超时报 `syncing`，后台调用不等。
- **等锁**：`ServiceEnv::lock()` 最多等 10 秒，超时仍是 `busy`，等待中能取消（`cancelled`）。同一进程里按先后排队；已经持锁的线程再拿会立刻 `busy`，不会等自己。`Caller::background` 不等，和以前一样让给正在进行的操作，定时的几轮不会堆起来。测试用 `with_lock_wait` 换成短上限。
- **要锁的读操作**登记成 `Handler::LockedRead`：服务层先拿锁再调用处理函数，锁在 `Ctx::lock` 里。不要用 `Handler::Read` 再自己拿锁：先读一部分、等锁、再读剩下的，会把写之前和写之后的内容拼在一起。修改操作的第一次 `prepare` 在有本机状态时也在锁内跑，`authorize` 之前放开。这两种都可能跑不止一遍（`service::asked_first`）：要用到还没问过版本的 agent 时，放开锁去问，再从头来，所以除了恢复不能有副作用。每一遍都还要问新的 agent 时，看到第五遍就停，报 `probe_failed`，不会一直转。

## 2. 契约速览（`V/contract/`）

| 类型 | 文件 | 谁产出 → 谁消费 |
|---|---|---|
| `ResolvedTarget`（+ `ResolvedNote`、`ResolvedSkill`、`SkillFile` 等） | `target.rs` | A1 `layout::single::resolve` → A2 `render`、A6 |
| `ImportSet`、`ImportItem`（含 `effects`）、`SourceRef`、`Column`、`SecretHandle` | `import.rs` | A2 `import` → A4 |
| `Plan`、`PlanOp`、`FileOp`、`Degradation`、`Budget` | `plan.rs` | A2 `render` → `transforms::changeset` |
| `NodeState`、`Fragment`、`FragmentSource`、`FileChange`、`Changeset`、`Ownership` | `plan.rs` | `transforms::changeset` → A3 `Writer::apply` |
| `Effects`、`EffectKind`、`Tier` | `effects.rs` | A2 报告 + 宿主 `derive_effects` 补算 → 服务层确认关口 |
| `Receipt`、`ReceiptEntry`、`RecoveryReport`、`OwnedState`、`OwnedRegion` | `receipt.rs` | A3 → A6；`OwnedState` 给 B8 |
| `RepoChangeset`、`RepoFileChange`、`RepoEntry`、`RepoBlob` | `repo.rs` | A1、A4 → A5 `Staging::commit` |
| `Adapter`、`AdapterInfo`、`HostEnv`、`Instance`、`InstanceScope`、`Capabilities` | `adapter.rs` | A2 实现 → A4、A6 |
| `ReadOnlyView`、`ScopedView`、`MemoryView`、`Stat`、`PathScope`、`FieldRule` | `view.rs` | 宿主建 → 适配器只读 |
| `Operation`、`Access`、`Confirm`、`catalog()`、`BATCH_ONE` | `catalog.rs` | 所有入口 |
| `Caller`、`Origin`、`Policy`、`LocalConfirmer`、`ApprovedBinding` | `caller.rs` | 入口构造 → 服务层 |
| `ConfirmationBinding`、`authorize`、`Confirmation` | `confirm.rs` | 服务层 |
| `suspects`、`suspect`、`redact` | `redact.rs` | 视图、确认、diff、错误消息 |
| `Code`、`not_implemented` | `error.rs` | 所有人 |
| `LocalPaths`、`LegacyDirs`、`PathGuard`、`TxLock` | `paths.rs` | 服务层、A3、A5 |
| 第一批响应体 `Version`、`Describe`、`Init`、`Scan`、`ImportPreview`、`ImportCommit`、`PlanPreview`、`Apply`、`Rollback`、`SyncRun` | `api.rs` | A4、A6 |

公共小工具：`sha256_hex(bytes)`（全部摘要都用它，小写十六进制）、`digest_json(value) -> Result<String>`（契约类型只用有序容器，JSON 编码稳定；路径不是 UTF-8 时返回错误，不 panic）、`is_id`、`is_sha256`、`node_sha256`。

几条贯穿所有包的语义：

- **原生路径是本机绝对路径**，只出现在 `Plan`、`Changeset`、`Receipt` 和本机状态里，永远不进数据仓。数据仓路径一律仓内相对、`/` 分隔。原生路径和链接目标必须是 UTF-8，物化时不合格就 `out_of_scope`。
- **`NodeState::sha256()`** 覆盖类型、权限位和原始字节（公式见 0.4）。回执、回滚、漂移都用这个，不要自己另算。
- **读写范围分开**：适配器只能经 `InstanceScope.read` 建的视图读；计划里的每条路径必须落在 `InstanceScope.write` 里。宿主建视图时按 `PathScope` 只放声明过的文件和子树。
- **片段**：一个物理文件一次只写一遍，但可以有多条 `Fragment`（多个标记块、多个结构化键），每条记录位置、来源条目、读者和片段摘要。只改读者、字节不变是「所有权变化」，不写原生文件，只记回执。
- **零写入**：`FileChange::is_noop()` 是 `before == after`（含 mode、链接目标原始字节）。同一份计划第二次物化后全是 no-op；`Writer::apply` 在字节和所有权都没变时返回 `None`，一个字节都不写（含本机状态）。
- **效果**：适配器必须完整报告（`Plan.effects`、`ImportItem.effects` 必填），宿主再用 `derive_effects` 从最终差异补算。`Effects::tier()` 无效果 → `Auto`，有 `Unknown` → `Pause`（阻断，不能确认），其余 → `Confirm`。按资源分级（`Effect.path`）、「先停下来问」来自手改和双改，第二批（B8、C1、C4）加。

### 2.1 数据怎么流（第一批闭环）

```mermaid
sequenceDiagram
    participant CLI as CLI / App / Web / MCP
    participant S as Service::call (A0 → A6)
    participant A1 as library + layout::single (A1)
    participant A2 as Adapter (A2)
    participant T as transforms (A0)
    participant A3 as Writer (A3)
    participant A4 as import (A4)
    participant A5 as git (A5)

    CLI->>S: import.preview {agent, root}
    S->>A2: builtin(agent) / detect_scope → detect / scope
    S->>A4: preview(ImportRequest{view: scope.read, parent: head})
    A4->>A2: import(instance, ScopedView)
    A4->>A1: put_note / put_set / layout::single::generate
    A4-->>S: ImportPreview {digest, parent, items, effects, changes}
    CLI->>S: import.commit {..., preview: digest}
    S->>S: prepare → authorize → TxLock → recover → prepare again → compare
    S->>A5: commit(Tx) → Staging::commit(changes on parent) → checkout(worktree)
    CLI->>S: local.plan
    S->>A1: Library::open(worktree) → resolve(layout) → ResolvedTarget
    S->>A2: render(instance, target) → Plan
    S->>T: changeset(plan, scope.write, ScopedView) + derive_effects(changes, ownership)
    CLI->>S: local.apply {plan: digest}
    S->>S: prepare → authorize（按真实效果）→ TxLock → recover → prepare again → compare
    S->>A3: commit(Tx) → apply(changeset) → Option<Receipt>
    CLI->>S: local.rollback
    S->>A3: prepare: rollback_plan(receipt) → authorize → apply(Tx)
    CLI->>S: sync.run
    S->>A5: 五步，联网时不持 TxLock（§9「`sync.run` 的五步」）
```

## 3. 服务层：所有入口走同一条路

`Service::call(&Caller, method, params)` 的固定顺序，每一步失败都不产生副作用：

1. 方法在目录里，否则 `unknown_method`；
2. 调用方 `Policy` 覆盖该操作的 `write / network / admin`，否则 `permission_denied`；
3. 输入不超过 1 MiB（`input_too_large`）；任何层级的参数名含 `confirm` 或 `approv` 一律 `invalid_params`（辅助防线，不回显参数名）；按目录里的封闭 schema 校验（字符串非空、`format: id / sha256`、枚举、整数范围、字符串数组去重，禁止多余字段）。错误消息固定，只带 schema 里已有的字段名；
4. `Confirm::Always` 的操作，调用方不能确认 → `needs_local_confirmation`（只带 `method`）；
5. 注册表里没有处理函数 → `not_implemented`（`details.owner` 写明哪个包）；
6. 读操作直接执行，要锁的（`LockedRead`）先拿 `TxLock`；修改操作：`prepare`（无副作用，算出真实计划、`ConfirmationBinding`、补算后的效果和摘要）→ `authorize` →（`Handler::Typed` 在这里不持锁地请人输入，§12.23）→ 拿 `TxLock` → 恢复（写入器、Git）→ 再 `prepare` → 两次的 `binding` 与 `effects` 必须相同 → `commit(ctx, Tx, 第二次的结果, confirmation)`。

**拒绝参数自批的依据**是封闭 schema 加上入口自己构造的 `Caller`：请求里没有任何字段能变成确认，参数名过滤只是辅助。

**调用来源**：入口自己构造 `Caller`，参数影响不了它。

| 构造 | 来源 | 能否本机确认 |
|---|---|---|
| `Caller::app(policy, confirmer)` | App | 能（对话框，或本机点击后生成的 `ApprovedBinding`） |
| `Caller::cli_interactive(policy, confirmer)` | 有终端的 CLI | 能（终端提示） |
| `Caller::cli_batch(policy)` | 无终端 CLI | 不能 |
| `Caller::web(policy)` | 浏览器经本机桥接 | 不能，引导去 App 或交互 CLI |
| `Caller::mcp(policy)` | MCP | 不能 |
| `Caller::background(policy)` | launchd、App 定时 | 不能 |

**权限三项**：`write` = 持久改动（库、本机状态、原生文件）；`network` = 访问 Git 远端；`admin` = 碰库以外的本机东西（原生 agent 配置的读写、设备与收件人、适配器信任、`local.toml`），**列出它们也算**（`device.list`、`adapter.list`）。读永远允许。`Policy::READ_ONLY` / `Policy::FULL` 是两个常用值。

**本机确认**（`contract::confirm`）：确认从不来自参数。`ConfirmationBinding::new(method, scope, before, target_version, operations)` 的摘要绑定「旧内容摘要、目标版本、展开后的操作、影响范围」，其中任何一项变了摘要就变，旧的批准得到 `confirmation_stale`。约定：

- `local.plan` 返回的 `binding` 用 `method = "local.apply"` 计算，`local.apply` 的 `prepare` 用同样的输入重算，两边才对得上；
- `before` 取计划所依据的本机现状（`Changeset` 里每个 `(path, node_sha256(before))` 加当前所有权的 `digest_json`；数据仓操作取 `parent`），`target_version` 取 `ResolvedTarget::digest()?` 或提交号，`operations` 取 `Changeset::digest()?` / `RepoChangeset::digest()?`，`scope` 取落点 ID 或仓内路径；
- `Always` 操作的 App 流程：先调对应的只读预览（`local.plan`、`local.takeover_preview`……）拿到 `binding`、摘要和效果，本机点击后用 `ApprovedBinding::new(binding)` 调执行操作；
- `IfHighRisk` 操作被拦时，`needs_local_confirmation` 的 `details` 带 `binding`、脱敏后的 `summary` 和 `effects`，全部字段见 §12.22。

**错误码**（`contract::Code`，字符串稳定）：

| 码 | 含义 |
|---|---|
| `unknown_method` / `invalid_params` / `input_too_large` | 方法不存在 / 参数不合 schema 或企图夹带确认 / 超 1 MiB |
| `permission_denied` | 入口策略没开 write、network 或 admin |
| `needs_local_confirmation` / `confirmation_stale` / `confirmation_declined` | 要本机确认 / 批准的计划在锁内重算后变了 / 被拒 |
| `not_implemented` | 契约里有、还没实现，保证无副作用 |
| `blocked` | 计划含阻断降级、效果判断不了、疑似凭据、或超出本批范围（脚本、外部引用、多落点、人格组合、密钥、非本地远端……） |
| `plan_changed` | 预览摘要和当前输入不符，或锁内重算的计划变了，重新预览 |
| `external_change` | 磁盘字节不是任何已知状态，保留现场 |
| `journal_pending` | 有未完成的写前日志且无法自动恢复，先处理（§12.39） |
| `busy` | 本机事务锁被占，等了 10 秒仍没轮到（后台调用不等） |
| `syncing` | 正在同步：另一轮取回、推送或发布还没结束，等了 60 秒仍没轮到（后台调用不等） |
| `probe_failed` | 装着的 agent 这次没有答出版本（太慢、启动失败），什么都没写，再试一次即可。不是版本变了，也不是没装；`details.next` 写了一直这样时怎么办，见 §12.27 |
| `not_found` / `already_exists` | |
| `invalid_format_v1` | 数据仓不合格式 v1（沿用 `format_v1` 的码） |
| `repo_mismatch` | `repo_id` 和受信任的库不同 |
| `out_of_scope` | 路径越出声明的范围、经未批准的软链、不是绝对路径或不是 UTF-8 |
| `too_large` | 超读取或存储上限。Continuo 自己的记录太大时见 §12.47 |
| `legacy_path_refused` | 路径是、包含或位于 0.7 数据目录（字面或按身份） |
| `scan_rejected` | 提交前或推送前检查拦下，`details.findings` 只列路径和规则 |
| `push_rejected` | 远端已前进或竞推，什么都没强推 |
| `git_failed` / `io_error` / `internal_error` | |

**响应包裹**：`service::envelope(result)` → `{"api_version":"2","ok":true,"data":…}` 或 `{"api_version":"2","ok":false,"error":{"code","message","details"?}}`。

**0.7 目录**：`ServiceEnv::new(home, LegacyDirs::from_env(home))` 构造时不碰磁盘，字面拒绝落在 `~/.continuo` 或 `CONTINUO_DATA_DIR`（含相对值、`~/` 值）里或包含它们的配置根。`CONTINUO_DATA_DIR` 只读出来用于拒绝，从不用来选路径。处理函数拿到的任何路径（仓库、根、暂存区）先过 `ctx.env.check_path(path)`（字面），碰磁盘前过 `ctx.env.verify_path(path)`（物理：软链别名、身份）。

## 4. 各包要做什么

### A1 · 最小库读写、组合和布局展开

- **只改**：`K/format_v1/`（含 `assets.rs`、`lists.rs`；A0 只加了 `pub fn is_id` 和 `pub const GITATTRIBUTES`，请保留）、`V/library/`、`V/layout/single.rs`（可加 `V/layout/single/` 放私有子模块）。
- **测试放哪**：`crates/continuo-core/tests/v2_library.rs`；格式层改动顺带维护 `tests/format_v1.rs`。
- **要实现**（`V/library/mod.rs`、`V/layout/single.rs`）：

| 函数 | 输入 → 输出 | 约定 |
|---|---|---|
| `Library::open(root)` | 树根 → `Library` | 读 `continuo.toml`，`format` 必须是 1、`repo_id` 是 UUIDv4；不合 → `invalid_format_v1`。**`open` 只验格式，不验身份**：调用方（A6）拿 `repo_id()` 和本机可信值比 |
| `Library::init_changeset(repo_id, common)` | → `RepoChangeset` | 三个新文件：`continuo.toml`、空的 `sets/<common>.toml`、`.gitattributes`（= `format_v1::GITATTRIBUTES`）。全部 `before: None`，`parent: None`，`message` 以 `init:` 开头。结果必须通过 `format_v1::validate`。`repo_id` 由调用方生成 |
| `root / repo_id / common` | | 访问器 |
| `note(id)` | → 整篇 Markdown，缺 → `None` | `.md.age` → `blocked` |
| `set(id)` | → `format_v1::Set`，缺 → `None` | 数组顺序不变 |
| `put_note(id, markdown)` | → `RepoFileChange` | 字节原样；`before` = 当前文件的 `RepoEntry::of(bytes, executable)`，新文件 `None` |
| `put_set(id, &Set)` | → `RepoFileChange` | 用 `Set::canonical_toml()` 的规范形式 |
| `validate()` | | 整树 `format_v1::validate` |
| `materialize(root, &RepoChangeset)` | 写进普通目录 | 测试和新树用；逐个按 `RepoEntry`（字节和执行位）核对 `before`；绝对路径、`..`、越出 `root` → `out_of_scope` |
| `layout::single::generate(layout, &TargetSpec)` | → `RepoFileChange` | `layouts/<layout>.toml`，恰好一条 `[[targets]]`；`home` 必须是 `~/…` 或 `${var:…}/…` |
| `layout::single::resolve(&Library, layout, home, vars)` | → `ResolvedTarget` | 见下 |

- **`resolve` 的第一批范围**：布局恰好一条绑定，无 `native_profiles`、无 `set`；共用组合只允许 `always`；条目都是明文 `.md`。超出的（多落点、人格、`on_demand`、`manual`、`skills`、`mcp`、加密）返回 `blocked`，缺条目或错库返回 `invalid_format_v1`。`home` 展开 `~/`、`${home}`、`${var:名}`（`vars` 是 `local.toml` 覆盖，优先于布局 `vars`），结果是绝对路径。`install` 按「落点 `install` > `skills.per_agent` > `skills.install` > `symlink`」取。`ResolvedNote.body` 是 frontmatter 之后的原样字节，`title` 取 frontmatter `title` 否则 ID，`sha256` 是整篇文件的 `sha256_hex`，`layer = Common`。`id` 就是绑定 ID。`ResolvedOnDemand.path`、`ResolvedSkill.source / files` 由第二批（B2、B9）填。
- **验收**（计划 A1 行）：初始化共用集，写入再读取，保持顺序、引用和格式号；生成并重读单布局，展开成一个 `ResolvedTarget`；缺条目、错库、多落点拒绝。

### A2 · 首份声明式清单与标记变换

- **只改**：`V/adapter/manifest/`、`V/adapter/transforms/marked.rs`、`V/adapter/first_party/claude-code/`。
- **`first_party/claude-code/` 是数据目录，不是 Rust 模块**（目录名带连字符）。里面放 `manifest.toml` 和契约样例 `samples/`。`first_party/mod.rs` 用 `include_str!` 编进来；`adapter::builtin("claude-code")` = `manifest::load(那份文本)`。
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
| `detect_scope(host)` | `host.roots`（空则清单默认根 `~/.claude`，相对 `host.home`），每个根一个 `PathScope`，只放探测需要的标记文件 |
| `detect(host, view)` | 在探测视图里找声明的指令文件或根目录，存在就出一个 `Instance`。不跑 `--version`，不读环境变量 |
| `scope(instance)` | `read` = `write` = `PathScope::new(home).file("CLAUDE.md")`；`fields` 第一批为空 |
| `capabilities(instance)` | `Capability { scope: "user", resource: Instructions, read, write, reclaim }` |
| `import(instance, view)` | 读 `CLAUDE.md`：块内归 `Managed`；块外正文出一个 `External` 的 `Note` 候选。正文有 `@导入` 或 `` !`cmd` `` 时进 `Attention` 并在 `effects` 里报出。`SourceRef.sha256` 是整个文件字节的 `sha256_hex` |
| `render(instance, target)` | 只看 `target.always`，拼成块正文（每篇前加 `<!-- continuo:note <id> -->` 分界行），出一个 `PlanOp::new(MarkedBlock{…}, sources)`，`sources` 是每篇的 `FragmentSource { kind: Note, id, layer, sha256 }`；`effects` 必须完整（动态命令报 `DynamicCommand`，`@路径` 报 `ExternalReference`）；填 `budget.resident_chars`。人格、按需、技能、MCP 出 `Blocked` 降级。完全不读文件 |
| `read_owned(instance, view, receipt)` | 对回执里每条 `locator == START` 的片段：`recorded` = 回执里的 `Fragment.sha256`，`current` = 当前块正文的 `sha256_hex`（块不见了为 `None`），`text` = 当前正文 |

- **注意**：第一批 import 不搬动块外原文（那是 C5 接管做的事）。`CLAUDE.md` 是软链、指到配置根外面时，导入跳过（`out_of_scope`），认软链和接管归 C5。
- **验收**（计划 A2 行）：虚构根的指令导入再渲染，块外字节不变；仅宿主读白名单，未知行为拒绝；变换只出计划。

### A3 · 统一事务写入器

- **只改**：`V/writer/`。**测试放哪**：`crates/continuo-core/tests/v2_writer.rs`。
- **输入**：`Changeset`（`transforms::changeset` 已经把 `Plan` 物化成逐节点的 `before → after` 和片段记录）。写入器只认节点和片段记录，不认 `MarkedBlock` 之类的意图。
- **要实现**（`V/writer/mod.rs`，`Writer::new(&LocalPaths)` 和 `dir()` 已写好，不碰磁盘）：

| 方法 | 约定 |
|---|---|
| `apply(&TxLock, &Changeset) -> Option<Receipt>` | 锁不是本 `LocalPaths` 的 → `internal_error`。有未完成日志 → `journal_pending`。逐节点复核当前 `NodeState == before`（含 mode），任何一个不符 → `external_change`，一个字节都不写。然后：备份 `before` → 写前日志落盘（含前后节点、fsync）→ 逐节点同目录临时文件（权限 000 建，写完并 fsync 后**按 `after.mode` 精确设置**）、fsync、rename、目录 fsync、回读核对 `sha256` → 存 `after` 基线和回执 → 删日志。路径先过 `lock.guard().verify_node`（见 0.11）；不顺着父目录的软链写，拒绝硬链和特殊文件（`out_of_scope`）；`after.mode` 带 setuid、setgid 或 sticky 位 → `blocked` |
| 零写入 | 字节和所有权都没变（`changes.is_noop() && !changes.ownership_changed(&self.ownership()?)`）→ 返回 `None`，不建日志、不备份、不存回执、不建目录 |
| 只改所有权 | 字节不变但片段变了 → 不碰原生文件，只存一份 `writes: 0`、每条 `written: false` 的回执 |
| `rollback_plan(id) -> Changeset` | 只读。回执 `id` 里每个写过的节点：当前字节（目录则是权限，§12.17）必须仍是它记录的 `after`（否则 `external_change`），`before` = 当前节点，`after` = 备份的 `before`；没写过的节点只回退所有权（片段没变就跳过）；`fragments` 一律取该回执之前该路径的所有权；`reverts = Some(id)`。服务层授权后用 `apply` 写，锁内复核不符时 `apply` 报 `external_change` |
| `recover(&TxLock) -> RecoveryReport` | 无日志 → `Recovery::None`。每个节点要么等于 `before` 要么等于 `after`（目录和软链互换时还可以是「旧的已移走、新的还没放上」，§12.17），写入时的目录也必须还是原来那个（§12.17），否则 `Blocked { paths }`、日志保留、什么都不动。全部是 `after` → 补写回执，`Completed`；否则把已是 `after` 的退回 `before`，`RolledBack`；还没写过、又被别人改了的不挡别的，留着不动并列在 `kept`。有的退不回去时，其余照样退，返回 `journal_pending`，`details.paths`、`stuck` 列出那几个，日志保留（§12.16）。`Writer::unfinished()` 只读，列出还没退回的文件 |
| `receipt(id)` / `receipts()` / `ownership()` | 读已存回执；`receipts()` 从旧到新；`ownership()` 每个路径取最新一份列出它的回执里的片段 |

- 回执、日志、备份和基线的清单写在 `LocalPaths::writer_state()` 下，清单引用的原文写在 `state/texts/` 下，目录 0700、状态文件（回执、日志、备份、基线）0600；序列化格式归 A3。原生文件的权限按 `NodeState.mode`，不要统一成 0600。保留期（50 次、30 天）见 §12.46。
- 从 `native.rs`（日志顺序、`write_change`、恢复）和 `mcp/install.rs`（临时文件、fsync、rename、拒绝软链和硬链、回读）复制提取，不调用、不修改它们。
- 故障注入：在 `writer/` 里自己加测试用钩子（例如 `#[doc(hidden)] pub fn with_fault(...)`），覆盖每一步。
- **验收**（计划 A3 行）：每一步故障注入；第三种字节保留现场；二次零写。

### A5 · 单端 Git 与发布检查

- **只改**：`V/git/control/`、`V/git/scan/`、`V/git/publish/`。**测试放哪**：`crates/continuo-core/tests/v2_git.rs`。
- **布局**：`staging/` 是 **bare 仓**，持有 `main`；活跃工作树是它的 **linked worktree**（`git worktree add --detach`），工作树根下的 `.git` 是一个文件。
- **要实现**：

| 位置 | 函数 | 约定 |
|---|---|---|
| `control` | `Git::run(repo, args, stdin) -> stdout` | 每次都带 `GIT_TERMINAL_PROMPT=0`、`GIT_ASKPASS`、`-c core.autocrlf=false`、`-c core.hooksPath=/dev/null`；限时、限输出、进程组清理（从 `sync/control.rs` 复制提取）。失败 → `git_failed`，诊断不回显凭据 |
| `scan` | `precommit(&RepoChangeset, base)` | `base` 是**放着基线树文件的目录**（根下的 `.git` 忽略），`Staging::commit` 会把父提交导出到 `git_state()` 下再传进来。提交前查确认过的精确字节：假密钥值、绝对本机路径、非白名单路径、未审二进制。发现 → `scan_rejected`，`details.findings` 是 `Finding { path, rule, commit }` 列表，不带命中的字节 |
| `scan` | `outgoing(git, repo, remote, head)` | 推送前查 `remote..head` 的全部提交，规则同上；「先污染再删」的历史也要拦下 |
| `publish` | `Staging::new(&LocalPaths, Git)` | 已写好，不碰磁盘 |
| `publish` | `init(&TxLock)` | 建 bare 仓，分支 `main`，固定配置，无 hooks |
| `publish` | `head()` / `remote()` | `main` 当前提交（首提交前 `None`）/ 已设的远端地址（没设 `None`） |
| `publish` | `commit(&TxLock, &RepoChangeset) -> oid` | `main` 必须仍是 `changes.parent`，否则 `plan_changed`；逐个按 `RepoEntry`（字节和执行位）核对 `before`；跑 `precommit`；用隔离索引只暂存这些字节，模式只有 `100644` / `100755`；`commit-tree` 后 `update-ref main <new> <parent>`。绝不 `git add -A`。作者身份固定写进环境变量 |
| `publish` | `checkout(&TxLock, worktree, oid)` | 把活跃工作树置为该提交的分离检出（不存在或空目录就建；已存在的必须是本仓的 linked worktree，否则 `already_exists`） |
| `publish` | `set_remote(&TxLock, url)` | 地址不得带凭据。**第一批只接受本地 bare 仓**（绝对路径或 `file://`），其余 `blocked` |
| `publish` | `push(&TxLock) -> Pushed` | 没有远端 → `not_found`；远端不是本地 bare 仓 → `blocked`（第一批）。先 `outgoing`，再只快进推 `main`；远端已前进或竞推 → `push_rejected`，绝不 `--force`。成功后把可信远端提交记在 `git_state()` |
| `publish` | `recover(&TxLock)` | 清理中断的提交、推送留下的临时文件：`git_state()` 下的 `tree-*`、`index-*`、`.remote-*`；`remote.json` 保留。`update-ref` 和记账本身原子，没有半步要补 |

- 所有修改方法拒绝为别的 `LocalPaths` 拿的锁。
- 白名单和整树规则可直接用 `format_v1::validate(root, None)`（只读），固定属性用 `format_v1::GITATTRIBUTES`。不要改 `format_v1/`（归 A1）。
- 隔离引用 `refs/continuo/quarantine/`、拉取、合并归 C1，第一批只拒绝。
- **验收**（计划 A5 行）：生成固定 Git 属性，跨换行配置复验索引；隔离索引只暂存确认过的白名单字节；假值、绝对路径、软链、未审附件和未知路径提交前拒绝；先污染再删的本地历史推送前仍拦下；普通快进推临时 bare 仓，竞推失败停。

### A4 · 只读导入与审核（A1、A2 通过后开工）

- **只改**：`V/import/`。**测试放哪**：`crates/continuo-core/tests/v2_import.rs`。
- **要实现**：`import::preview(&ImportRequest) -> api::ImportPreview`，`import::commit(&ImportRequest, expected) -> RepoChangeset`。`ImportRequest` 由服务层填：`library`、`adapter`、`instance`、`view`（按 `adapter.scope(instance).read` 建的 `ScopedView`）、`home`（用户主目录，用来把根写成 `~/…`）、`layout`（库里还没有布局时新建的布局 ID）、`select`、`parent`（预览时的 staging `main`）。
- **约定**：
  - 调 `adapter.import`，`External` 的 `Note` 进预览；`Managed`、`OtherTool` 和 `skipped` 原样列出不导入。带 `secrets` 或非空 `effects` 的条目、技能、MCP 第一批 → 放进 `Attention` 栏不导入，或整体 `blocked`。`ImportPreview.effects` 汇总所有条目的效果。
  - 每条笔记变成 `notes/<id>.md`（字节原样），追加到共用组合 `always`（保持原顺序、不重复）。库里没有布局时用 `layout::single::generate(request.layout, TargetSpec { id: <agent>, agent, home: "~/…" })`；根不在 `home` 下 → `blocked`。
  - 同 ID 已存在：内容相同就跳过，不同就进 `Attention` 不导入，不靠名字合并。
  - `RepoChangeset.parent = request.parent`。`ImportPreview.digest` 覆盖所有来源文件的 `sha256`、选择范围、`parent` 和整个 `RepoChangeset`。`commit` 重算，和 `expected` 不同 → `plan_changed`。
  - `RepoChangeset.message` 形如 `import: claude-code (1 note)`。
  - 只交付变更集，原生文件零写（测试里对原生根做前后快照）。
- **验收**（计划 A4 行）：扫描勾选的根，预览来源、目标与内容摘要；确认后只交付真源变更集，原生文件零写；预览后改字节必须重来。

### A6 · 串起本机服务与 CLI（A1–A5 之后单人）

- **只改**：`V/service/`（注册表 `handlers.rs` 和新增的同级文件）、`C/bin/continuo-v2.rs`（`src/bin/` 下自动识别为二进制，不用改 `Cargo.toml`；要用 `C/v2/` 就 `#[path = "../v2/mod.rs"] mod v2;`。实际为测试加了开发依赖 `libc`，见 §8 第 9 条）、`C/v2/`、`crates/continuo-cli/tests/v2_smoke.rs`。A6 同时是第一批合并后的集成人，可串行改契约，改了同步本文。
- **要实现**：`contract::catalog::BATCH_ONE` 里除 `system.*`（A0 已注册）外的 8 个操作。参数看目录 schema，响应用 `contract::api` 里对应的类型。所有修改操作的 `commit` 拿到的是 `Tx`，不要再拿锁。

| 操作 | 种类 | 做法 |
|---|---|---|
| `repo.init` | 修改 | `prepare`：`check_path(repo)`，`remote` 不是本地 bare 仓 → `blocked`，有远端时效果报 `RemoteChange`。`commit`：`Staging::init` → 新 UUIDv4 → `Library::init_changeset` → `Staging::commit` → `checkout(repo)` → 有 `remote` 就 `set_remote` → 写 `repo_state()`（仓路径和可信 `repo_id`）。**不写 `local.toml`**：首个布局由 `import.commit` 建好并通过校验后再写（格式 v1 第 4 节）。返回 `api::Init` |
| `local.scan` | 读 | 对 `adapter::builtin_ids()` 逐个 `detect_scope(host)` → `ScopedView::new(&scopes)` → `detect(host, view)`。返回 `api::Scan`。不带 `roots` 时，除清单的默认根，还看 HOME 第一层里名字以 `detect.siblings.prefix` 开头的真实目录（不跟软链），里面有 `marks` 之一才列；只看名字和在不在，不打开。没有把握在用的，实例带 `aside`，页面默认不勾，见下面「`local.scan` 默认勾哪些」。共用技能目录和不认的根见 §12.34，打不开的目录在 `unreachable` 里，见 §12.42 |
| `import.preview` | 读 | 从 `repo_state()`/`local.toml` 找活跃工作树，`Library::open` 后核对 `repo_id`；`builtin(agent)`；按 `root` 找 `Instance`；`ScopedView::new(&scope(instance).read)`；`import::preview`（`parent = Staging::head()`） |
| `import.commit` | 修改 | `prepare`：同上核对身份，`import::commit(request, preview)` 得变更集，绑定 `scope = 仓内路径`、`before = parent`、`target_version = preview`、`operations = RepoChangeset::digest()?`。`commit`：`Staging::commit` → `checkout`；首个布局成功后写 `local.toml`。返回 `api::ImportCommit` |
| `local.plan` | 读 | `Library::open`（核对 `repo_id`）→ `layout::single::resolve` → `builtin(agent).render` → `scope(instance)` → `transforms::changeset(plan, &scope.write, ScopedView::new(&scope.write))` → `derive_effects(changes, Writer::ownership())` 并入 `plan.effects` → 按第 3 节约定算 `binding`（`method = "local.apply"`）。返回 `api::PlanPreview`（含脱敏的文本 diff） |
| `local.apply` | 修改 | `prepare` 与 `local.plan` 同算法，参数 `plan` 给了却不等于 `binding` → `plan_changed`；`commit`：`Writer::apply(&tx.lock, changes)`。返回 `api::Apply`（`receipt: Option`） |
| `local.rollback` | 修改 | `prepare`：取参数 `receipt`，或该落点最近一份 `writes > 0` 的回执 → `Writer::rollback_plan(id)` → `derive_effects`，按真实效果授权。`commit`：`Writer::apply(&tx.lock, plan)`。返回 `api::Rollback` |
| `sync.run` | 修改 | `prepare`：`Staging::remote()` 为 `None` → 直接返回 `remote: None, pushed: false`。`commit`：`Staging::push(&tx.lock)`。返回 `api::SyncRun` |

**`local.scan` 默认勾哪些**（`adapter::host::usage`）　只勾有把握在用的，其余照样列出，带 `aside` 写明原因，人可以自己勾。只看目录、profile 和文件的名字，以及在不在，不读内容。按下面的顺序，先中先算：

| 顺序 | 条件 | `aside` | 页面 |
|---|---|---|---|
| 1 | 本机的落点已经在用这个配置 | 没有 | 勾 |
| 2 | 标准位置：`~/.claude`、`~/.codex`、`~/.hermes` | 没有 | 勾 |
| 3 | 名字里有 `bak`、`old`、`copy`、`orig`、`save`、`saved`、`archive`、`archived`、`tmp`、`temp`、`prev`、`previous`、`trash`、`conflicted`（整个词，后面可以跟数字），或含 `backup`、「备份」「副本」「拷贝」，或以空格加数字、`(1)`、`~` 结尾 | `backup` | 不勾，「名字像备份或副本」 |
| 4 | 名字里有日期：`20261223`、`2026-12-23` 这类 | `dated` | 不勾，「名字带日期，像备份」 |
| 5 | `.claude-` 后面有一个词在清单的 `others` 里：`mem`、`flow`、`server`、`router`、`proxy`、`squad`、`swarm`、`monitor`、`trace`、`mcp`、`worktrees`、`templates`、`plugins`、`cache`、`logs` | `other_tool` | 不勾，「名字像别的工具的文件夹」 |
| 6 | 里面有 `.claude.json`（Claude Code 用这个目录启动时自己写的），或者有 `CLAUDE.md` 并且和 `~/.claude` 共用技能目录（§12.34） | 没有 | 勾 |
| 7 | 其余，例如只有 `settings.json`、只有 `CLAUDE.md`、只有 `skills` | `unclear` | 不勾，「看不出是不是在用」 |

- Codex 和 Hermes 只有标准位置一个根，`~/.codex-…`、`~/.hermes-…` 不列。它们的具名 profile 按第 1、3、4 条看名字，例如 `work-old.config.toml`、`profiles/work-bak`。Hermes 的 profile 目录里 `SOUL.md`、`config.yaml` 都没有，是 `unclear`。
- 不列出的和以前一样：名字不以 `.claude-` 开头的（`.claude copy`、`.claude.bak`），软链，里面没有 `CLAUDE.md`、`settings.json`、`skills`、`.claude.json` 任何一个的，不是合法 ID 的 profile（`work copy.config.toml`）。
- `-2` 这样的结尾不算副本，可能是第二个账号。

**用例**：`v2_import_layout` 的 `only_what_is_surely_in_use_is_ticked_from_the_start`（每种名字一行）、`a_profile_that_is_a_copy_is_not_ticked_from_the_start`、`what_the_layout_here_already_has_is_not_doubted`，页面在 `wizards.test.tsx`，真实服务在 `web.test.tsx`。

- **第一批的临时规则**：计划要求第一批遇到脚本、外部引用、未知效果直接阻断，所以补算后的非空 `Effects` 一律转成 `blocked`：导入由 A4 在 `import::commit` 里转，应用由 A6 在 `local.apply` 的 `prepare` 里转；回滚按真实效果授权（见 0.12）。C4 接入分级后撤掉这条。确认关口本身在 A0 已测。
- **CLI**：`continuo-v2 init / scan / import [--preview] / plan / apply / rollback / sync`，全部经 `Service::call`；标准输入是终端用 `Caller::cli_interactive`（终端提示确认），否则 `Caller::cli_batch`；输出 `envelope` JSON；任何错误非零退出；协议和日志不出现密钥原文。
- **必须守**：读处理函数不写任何东西（A0 的测试会用样例参数调用所有读处理函数并比对临时 HOME 快照）；修改一律 `Handler::Mutate`，`prepare` 无副作用（`Confirm::Always` 的操作 A0 测试也会跑它们的 `prepare`）；`commit` 不拿锁。
- **验收**：计划「A6 通过脚本的断言顺序」五步；第二次 `apply` 通过整条服务链（不是直接调 `Writer`）检查零写、`receipt: None`。

## 5. 审查处理（Codex 交叉审查 570b7a6）

### 5.1 必须现在改（1–8，全部已改）

1. **读取范围**：`PathScope` 把可信根和准许的文件/子树分开；`ScopedView` 构造时固定根句柄，逐段 `openat(O_NOFOLLOW)`，单文件根不会因自身是软链而放宽；跨根只走第二个显式 scope；读、`stat`、列目录同一套规则。字段白名单接口（`FieldRule`）定下，过滤实现归 B3。
2. **旧库与路径**：`PathGuard` 零 I/O 构造，字面拒绝相对和 `~/` 的 `CONTINUO_DATA_DIR`；`verify` 逐段核验软链和 0.7 目录身份；`TxLock` 先核验再建，权限只在新建或不符时改，锁文件 `O_NOFOLLOW`。读、锁、写、Git 共用。
3. **适配器接口**：trait 加 `detect_scope`，`read_scope` 换成 `scope() -> InstanceScope{read, write, fields}`；`Capabilities::get(scope, resource)`；`ResolvedOnDemand.path`、`ResolvedSkill.source / files`。
4. **片段**：`FileChange` / `ReceiptEntry` 挂多条 `Fragment{locator, sources, readers, sha256}`，回执带 `baseline`；`OwnedRegion` 的 `recorded`/`current` 都是片段摘要；`ownership_changed` 把只改读者和原生零写分开。
5. **回滚与模式**：`rollback` 换成只读 `rollback_plan`，走授权和锁内复核的同一个 `apply`；`NodeState::File` 带完整 `mode`；`WholeFile.private`；写入器和 Git 各有 `recover`，服务层在锁内先恢复再重算。
6. **效果**：`Plan.effects`、`ImportItem.effects` 必填；`derive_effects` 从最终差异补算删除、链接、执行位、权限和读者变化，目录与文件互换算 `Unknown`（登记过的技能目录和软链互换除外，§12.17）；A6 导入和应用都拦非空效果。
7. **编码**：`digest_json` 及所有 `digest()` 返回 `Result`；链接目标按原始字节比较和摘要（`demo` ≠ `demo/`）；物化拒绝非 UTF-8 路径和目标。
8. **仓内前态与锁内复核**：`RepoChangeset.parent`、`RepoFileChange.before: RepoEntry{sha256, executable}`；`Staging::commit` 在 `parent` 上提交、`update-ref` 带旧值；服务层锁内恢复后重算，`binding`（范围、目标、操作、前态）或效果不同 → `confirmation_stale` / `plan_changed`。

**和审查建议不完全一致、写明理由的地方**：

- 第 1 项「宿主在 `adapter.import` 前筛字段、换句柄」：接口已定（`FieldRule`、`InstanceScope.fields`），第一批不实现过滤，而是把命中凭据规则的整个文件 `blocked`。理由：第一批只有 Claude Code 的 `CLAUDE.md`（Markdown，不是结构化文件），结构化变换本来归 B3；整文件阻断比部分过滤更保守。
- 第 2 项「拒绝未经批准的中间软链」：home 及其上层的链接、属主是 root 的链接放过。理由：macOS 的 `/var`、`/tmp` 是系统链接，临时 HOME 和部分用户的 home 本身就在链接下；这些不是用户可控的重定向。代价：用 dotfiles 把 `~/.config/continuo` 链出去的用户第一批会被拒（`out_of_scope`），批准机制以后再加。
- 第 5 项「同一事务的阶段」：写入器和 Git 各自持有日志、各自恢复，服务层在同一把锁内按「写入器 → Git」顺序恢复，没有做跨两者的统一日志。理由：第一批没有一个操作同时写原生文件和数据仓；跨两者的阶段（接管、旧检出、冻结副本）是 C4/C5 的范围，已记进待办。
- 第 12 项 `device.list`、`adapter.list`：选了「启用 admin」而不是「只返回可公开子集」。理由：第一批没有可公开子集的定义，admin 更简单也更保守。

### 5.2 第一批结束前改（9–13，已改）

9. **库身份**：新增 `LocalPaths::repo_state()`，`repo.init` 只写它，`local.toml` 等首个布局建好再写；`Library::open` 只验格式，A6 在导入、计划和锁内都核对 `repo_id`（见 A6 表和待办）。
10. **脱敏**：校验错误只用固定消息和 schema 已知字段名；新增 `contract::redact`，`authorize` 的摘要和效果明细、diff 都过它；`ScopedView` / `MemoryView` 读到疑似凭据直接 `blocked`。测试断言假令牌不出现在错误、确认提示和响应里。
11. **远端**：新增 `EffectKind::RemoteChange`；`set_remote` 第一批只收本地 bare 仓；正式远端的私有性校验和批准绑定记进 C1 待办。
12. **接管与 admin**：`local.takeover` 拆成只读预览和两个 `Always` 执行操作；`device.list`、`adapter.list` 改 RA，`layout.save_from_local` 改 WA；目录文档写明 App 从只读预览取 binding。
13. **零写回执与锁权限**：`Writer::apply -> Option<Receipt>`、`api::Apply.receipt: Option<String>`；锁只在新建或权限不符时设权限（测试比对 ctime）；二次执行按整条服务链检查记进 A6 验收。

### 5.3 偏差结论处理

| # | 结论 | 处理 |
|---|---|---|
| ① | claude-code 数据目录可接受 | 保持 |
| ② | 公开 `is_id`、`GITATTRIBUTES` 可接受 | 保持 |
| ③ | A0 负责物化可接受，B3 按第 4、6 项扩展 | 物化已按片段和效果补算改好（0.5）；`StructKey`、`PluginBundle` 仍归 B3 |
| ④ | 49 个数量可接受，不代表参数齐全 | 接管拆分后为 51 个；参数齐全性由各包接线时补（待办 14、15、19） |
| ⑤ | A4 的 `ImportRequest` 可接受，第二批按第 15 项扩展 | 本轮只加了 `parent`；扩展记进 B7 待办 |
| ⑥ | 非空效果一律 blocked 可作临时限缩，前提是补全检测 | 效果必填 + `derive_effects` 补算已做；A6 导入和应用都拦 |
| ⑦ | ScopedView 竞态不可接受 | 已改为固定根句柄、逐段 `openat`（第 1 项） |
| ⑧ | 旧库纯字面判断不可接受 | 已加 `PathGuard::verify` 的身份和软链核验（第 2 项） |
| ⑨ | 名称过滤只能辅助，依据是封闭 schema 和入口构造 Caller | 文档（第 3 节、目录模块文档）已改；App 只在本机点击后生成 `ApprovedBinding`，绝不从请求反序列化，D1 接入时审 |

## 6. 待办（可以以后改，但必须在对应包接线前完成）

| 来源 | 内容 | 谁、什么时候之前 |
|---|---|---|
| 审查 14 | `LocalConfirmer` 增本机专用输入回调（密钥值、口令不走 JSON）；`secret.grant` 唯一放行候选；宿主重算密钥、落点、程序与参数或远端、字段（含查询参数名）的指纹，绑定名单摘要及代数，变更重批，回滚不复活 | C2、C3 接线前 |
| 审查 15 | 批量来源、稳定候选 ID、逐项选择、总预览摘要 | B7 接线前 |
| 审查 15 | 本机覆盖、恢复排除项、暂停自动应用、撤回后解除钉住、历史入口；区分 `main`、实际检出、生效状态；`sync.resolve` 的冲突标识绑定两个父提交和草稿版本 | 部分落实（C4 接线，§12.7）：`sync.held` 列出冻结项、钉住项、应用记录和摘要，生效清单分开记 `applied`、`checkout`；`auto_apply = "off"` 可暂停自动应用。已补 `sync.unpin`、`sync.acknowledge`、`sync.resolve`（§12.7）。冲突预览绑定双方父提交、共同基线、草稿版本和远端身份 |
| 审查 16 | `StructKey.value = Some(null)` 往返变 `None`（写空值变删键）：改成显式 Set/Remove，或拒绝 null | 已落实：B3 拒绝 null（§11.6）；D1 保留 `Option` 形态，不改契约（§12） |
| 审查 17 | Git 和调用上下文的取消通道 | 已落实（D1，§12.3）：`Caller` 带 `Cancel`，Git 子进程轮询后整组终止，`commit` 不可取消 |
| 审查 17 | 经审核的大文件（≤ 50 MB 分块）分块读和流式扫描，普通调用保留 8 MiB 上限 | B9、A5 后续（vendor 快照接入前） |
| 审查 18 | 计数已改为按当前目录动态计算，并用 `call_with` 测了真实 `Mutate` 路径；四个入口（App、Web、CLI、MCP）实测一致性 | 已落实（D1，§12.5）：`v2_d1`、`v2_mcp`、`v2_smoke`、`web/server.test.mjs` |
| 审查 19 | 远端计划要等真实 fetch 后才知道：隔离收取、校验合并、实际生效分阶段，得到真实差异后仍由 Service 逐资源授权；后台只记冻结候选，不代批 | 已落实（§12.7）。隔离收取、校验和合并之后，带真实 `fetched_at` 进入 C4。双改先整批停止。后台仅自动应用普通文字，其他变更等待本机确认 |
| 审查 5 | 跨写入器和 Git 的同一事务阶段（旧检出、链接、冻结副本、基线、所有权、旧入口），全部核验落回执后才清日志；失效放行只还原引用 | C4、C5 接线前 |
| 审查 11 | 正式远端按 `docs/sync.md` 校验私有性，无法核实时本机交互确认，批准绑定具体仓库和远端，变更即失效 | C1 接线前 |
| A1 建议 | 初始化时在本机（`repo_state()`）留存 `repo_id`，每次 `Library::open` 后用 `Library::repo_id()` 比对，不同返回 `repo_mismatch` | A6（已落实，`m1-batch1`，见 0.12） |
| A3 建议 | 服务层的 `TxLock` 和 `Writer` 必须来自同一个 `LocalPaths`（写入器会以 `internal_error` 拒绝，A6 不要构造第二套路径） | A6（已落实，`m1-batch1`，见 0.12） |
| A5 建议 | 没有远端时 `sync.run` 不调 `push`，直接返回 `remote: None, pushed: false`（用 `Staging::remote()`） | A6（已落实，`m1-batch1`，见 0.12） |
| A5 建议 | `repo.init` 时 `checkout(repo)` 的目标必须不存在、是空目录或本仓的 worktree，否则 `already_exists`；A6 在 `prepare` 里先查，给出可读的错误 | A6（已落实，`m1-batch1`，见 0.12） |
| 审查 9、13 | 第二次 `apply` 通过整条服务链检查零写；`repo_state()` 先于 `local.toml`；补算后效果非空一律 `blocked` | A6（已落实，`m1-batch1`，见 0.12） |
| A5 后续 | 推送前核对收件人名单代数（`secrets/manifest.toml`），在 `Staging::push` 的 `outgoing` 之后加检查点 | C1（与 C2、C3 对齐） |
| A5 后续 | 隔离引用 `refs/continuo/quarantine/`：污染的未推历史隔离后从可信远端基线重建 | C2 |
| A5 后续 | 推送结果未知（超时、断线）时先查远端再决定是否记为已推 | C3 |
| A4 提醒 | `SkipReason` 补「已受管」（`Managed`）和「库里已有相同内容」（`Existing`）两类；A4 暂用 `Unsupported` 加 `detail` 顶替 | 已落实（D1）：契约加 `managed`、`existing`，A4 与 B7 的 `Omitted` 都改用它 |
| A6 发现 | `local.plan` / `local.apply` 从活跃工作树读笔记，没提交的手改也会被渲染 | 已改（审查 01，见 0.13）：只渲染与审核提交一致的字节。`state/targets.toml` 已由生效清单取代（§12.7）；同步允许工作树落后于经过校验的 `main`，C4 从隔离导出渲染并决定工作树能否前进。直接从工作树读的手动导入和应用仍须验证当前检出 |
| A6 发现 | 导入的块外原文在 apply 后既留在块外又进了受管块，agent 会读到两遍，因为第一批没有接管 | C5：接管必须把导入时的块外原文替换成受管块（原文只留一份，在块内），agent 不能读两遍；接管前 `local.plan` 的 `manual_steps` 已提示「原文仍在，接管前会出现重复」 |
| A6 发现、审查 14 | `repo.init` 在 staging 建好、`repo.toml` 写入之前中断，再次 init 得到 `already_exists`，要手工删 staging。可预知的拒绝已挪到确认之前（审查 14）；进程崩溃留下的半成品仍要在核验身份（staging 的 `repo_id` 与活跃树一致、远端与批准一致）后续做 | C1（与 `repo.join` 的恢复一起） |
| A6 发现 | CLI 的交互确认只看 stdin 是不是终端，伪终端也能答 y：只认控制终端、要求前台进程组，或把高风险确认都交给 App | 已落实，分两步：D1（§12.4）要求 stdin 是本会话的控制终端且在前台，提示和回答只走 `/dev/tty`，挡住接到 stdin 上的别的伪终端；自开伪终端的脚本仍能答 y，所以审查 B M3（§12.11）让高风险确认不再问 y，改由 macOS 验证机主 |
| 复核 R1 | 导入记录与 `main` 不符、或活跃树落后 `main` 而无记录时，提供核验后的恢复或放弃操作（第一批只暂停，不自动处理） | C1（与拉取后的工作树推进一起） |
| 审查 08 | 第一批的远端批准只在 `repo.init` 时发生；换远端只能 `blocked`。正式远端的重新批准（绑定仓库身份而不只是路径）、远端地址与已推提交分开记账 | C1 |
| 审查 10 | `state/git` 的清理改成在已打开的目录句柄下 `openat`/`unlinkat`，彻底消除核验到删除之间的窗口 | C1（扩展 Git 状态时一起） |
| 本轮发现 | 写入器日志用 JSON 数组存前后字节，几 MB 的原生文件在 debug 构建里一次 apply 要十几秒（release 快得多，但日志体积约为文件的 3–4 倍）。应改成二进制侧文件或分块 | B9 之前（写入器维护方） |
| A6 发现 | `local.toml` 的 `key` 先写占位 `keychain:continuo` | C2 |
| C2 审查 7 | 在独立 macOS 测试用户中注入临时钥匙串，覆盖锁定、拒绝交互、签名 ACL 和读回，不能打开登录钥匙串 | C2、打包方，签名构建验收前 |
| C2 审查 8、14 | 单独设计本机确认的部分恢复、丢失条目标记和 `secret.discard_draft` 操作。不能静默跳过损坏条目 | C2、D1，开放对应操作前 |
| C2 审查 11、16 | 将 `library.encrypt`、`secret.forget`、`recovery.create` 改为 WNA，注册 C2/C3 服务与 CLI，增加实际二进制用例。首次加密的清理回执不得用于普通回滚 | D1 已落实大部分（§12.2）：三项已改 WNA；C2 服务全部注册，CLI 的 `encrypt` 和 `call` 走同一服务；`local.rollback` 拒绝改动库内路径的回执，不指定回执时跳过它。`secret.grant` 已在 C4 接线时注册（见下一行）。二进制用例目前只测到 `needs_local_confirmation`，完整加密要临时钥匙串环境，随 C2 审查 7 补 |
| C2 审查 15 | 审批并登记 Unicode 归一化依赖，tar 路径分量按 NFC 和大小写折叠判重，覆盖 APFS 等价路径 | C2、D1，跨文件系统验收前 |
| C3 审查 4、6、16（含复核 N1） | 本机提供 `Host::programs` 可信程序映射。C4 在切换前冻结受影响的连接及脚本，调用 `inspect`，回滚走 `grants::rollback_plan`。N1：用 `sh -c`、`python -m`、`node .`、`PYTHONPATH` 等间接加载的库内代码不受放行绑定（反例见 C2/C3 复核报告 N1） | 已落实（C4 接线，§12.7）。N1 由 C4 按方案一收口：间接加载的连接在库内代码变化时连同它的凭据一起冻结，等本机确认（`v2_c4::n1_indirectly_loaded_library_code_freezes_the_connection_and_its_credential`）。`secret.grant` 已注册，只有能本机确认的调用者走得到 C3。`Host::programs` 和 `Host::variables` 读本机 `<config>/programs.toml`（§12.7），不进同步库。已知缺口：用户自编程序在程序内部 `cd` 进库目录再加载代码，命令行和环境里都看不到库路径，C4 识别不到；只能靠 C3 的程序内容绑定和发送端扫描兜底 |
| C2/C3 复核 N2 | `publish/transaction.rs` 的 `complete()`：`Cleanup::finish` 报错时在 `pending.take()` 之前返回，`reconcile` 每次重报同样的错，所有敏感操作一直停在「sensitive operation paused」，而密文其实已发布。改成把 `finish` 的错误当作「未清理」，照常结束事务并返回 `external_change` 附原因 | 已落实（`m1-c23-fixes` a0f07c2，合入 `m1-batch2`）：核实已发布后清理失败或原文件被手改，结束事务并返回 `external_change`、`published: true`，清理报错另附 `cleanup_error`；用例 `cleanup_failure_after_confirmed_push_reports_once_and_unpauses` |
| C2/C3 复核 N3 | `cwd` 绑定时按库根解析，写进原生配置却保留相对路径（实测 `"cwd":"skills/tool"`），运行时相对 agent 进程目录解析，审核看到的和实际运行目录不一致。改成写入解析后的绝对 `cwd`（原生配置只在本机），或拒绝相对 `cwd` | 已落实（同上）：确认页和原生配置使用同一个绝对工作目录，相对路径从库根解析，省略时用库根，同步库保留原始配置；用例 `relative_stdio_cwd_is_absolute_in_confirmation_and_native_config_only` |
| C2/C3 复核 N4 | 带密钥的 HTTP 原先只接受 HTTPS，本机回环 `http://127.0.0.1` 的 MCP 也不能放行。负责人已定：除 HTTPS 外只放开字面 `127.0.0.1` 和 `::1`，不含 `localhost` 等名字 | 已落实（同上）：HTTP 只接受字面 `127.0.0.1` 和 `[::1]`（可带端口），域名含 `localhost` 一律要求 HTTPS，两种协议都拒绝 URL 里的用户名、密码和非标准数字 IP 写法，换地址仍须本机重新确认；用例 `plain_http_accepts_only_literal_loopback_hosts`、`literal_loopback_http_requires_approval_for_each_address`、`refuse_non_loopback_http_for_header_and_query_references` |
| C4 接线 | `sync.undo_apply` 的 `revert_repository = true`（在仓库里提交一个 revert） | 已支持在最新本机头生成独立还原提交，下一轮正常发布。需要本机确认。无法单独还原的引用、增删、密文、包成员变化和重叠修改停下，需单独审查源编辑 |
| C4 接线 | `out/held/` 下冻结副本的回收：解冻、接受或撤回之后，旧副本不再被读取，但仍留在磁盘上 | 已落实。完成切换后在锁内保留落点和 MCP 绑定的副本。仅清理路径和内容符合写入回执的整份旧副本，手改和未知内容保留 |
| C4 接线 | `local.apply` 写的回执里带生效清单节点。之后只要 C4 的轮次、决定或撤回改写过清单，这张回执就不能逐字节回滚 | 已落实：`Writer::rollback_plan_except` 和 `grants::rollback_plan_except` 跳过清单节点。原生回滚一律不动 `out/held/` 下的副本：副本按内容寻址，可能被后来的落点共用，删掉文件还会留下空目录，下次核验会当成被改动（回收由上面 `out/held/` 那一行负责：只要落点不再引用，副本就按回执核验后清掉）。`local.rollback` 从下一张写清单的回执的备份里取出这次 apply 写下的清单，核对摘要，把它改过的落点退回 apply 之前的样子，套到当前清单上；冻结项、钉住项、记录和 `applied` 属于后来的轮次，原样保留，之后仍先问本机。原生文件照旧按回执逐字节核对，被轮次改过就返回 `external_change`。清单没被改写时走原来的完整逆操作。用例 `a_held_dynamic_command_waits_for_sync_decide_and_rollback_undoes_the_round` |
| C4 接线 | HOME 经过符号链接时（macOS 临时目录 `/var` → `/private/var`），`local.apply` 用写入时的路径记所有权，C4 的规划器用解析后的物理路径查记录，于是把 `local.apply` 写的受管块当成「本机没有记录」，报 `blocked` | 已落实：`ServiceEnv::new` 和 `with_paths` 先把 HOME 规范成物理路径（`contract::paths::physical_path`：最深的已存在前缀做规范化，不存在的尾部原样保留），写入器、规划器、C4、C5 用同一种写法记录和比对；旧目录防护另加上物理写法（`LegacyDirs::with_physical`）。服务报出的路径因此都是物理路径。`v2_c4_wiring` 改回经符号链接的临时 HOME；`v2_smoke`、`v2_service`、`v2_contract` 按物理路径比对，冒烟用例检查同步库里两种写法都不出现 |
| C4 接线 | `local.apply` 往生效清单记落点时，`bound`（MCP 的 `${skill_dir}` 等绑定）留空 | 已落实：`local.apply` 照 C4 轮次和 C5 接管的做法，把 `${skill_dir:ID}` 展开到该提交的已核实副本（`held::skill`），原生配置里跑的是副本，不是活动工作树；缺的副本和清单同批写入，落点记下 `bound`。引用了本落点没装的技能时返回 `blocked`，什么都不写。下一轮看到的版本相同，不再冻结。用例 `a_connection_bound_to_a_skill_copy_is_not_frozen_again_by_the_next_round` |
| C5 接线 | 宿主没有 Codex 版本探测（只有 `version_probe::hermes`），而 Codex 清单 `require_version = true`，所以服务里的 Codex 落点一律只读：`local.apply` 写不了 Codex，`local.takeover` 停在 `adapter_read_only` | 已落实（先后顺序后来改了：以正在用的程序为准，见 §12.27）：`version_probe::codex` 先读安装元数据 `~/.local/lib/node_modules/@openai/codex/package.json` 或 `~/.npm-global/lib/node_modules/@openai/codex/package.json`（包名必须是 `@openai/codex`，经路径防护和只读视图读取）；没有再跑固定启动器 `~/.local/bin/codex --version`，有时限（见 §12.27）。（2026-12-23 起在三处找程序，链接看最终文件，见 §12.30。）启动检查与 Hermes 共用：属主是本人或 root、组和他人不可写、清空环境、临时 HOME 和 `CODEX_HOME`、超时杀整个进程组、输出有上限。不查 PATH，不执行清单或数据仓给出的命令。探不到或版本不受支持时照旧只读 |
| C5 接线 | 经过服务的完整接管和退回流程只在 `v2_c5` 里直接驱动协调器测过；服务层用例只覆盖预览、拦截和确认规则（受上一行限制） | 已落实：`v2_c4_wiring::three_agents_are_taken_over_and_reverted_through_the_service`（三家、临时 HOME、虚构配置、假的 `codex` 启动器）和 `legacy_write_back_after_a_takeover_is_reported_and_never_overwritten` |
| 第二批审查 B M3 | 能自开伪终端的进程（`pty.fork`、`script`、`expect`）可以让自己的 pty 成为控制终端并处在前台，于是 CLI 的本机确认可以被脚本化；Tauri 的 `api_confirm` 收到的 `binding` 也来自 webview。上面 A6 那一行的 D1 部分只覆盖了别的程序接到 stdin 上的伪终端 | 已落实（§12.11）：按效果分档，高风险确认在 `contract::authorize` 里走 macOS 系统验证（Touch ID 或登录密码），只对这一个绑定摘要有效、一次性；CLI 高风险不再问 y；App 的 `api_confirm` 先由 Rust 弹原生对话框显示自己算出的摘要，webview 只能发起；MCP、Web、后台、批处理永远只拿到 `needs_local_confirmation`。剩余风险见 §9 |
| 第二批审查 B L1 | 接管预览在默认 `install = symlink` 下要把真实目录换成链接时，只给一条泛泛的 `unknown_effect`，没写路径，也没说「改 copy 或手动移走」（`takeover/plan.rs`） | 已落实（§12.18）：和库里一致的目录直接换；不一致的逐个文件给出 `path` 和原因 |
| 第二批审查 B L2 | 接管对技能只处理新装的位置，不处理导入来源位置：Hermes 的 `skills/notes/field` 保留，又新建 `skills/field`，出现两个 `field`。笔记已做到「原文只留一份」，技能没有 | 已落实（§12.18）：来源位置的同一份技能在同一个事务里移除，退回时放回；同名但内容不同的停在预览 |
| 第二批审查 B L3 | 第三方技能不能经服务导入 | 已落实（§12.25） |
| 第二批审查 B L4 | `reclaim` 确认框和 `local.plan` 的效果带出整个目标的全部效果，并按落点重复 | 已落实（§12.9，随 M4） |
| 第二批审查 B L5 | 新库首次 `sync` 前做 `import.batch_commit` 报 `push_rejected: remote main is missing`，没提示「先 sync」 | 已落实（§12.20）：没连私有仓或还没首推时，普通内容只提交到本机，之后由 `sync.run` 推送；需要私有仓的内容仍被挡住，并按三类列出。审查 A 的 L5 是 `sync.resolve` 的 `others` 校验，已在 `m1-review-a-fixes` 修，和这一条无关 |
| 第二批审查 B L6 | Claude Code 不探测版本（清单 `>=1.0,<3.0`，没开 `require_version`），未知版本照样写；Hermes、Codex 已按「未知版本只读」 | 已落实（`m1-probe-limit`）：`version_probe::claude`，清单开了 `require_version`，范围不变。见 §12.27 |
| 第二批审查 B L7 | 接管后有外部改动时，`local.takeover_revert` 在预览阶段就返回 `external_change`，不记「退回未完成」，也没有引导；写入中途遇外改只靠 `v2_c5` 的故障钩子测 | 已落实（§12.16）：`local.takeover_revert_preview` 分类列出，`keep` 可以保留不一致的文件，「退回未完成」可以重试。写入中途遇外改仍只用故障钩子测 |
| 第二批审查 B L8 | `MergeDriver::resolve`（`effective/exec.rs`）在命令不含 `${skill_dir:}` 时只核对程序本身（如 `/bin/sh`），不核对脚本参数 | C1、C4 |
| 第二批审查 B L9 | 桌面端还带着 0.7 的视图（`ExecutionHosts`、`SessionWorkspace`、`TaskWorkspace`、`VirtualWorkspace` 等），与「不做 harness」冲突 | 已落实（D2a，§12.13）：旧视图和只为它们服务的代码（含 `api.ts` 的 `connectionControl`）全部删除 |
| 审查 B 复核 M3 F1–F4、F6、F7 第一点 | 确认文本原样输出 agent 可写的名字（F1）；`Proof` 自发自收（F2）；分级只靠全局放行的替身测（F3）；放宽私有文件权限只算 Presence（F4）；带替身的二进制认不出来（F6）；系统框看不到为什么要机主（F7 第一点） | 已落实（§12.12） |
| 审查 B 复核 M3 F7 第二点 | `local.reclaim --action restore` 只还原一个条目，效果清单却列整个目标的可执行和 MCP 效果。多问不是绕过，但会让人对系统框麻木 | 已落实（§12.16）：`restore` 和 `reclaim` 只列这一处的效果；`m1` 的 `reclaim.rs` 核对过 |
| 审查 B 复核 M3 F7 第三点 | 系统验证框没有频率限制，自开伪终端的 agent 可以反复弹框 | 已落实（§12.11「连续不通过就先停一停」） |
| 审查 B 复核 M3 F5 | `sync.decide revoke`、`defer` 和 `sync.repair review_main` 这类低风险确认仍可由自开伪终端回 `y`（§9 的取舍）。`revoke` 等于「不再提供这个候选」，agent 能用它压住合法更新（可用性问题，不是越权） | 已落实：`revoke` 的确认写明「不要这次改动，保持现在的版本，这份改动以后不再问」；恢复入口是 `sync.unpin`，同步页列出不再提供的条目（§12.15） |
| 审查 B 复核 M3 说明 | `repo.join` 分两道确认：第一道批准远端（`RemoteChange`，要机主），第二道核对首次检出（`LayoutChange`，Presence）。第二道被拒、过期或中断时，第一道的远端批准会保留，下次 `repo.join` 用同一个远端从第二道继续，不再问远端；换远端会被拒绝 | 记录在案，不改。C1 若要「第二道失败就撤销远端批准」另议 |
| 审查 B 复核 M3 F6 | CI 对发布产物加一条检查：`strings` 里不能出现 `CONTINUO_TEST_OWNER_AUTH` | 打包方，签名构建验收前 |
| 备份保留（§12.46） | 明确放弃退回接管的入口：用户说不再需要以后，这一批按普通规则清。要过系统验证，还要定 `state/takeover/` 里的永久备份是否一起删。现在只有整批退回成功才算不再需要 | M1 以后 |
| m1-ui 集成（§12.14） | 新建一条 MCP 连接并放进组合，现在要两步：先 `library.write` 连接，再改组合。一步完成的操作 M1 不做，编辑表单按两步走 | 以后；M1 只做编辑表单 |
| m1-ui 集成（§12.14） | **移除连接或技能后，原生文件没有清掉**：从组合里拿掉、`library.delete`、或接受远端的删除之后，服务报已生效，但 agent 配置里的连接键和技能链接还在。这个缺口在 a671698 就有 | 已落实（§12.21）：三个入口和离开布局的落点都走同一套撤除规则，核对所有权账本后删除，按 `Deletion` 确认 |
| 内容分级（§12.16） | `library.preview` 预览改脚本时，不会提到「加载它的连接会停下来等决定」。保存以后照样会问，不会漏，只是预览少说一句 | 以后 |
| 复核 `677e095`（§12.16、§12.17） | 写到一半停住时没有「放弃这次恢复」的操作，都要手工把文件改回去；文件多的时候很费事 | 已有：`local.recover`（§12.39） |
| 复核 `677e095`（§12.16） | 回滚以后有时留下空的 `AGENTS.md` 和空的技能目录：原来没有这些文件，只是现在多了空的，不影响使用 | 以后 |
| 一起决定（§12.17） | 对一处代码变化选了「不要」以后，知识库目录一直停在旧代码。直到人重新决定，第一次应用新落点、导入、换布局都会被拒绝。人只是不想换这一处代码，却连导入都做不了。要改成只挡用到那处代码的部分 | 以后；M1 靠报错里的 `declined` 和 `sync.unpin` 找到重新决定的入口 |
| 带通配的参数（§12.9） | 环境值里的通配（`ALLOW=*`）不放宽，每改一篇笔记仍然会问。真实配置里要是常见、问得太频繁，再定怎么放宽 | 以后，看真实使用 |
| 装法互换复核（§12.17） | 跳着退会剩下退不掉的。装法换过去又换回来以后，那个位置和最早那次写完时一样，所以最早那次可以直接退；中间两次从此退不掉，报错也不再点名先退哪次（§12.16）。这时文件都已经是最初的样子，不影响使用 | 以后 |
| 撤除复核（§12.21） | 条目的移除还在等决定时，人直接删掉了整个技能目录：`sync.decide` 返回 `external_change`，要用 `local.reclaim` 把目录和文件逐个恢复再接受。走得完，但步骤多，应当按「已经不在」直接接受 | 已落实（§12.21）：要移除的内容已经不在的，直接接受 |
| `m1-fast-lock` 测量 | 保存一条内容仍然慢：300 条笔记的库要 1 到 1.8 秒 CPU，磁盘忙时要等 7 到 13 秒。git 只占约 6%，其余是每次保存都把整个库写成几份临时文件再删掉（导出、提交前检查、应用时各一份），库越大越慢 | M1 不做。以后减少这几份副本，要动保存流程 |
| `m1-probe-limit` 复核 | 用 nvm、fnm 装的 agent 找不到程序，要人自己在 `~/.local/bin` 放一个指向它的链接，每换一次 Node 版本就要重放。以后直接去认它们的目录（`~/.nvm/versions/node/*/bin`、fnm 的 `node-versions/*/installation/bin`），同时装着几个版本时怎么选要先定好 | 以后；M1 靠提示里的链接 |
| `m1-grant-first` | **笔记的头部写错，仍然挡住每个落点** | 已落实（§12.44）：只停这一篇，说明文件里用这台电脑原来的旧版 |
| `m1-grant-first` | **坏掉的笔记头部被直接推上私有仓以后，这边一直同步不了** | 已落实（§12.44）：笔记的头部写坏不再拦住同步，改好以后历史里的那一次也不挡。历史里别的格式错误见 §12.45，一部分确认后可以跳过 |
| `m1-bad-note` 复核 | **整份加密的笔记换成明文，这一版不拦**。能直接推私有仓的人或程序，删掉 `notes/<id>.md.age`、改掉密文清单、放上开头写对的 `notes/<id>.md`，各台电脑会当成普通的文字修改收下，自动写进 agent。后果：这篇的明文从此留在私有仓的历史里，以后重新加密也抹不掉；页面上只看得出它不再标着加密，没有另外提醒。分两次提交也一样：先删密文、留删除标记，下一次再新建同一编号的明文；这时开头写坏的，不会返回 `note_unsealed`，按 §12.44 停着，不写进 agent，改好以后才写。现在拦的只有：没改密文清单的，和同一次提交里换成开头写坏的 | 以后：做成「原来加密、现在是明文」要在本机确认，看这台电脑批准过的版本是不是加密的，不只看上一次提交 |
| `m1-settle-publish` 复核 | **断线期间挡得偏宽**：操作推到一半断了网，联网核对之前，保存、导入、应用都停着，和那次操作无关的也不行。要只挡相关的，得像「申请加入」那样把那个提交放在 `main` 旁边，`main` 不动。这一版不做：正在加密的条目以前同步过的，期间的修改会带着明文推出去，这一条必须单独挡住；普通推送先走一步，原来的提交就再也推不上去，所以要先了结再推；了结后还要多合一次，多一处冲突。现在等不及的可以放弃那次操作（§12.41），不联网也行 | 以后单独做 |
| `m1-hardlink-preview` 复核 | **agent 的目录改了名字，不自动认出来**：没有记过目录的身份（设备号、inode 之类），只看内容像不像是猜，所以不认，也不另排这件。报错写明新旧两个目录和怎么改回去（§12.21） | 新目录里的内容列出来由人接受（原因 `own`，§12.40），旧处的记录用 `unmanage` 去掉。用例 `v2_sync_wiring` 的 `grant_shared::renamed` |
| `c045c67` 复核（§12.16、§12.37） | 要写的文件里有一个带 setuid、setgid 或 sticky 位时，整轮应用都停下（`apply.error`，`special_permissions`），别的落点也不更新。这不符合「一处不行只停那一处」，应当像写不了的目录一样，只停用到它的落点 | 和 `m1-hardlink-preview` 合并以后改 |
| `6a4708d` 复核（§12.17） | 换掉手改内容时留的备份取得回来，但普通人看不懂：`backup` 指的是一个 JSON，文件内容是 base64，要自己解码。以后给一个直接取回的办法 | 以后 |
| `c045c67` 复核（§12.9 的 M5） | 连接启动的是自己写的包装脚本（`~/bin/start.sh`），脚本里再去读知识库，参数和环境里一个字没提：代码变了不会问。这一版维持文档写的边界。以后可以看一眼脚本的文字里有没有写到知识库的路径 | 以后 |
| `m1-settle-publish` 复核 | **原来的私有仓没了，在一个新的空仓里接着用**：现在同步停在 `remote_empty`（§12.41），只能换回原来的仓或它的完整副本，再批准一次空仓没有用。以后在 App 里做：把本机的完整历史推进新的空仓。手工走通过的步骤是：批准新仓（`repo.remote`）；用 git 把暂存区的 `main` 原样推进新仓；同步一次，停在 `device.confirm_recipient`；核对名单后恢复。做进 App 时有两条要求：要机主确认；推之前照旧扫描全部要推出去的历史，里面有明文密钥就不推 | 以后；M1 靠提示说明做不到 |
| 密钥放行 | 设备名单一变（批准或撤销设备、换恢复口令、确认新名单），本机所有放行都失效，要逐条重新放行、逐条验证 | 已落实（§12.15 `secret.grant_again`）：以前放行过、连接没变的，一次确认、一次验证一起重新放行；第一次放行的、退回接管以后要再放行的，逐条点名以后也能一起。绑定没有放宽 |
| 密钥放行 | 放行现在绑着 agent 的版本：agent 更新很频繁，每更新一次就要重新放行一次 | 以后单独评估要不要继续绑；M1 不动，更新以后可以一起重新放行 |

> A5 后续三项按协调人的分配记为 C1（名单代数）、C2（隔离区）、C3（结果未知复检）；它们和 C1「拉取与合并」、C2/C3「密钥」之间的接口由第二批集成人 D1 对齐。

## 7. 第一批之后

- 目录里每个操作的 `owner` 就是将来实现它的包（`B1 / B2 / B3 / B8 / C1–C5 / M2 / M3`）。处理函数统一由集成人注册到 `V/service/handlers.rs`；没注册之前调用得到 `not_implemented`，`system.describe` 里 `implemented: false`。
- 第二批新增模块（`adapter/host/`、`adapter/planner/`、`compose/`、`drift/`、`vendor/`、`secrets/`、`effects/`、`effective/`、`sync/`、`takeover/`、`git/{incoming,history,conflict}/`、`first_party/{codex,hermes}/`）的 `mod` 声明和 `include_str!` 登记都由集成人加。
- `Confirm::Always` 的操作（`secret.set`、`secret.grant`、`secret.grant_again`、`device.approve`、`device.confirm_recipient`、`recovery.create`、`merge_driver.register`、`adapter.install`、`adapter.trust`、`local.takeover`、`local.takeover_revert`）在服务层入口就拦掉不能确认的调用方。密钥值和恢复口令永远不作参数，由能确认的入口在本机收集。

## 8. 和计划不一样的地方

1. **`first_party/claude-code/` 做成数据目录**（清单 + 样例），由 `first_party/mod.rs` 编进来。Rust 模块名不能带连字符，这样 A2 也不用碰 `mod.rs`。
2. **A0 动了一点 `format_v1/`**：加了 `pub fn is_id` 和 `pub const GITATTRIBUTES`（原来是函数里的局部常量，行为不变）。A1 和 A5 都要用它们，提前放出来，A5 就不必改 A1 的目录。
3. **`Plan → Changeset` 的物化由 A0 做**（`V/adapter/transforms/mod.rs`），并负责片段记录和效果补算。A2 只写 `marked.rs`，A3 只认节点，两包不互相依赖。
4. **目录是 51 个操作**：终稿约 45 个，加了 `system.describe`、`system.version`、`repo.init`、`repo.join`（CLI 的 `init / join`）、计划接口表里的 `library.encrypt`，以及接管拆出的 `local.takeover_preview`、`local.takeover_revert`。后来又加了同步修复、`sync.held` 等，以及 §12.16 的四个预览；准确数字看 `system.describe`。
5. **工作区清单没改**：第一批不需要新依赖，`src/bin/continuo-v2.rs` 会被 Cargo 自动识别。`redact` 规则手写，没有引入正则库。
6. **A0 退出项 ⑧ 只做到接口层**：密钥只以 `SecretHandle` 出现、参数里不能带密钥值和确认、`secret.set` 必须本机确认；「换地址后未重批不流向新地址」的实际校验是 C3。
7. **A4 的签名改成 `ImportRequest` 结构**：生成首个布局需要用户主目录和布局 ID，原计划的接口没有；本轮又加了 `parent`。
8. **A5 的 staging 是 bare 仓 + linked worktree**，hooks 用 `core.hooksPath=/dev/null`，提交作者固定 `Continuo <continuo@continuo.invalid>`（不关联任何 GitHub 账号）。
9. **A6 改了 `continuo-cli/Cargo.toml`**：A6 节原说不用改。为了用伪终端真跑一次交互确认，加了 unix 开发依赖 `libc`；运行时依赖没变。
10. **效果闸门分在两处**：原计划是 A6 在导入和应用的 `prepare` 里都转 `blocked`。A4 已在 `import::commit` 里转，A6 不再重复，只管应用；回滚不套闸门，按真实效果授权，这样 apply 新建的文件也能回滚（要本机确认）。
11. **`sync.run` 不单独报 `RemoteChange`**：远端只能在 `repo.init` 时设，那时已经本机确认。C1 接正式远端时，按「远端变更即失效」重新批准。
12. **CLI 的导入分两步**：`import --preview` 看审核，`import --digest <预览摘要>` 才提交，提交始终绑定看过的那份预览。
13. **审查修订新增三份本机状态**（0.13）：`state/remote.toml`（批准的远端）、`state/targets.toml`（批准的落点）和 `state/import/pending.toml`（提交了但未完成的导入）。都不是缓存，要保留并复验；C1 和 C4 分别接手前两份，第三份随导入（B7）一起维护。
14. **审查修订改了 A4 和 A5 的接口**：`ImportRequest` 加 `layouts`；`Staging` 加 `with_host`、`with_guard`、`commit_with_local`、`push_exact`、`show`、`files`、`worktree_head`、`unreviewed`、`conflicts`、`validate_local`，`scan` 加 `Host`、`precommit_with`、`outgoing_with`。旧的 `precommit`、`outgoing`、`commit`、`push` 保留，等价于不带宿主信息。
15. **推送前的头格式错误也报 `scan_rejected`**（规则 `invalid_format_v1`），不再是单独的 `invalid_format_v1` 错误，和历史中间提交的报法一致。

**并行边界**：A1、A5 都要格式层的 ID 规则和属性模板（见 2）；A2、A3 都会去做意图到字节（见 3）；A3、A5、A6 都要锁（统一成服务层拿一把 `TxLock`，下游只收 `&TxLock`）；本机状态目录按包拆开；测试文件按包拆开；`v2_contract.rs` 的结构体字面量由集成人统一改。

## 9. 剩余风险

- **契约仍可能要改**（例如 `ResolvedMcp` 字段、结构化键的 Set/Remove），按规矩走集成人。
- **未持锁的外部写入者**：换掉或删除一个**已有**的节点时，写入器在锁内复核 `before` 到动手之间，没拿锁的外部程序（agent 自己、编辑器）仍可能插进来写，只能事后由回读和漂移检测发现（A3）。往空位上放新节点没有这个空档（§12.17）。
- **写到一半时目录被挪走**：能发现，并停在 `journal_pending`（§12.17），之后的写入都停着。把原来的目录放回去就接着恢复；放不回去，由人在 `local.recover`（接管和整批退回是 `local.takeover_revert`）里收掉，那个目录不再动（§12.39）。
- **删 Git 锁有很小的空档**（§12.16）：确认没有 Git 在检出目录里工作，到真的删掉锁文件之间，如果正好有新的 Git 起来，会删到它刚建的锁。名字里没有 `git`、自己写索引的程序，和在别处用 `--git-dir` 指过来的 Git，也看不见。只涉及 Continuo 自己的检出目录；换完以后逐个核对内容，写乱了会报错，不会当成已经换好。
- **解释器只按程序名字认**（§12.9 的 M5）：`python3`、`node` 这些靠名字。给解释器起了别的名字的软链，`-m` 又和模块名粘着写时（`~/bin/snake -mtool`），看不出它可能读知识库里的代码，变了不会问。用原来的名字就能认出来。以后可以多看一眼软链最后指向的程序名。
- **目录和非目录互换**：第一批全部阻断。现在登记过的技能目录和软链可以互换（§12.17），接管时和库里一致的现有技能也可以（§12.18）；来历不明的目录或链接由人确认以后才换（§12.40）；目录和普通文件互换照旧是 `Unknown` 效果、`blocked`。
- **断线那次操作的本地提交对象丢了**（例如手工清理过隔离区的 Git 对象）：隔离区的 `main` 指着一个读不出来的提交，同步、保存和 `sync.repair` 都做不了，§12.41 的几条出路也用不上。已经推送的内容不受影响，只能换个目录重新加入。旧版也是这样。
- **收尾那一瞬间远端又被改，堵不住**（§12.41）：加密和发布在删明文原件、清草稿之前，都再问一次远端有没有那个提交。问完到动手之间，如果有人正好强推，把那个提交从远端去掉，原件照样会删，远端也没有密文了。再多问一次只能把这段时间缩短。内容不会丢：密文提交还在本机知识库的 `main` 里，这台电脑能解开。碰上以后是这样的：
  - 看到的现象：同步一直报 `push_rejected`，说远端的历史接不上；条目照常能读、能保存，只是推不出去。先别清理或重新加入知识库，本机这份可能是唯一的一份。
  - 找回来：把本机的历史重新送回私有仓，不用强推。在别处克隆私有仓：`git clone <私有仓地址> 找回 && cd 找回`；取本机这份：`git fetch ~/.config/continuo/staging main`；合并：`git merge -m "找回加密提交" FETCH_HEAD`；最后 `git push origin HEAD:main`。之后点一次同步就恢复，后来存的内容也会推上去。别人在这期间推过别的，也照这样做。
  - 不要用 `git pull` 代替中间两步：它会把本机路径写进合并说明，下一次同步的检查会拒绝（`scan_rejected`）。合并时说同一条有冲突（对方改过那份明文），留密文、删明文，对方改的字以后在 App 里补进去。
  - 用例：`v2_net_lock` 的 `what_the_remote_lost_right_afterwards_is_still_here`。
- **非 Unix 平台**：直接阻断（A3、`ScopedView`）。
- **软链配置**：`CLAUDE.md` 是软链（my-hub、my-core 常见布置）时导入跳过、物化 `blocked`；`~/.config/continuo` 被 dotfiles 链出去时 `PathGuard` 拒绝。认链接和接管归 C5。
- **凭据规则既会漏也会误伤**：`redact` 和 A5 的扫描都按形状匹配，示例令牌、文档里的样例串会被拦；没覆盖到的格式会漏。用户手工 `git push` 不受这些保护。
- **`@导入` 探测故意多报**（代码块里的 `@xxx`、`@someone` 也算），第一批带 `@` 的常驻笔记都 apply 不了，C4 分级后放开（A2）。
- **TOML 里混用两种换行时，改一项会带动旁边几行**：改到的那一行和它后面的空行从 `\n` 变成 `\r\n`；新内容和后面某一行相同时，中间的行也会变。父表写成 `["m".q]`，给它旁边加一张子表时，这个表头会改写成 `[m.q]`。含义都不变（§12.33）。
- **追加块再删块不保证字节完全还原**：原文件末尾没有换行时，追加补的 `\n` 删块后仍在；回滚走备份，不受影响（A2）。
- **查路径没有时限**：判断连接会不会读到知识库时，要看它写的绝对路径通到哪里（§12.9 的 M5），只查有没有、是什么、软链指向哪里，不读内容。路径在一个已经断开、但还挂着的网络盘上时，系统可能一直不回答，这次操作和排在后面的写操作都要跟着等，直到系统自己放弃或者盘被卸载。已经卸载的盘只是「不存在」，不会卡。
- **checkout 的字节复验是事后发现**：staging 的 `info/attributes` 强制转换时，工作树先被写坏再报 `git_failed`（A5）。
- **App 的确认**：webview 只能发起，确认靠 Rust 弹的原生对话框，内容是核心算出的请求（§12.11）。能合成点击的程序（拿到辅助功能权限的程序、远程桌面）可以替人点「确认」，所以 App 的低风险确认和终端的 y 一样，只证明本机有人或有程序在答；高风险另要 macOS 验证机主。非 macOS 的 App 没有原生对话框，一律不确认。
- **参数名过滤**是辅助规则，以后的参数名不能含 `confirm` / `approv`。
- **导入后 apply 内容重复**：接管前块外原文仍在（§6，C5）；工作树手改不再被渲染（0.13 第 01 项）。
- **停在无法续做的导入上没有自动出路**：导入记录与 `main` 对不上（`main` 被别的写入者推过了它的提交），或活跃树落后 `main` 又没有记录时，导入、同步、应用都暂停，第一批只能手工处理（把 `main` 指回记录的提交，或核对后删记录）。界面化的恢复和放弃归 C1（§6）。
- **批准落点和批准远端是临时规则**：`state/targets.toml` 只认建布局的那次导入读的根；`state/remote.toml` 按 URL 和物理路径比对，同一路径下整个目录被换成另一个仓库发现不了（C1 按仓库身份绑定）。
- **`state/git` 清理仍按路径**：核验后按路径删除，都在锁内；持锁期间有人改写状态目录仍有窗口（§6，C1）。
- **终端的 y 只证明有个终端**：D1 已只认本会话的控制终端且在前台（§12.4），但自开伪终端的脚本（包括在终端里跑的 agent 会话）仍能回低风险确认（改文字、切布局、删除、还原）的 y。高风险确认不问 y，改由 macOS 验证机主（§12.11）。
- **macOS 验证证明的是机主，不是意图**（审查 B M3）：能远程操控这台 Mac 的桌面、又知道登录密码（或录了指纹）的人能通过验证；系统框只显示操作名、确认码、摘要第一行和高风险效果的种类计数（§12.12），人要自己核对确认码和终端或 App 里显示的一致。它信任 macOS 的 LocalAuthentication 本身。非 macOS 上没有这一步，高风险一律不能确认，只能到 Mac 上做。
- **系统验证的次数限制只防反复弹框，不是权限**（§12.11）：次数记在本机的 `state/owner-checks.json`。以你的身份运行的程序能改或删掉这个文件，也能不经过 Continuo 自己弹出系统验证框，这两样都拦不住；验证本身仍要本人通过。反过来，程序故意弹三次又取消，也能让你等 5 分钟才能做高风险操作；到期只放行一次，它一直抢，你就一直等。所以提示里写的是先找出并停掉那个程序，不要为了解除限制去通过它弹的框。低风险操作不受影响。等待时间按开机以来的时间算，改系统时钟没有用；重启以后分不清关机了多久，按开机满 5 分钟算到期。
- **装了几份 agent 时，认的可能不是正在用的那一份**（§12.27、§12.30）：Continuo 不看 PATH，只找三处。平时用的在 nvm 里（比如 3.5.0），而 Homebrew 或全局 npm 里还留着一份旧的（比如 2.0.1），认到的就是旧的那份，按旧版本的格式写。写之前显示的版本是它认到的版本，对不上就在 `~/.local/bin` 放一个指向正在用的那份的链接，那里最先找。
- **页面上的版本可能是旧的，写入不受影响**（§12.27）：两种情况看不出程序换了版本，只读的页面和命令会一直用记住的答案，直到有一次写入或同步重新问到：一是编译出来的转发程序（aqua、proto 这类，自己是可执行文件，真正启动哪一版写在别的文件里），二是直接改了 `~/.hermes/hermes-agent` 里的代码，没有提交，也没动那几个版本文件。会写的操作从不用记住的答案，每次都现问。
- **写入前最后那一段看不出转发程序换了版本**（§12.27）：会写的操作问完版本才去拿锁，拿到以后核对的是文件。转发程序、普通脚本和不是 Git 目录的 Hermes，真正的代码可能在别处；正好在问完之后、写完之前换掉它，这一次会照刚问到的版本写。平时这一段不到一秒，别的操作占着锁时最多十来秒。下一次同步会按新版本判断。
- **agent 的程序自己脱离进程组以后停不掉**（§12.27）：问版本超时或取消时，停掉的是整个进程组。程序启动的子进程要是自己另开了会话或进程组（比如 `setsid`），就不在里面，会一直跑到自己结束。它拿不到本机锁，也不影响这次的结果：算没答上来。
- **远端刚加进来的 agent 晚一轮才问版本**（§12.27）：同步问这台电脑正在用的、离开布局后还留着内容的，和当前布局里的 agent。这一轮刚取回的布局里多了一家时，它的版本这一轮算没问到。新落点本来就要人先应用或接管，这一轮不会写它。
- **测试构建带替身**：`cargo test` 编出的 `target/debug/continuo` 带 `owner::testing` 替身（默认拒绝，设了 `CONTINUO_TEST_OWNER_AUTH=pass` 才放行）。它只是调试产物：`cargo build` 会重新编出不带替身的版本，release 构建带上替身无法编译（§12.11）。不要把测试编出的二进制当工具用。它能认出来：`system.version` 的 `owner_auth` 是 `test-double`（普通构建是 `macos`，非 macOS 是 `unavailable`），CLI 第一次确认前在 stderr 打一行警告（§12.12）。
- **确认文本是转义过的**（§12.12）：名字里的控制字符、换行、方向和不可见字符都显示成 `\x1b`、`\n`、`\u{202e}` 这样的转义，过长截断。看起来怪的名字就是名字本身怪，不要当成 Continuo 自己的提示。预览和列表这类读接口（如 `sync.held`、接管预览）的 JSON 仍是原文，网页按文本显示，不是确认面。
- **GitHub 仓库的身份每次都重新核实**：按仓库 ID 批准的远端，每次取回和推送前都用 `gh` 查一遍，查不成就不取回、不应用、不推送，也不沿用上一次的结论。`details.reason` 说明原因：`remote_unreachable`（连不上、超时、限流或 GitHub 出错，`git_failed`，稍后重试）、`remote_unverified`（回答无法识别，`git_failed`；没有 HTTP 状态、也看不出是连接失败的都算这一类）、`github_cli_missing`（没有找到能用的 `gh`，`blocked`，去安装）、`github_login`（没登录或登录失效，`blocked`，去登录）、`repository_not_visible`（仓库不存在，或当前账号看不到，`blocked`）。变成公开或换了 ID 仍是 `blocked`。批准时查不到、由人声明是私有仓的远端没有 ID 可比，只在 `gh` 明确说它是公开仓或给出了 ID 时停下，其余情况由后面的 Git 访问决定成败。请人声明时，确认文本写出查不到的原因。
- **到哪里找 `git` 和 `gh`**：都由 `V/programs.rs` 找，不要直接写程序名去起。先按 PATH，再看 `/opt/homebrew/bin`、`/usr/local/bin`、`/usr/bin`，因为从 Finder 打开的 App 和 launchd 任务的 PATH 里只有系统目录。不启动登录 shell，不读 shell 配置。找到后用绝对路径起，子进程的 PATH 带上同样的目录，写成 `!gh …` 的 Git 凭据助手也就找得到。程序、它所在的目录、链接指向的目录，必须属于本人或 root，别人不能写；不合格的跳过，接着找下一处。macOS 的 `admin` 组可写不算别人，Homebrew 的目录就是这样。
- **读操作会排队**（等 agent 说版本不算，那时不占锁）：`library.list / read / preview`、`adapter.list`、`sync.held`、`compose.preview`、`layout.list / vars / preview_switch / preview_vars`、`local.plan / status / rollback_preview / reclaim_preview / takeover_preview / takeover_revert_preview` 要拿全机唯一的独占锁，同时发起时一个接一个跑，负载高时后面的要等几秒。下一条列出的操作联网时也拿着这把锁，这期间打开布局页、知识库页和本机应用页一样要等，最多 10 秒后报 `busy`；平常的同步不会这样。读之间共享锁暂不做：很多写入函数靠 `&TxLock` 证明自己是唯一的写入者，要逐个核对。
- **联网时持数据锁的操作**：`sync.run` 联网时不持 `TxLock`（见下一条）。冻结项的 `sync.decide` 不联网，只拿数据锁，和一轮同步的联网部分可以同时进行。源冲突的 `sync.resolve` 不同，它拿两把锁，并且持着数据锁核对远端、推送；这一轮不拆。仍然全程持锁的有 `repo.remote`、`repo.join`、`sync.resolve`、`sync.rebuild`、`sync.repair`、`import.batch_commit`，以及发布或删除密钥、申请或批准或撤销设备、建恢复口令、`library.encrypt`。它们先写待发布记录或改写基线和 `main`，再提交、推送、收尾，中间不能插进别的提交。单条 git 命令最长 60 秒（问远端头 20 秒），网络慢时读操作会等满 10 秒后报 `busy`。上次的发布（加密、密钥、设备、恢复口令、批量导入）推送时断了，`sync.run` 会先持锁核对并了结它（§12.41），这是它唯一持锁联网的情况。`recovery.create` 请人输入口令之前那次取回（§12.23）也拿两把锁，问口令时两把都放开。`vendor.update` 不联系知识库的私有仓，只拿数据锁，不等同步；没有预览过就直接更新时，会持着数据锁下载。`vendor.add` 同样。
- **`sync.run` 的五步**（`service/round_ops.rs`，全程持轮次锁）：①持数据锁，恢复、前置检查，记下已批准的远端和可信基线；②不持锁，核实仓库身份、问远端头、把新提交取到 `refs/continuo/fetched`，有新提交时再核实一次身份和远端头，变了就丢弃；③持数据锁（等锁超过 3 秒就放开锁，回到②末尾再核实一次，连续三次都等太久则报 `busy`）、不联网，按这时的本机头和基线重新判断，合并、应用，定下要推的提交；④不持锁，再问远端头、核实身份，核对本机 Git 设置，紧接着推送 `<提交号>^{commit}`，并用 `--force-with-lease=refs/heads/main:<基线>`（首推为空）让推送自己核对旧值；⑤持数据锁，把基线推进到推送的那个提交。②期间基线或批准变了 → `plan_changed`；③④之间远端被推进、倒退、删除或抢先新建 → `push_rejected`，远端保持原样，下一轮再判断。Git 的回报要正好是这一个来源、目标的一条更新才算数，否则去查远端头，不直接写基线。推送已经开始、又没得到明确回答的（取消、超时、断线），查到已推才算推了，其余一律报 `details.publication = "unknown"`，因为远端可能收完了还没移动 `main`，下一轮从远端头认出来，不重推；只有推送没开始或远端明确拒绝才报 `not_published`。`sync.resolve` 同样。
- **传输进程和轮次锁**：和远端通信的 Git 由一段很短的 `/bin/sh` 看护启动。看护进程拿着 `sync-round.lock` 的描述符等 Git 结束，Git 和它启动的程序（HTTP、ssh、凭据程序）都拿不到；数据锁从不外传。服务活着时照旧在回收子进程后显式解锁；服务被杀后，锁随 Git 结束而放开，比原时限多 5 秒还没结束，看护就清理整个传输进程组并放开锁。Git 自己也带同样的时限（`/usr/bin/perl` 在启动它之前设好闹钟；HTTP 的下级程序另有同样长的无数据时限），服务和看护都被强杀时它到点自己结束，这段时间锁已经放开。传输途中新启动的凭据缓存进程不占锁，正常结束时留着，只有到时限或 Git 被信号终止时随进程组一起清掉；用户原本就在跑的不在这个组里，不受影响。`gh` 不继承，它和 Git 共用同一套有上限的执行：边跑边读输出，读到结尾也算在 10 秒里，超时清理整个进程组；没有剩余时间或已取消时不启动。
- **Git 设置**：每次问远端头之前和推送之前，读全部作用域的 `url.*`、`remote.<批准的地址>.*`、`http.*` 和 `core.sshCommand`。推送地址只能有一个并且等于批准的地址；指向别处的 `url`、`pushurl`、`vcs`、`insteadOf`、`pushInsteadOf`，写在 staging 里的代理或 ssh 命令，以及给网络地址指定的 `uploadpack`、`receivepack`，都报 `blocked`，`details.reason = "git_settings"`，`details.setting` 是设置名。用户自己全局配置里的代理和 ssh 命令照用。
- **一轮的联网时限**：②和④合计，人发起的 90 秒，后台的 30 秒；推送没有回应或被取消时另给 15 秒查结果。问远端头单次最长 20 秒，查 GitHub 身份单次最长 10 秒，所以远端一开始就不响应时，一轮约 30 秒结束，轮次锁随之放开。后台 30 秒取不完的大更新要由人点一次同步。
- **后台轮次不挡人**：第③步拿不到数据锁就放弃这一轮（`busy`，什么都没改）；第⑤步推送已经完成，每 0.1 秒看一眼锁是否空闲，不进排队，最多 60 秒。
- **中断后不需要额外记录**：取回后中断，只多一个引用；合并后中断，下一轮推送 `main`；推送以后拿不到锁，人发起的和后台的都接着等，最多 60 秒（`round_ops::RECORD`）：没记下之前 `secret.list` 全是 `unknown`，放行不了密钥。这时轮次锁还在手里，要联网的写操作都进不来，占着锁的只能是本机的事。推送后没记上（中断，或等满 60 秒，返回里的 `recorded: false`），下一轮从远端头补记，不重推。补记之前 `sync.status` 的 `unpushed` 会偏大，不会偏小。
- **同步还没实际验证过的情形**：磁盘写满、断电、按生产默认时限（等锁 10 秒和 60 秒，联网 90 秒和 30 秒）完整跑一遍。用例用的是缩短或放长的时限；真实 GitHub 和真实 SSH 也没有跑过。
- **等人输入时不持锁**：确认框、macOS 验证（`repo.join` 的两次核对也是）和密钥、口令的输入窗口（§12.23）打开时，数据锁和轮次锁都是放开的。
- **核对规则的编号**（`crates/continuo-core/build/rules.rs`）：`build.rs` 把 `continuo-core` 的全部源码、两份 `Cargo.lock`（工作区和 App 各一份）、功能开关一起算成摘要，编进程序，`state/checked.json` 用它认「是不是同一套规则」。不用手工改版本号，没提交的改动也算。核心代码以后从包外面 `include_str!` 新文件时，要加进 `CODE`。CI 的 `desktop-native` 比对编出来的 App 和命令行里的编号。剩下的空档：编译进行到一半时又改了源码，那一次编出来的程序可能带着改动前的编号，再编一次就对了。
- **本机 Git 对象坏了**：应用这一步读不到这个提交的对象时，`sync.run` 和 `sync.resolve` 整个报 `git_failed`，`details.reason = "local_git"`，`details.received` 说明取回的改动有没有合进来；不再返回成功、只在 `apply.error` 里提。
- **对象文件里装着另一个合法对象**：有人把 A 的对象文件换成 B 的内容，`git cat-file` 会把 B 当作 A 交出来，Git 读的时候不重算哈希，Continuo 也发现不了。直接跑 `git cat-file` 也一样。要防就得读到内容后自己算一次对象哈希，M1 不做。
- **原地改写 `packed-refs`**：一次调用进行中，有人不换文件、直接改写它，大小不变、又在同一秒内，这次调用可能读到旧的 `main`，下一次调用就读到新的。Git 自己总是写新文件再改名，不会碰到。
- **不拿锁的读操作**（`sync.status`、`sync.check` 等；`local.receipts` 除外，它读到一半有人写过就重读，见 §12.16 的「回滚」）与写入同时进行时，几个字段可能来自写之前和写之后，或返回 `blocked`、`external_change` 一类的错误，写完后再读一次即可。
- **被旧版本自动写过的落点认成已开始**（§12.31）：没有提示，要人自己看。可以改成在页面提示一次，并能把那几次自动写入撤回。
- **已退回的落点，有两处没说它已退回**：确认框里回滚、处理手改的摘要不提；重新应用写的是库里最新的内容，不是退回时的，摘要也没有写明这一点。
- **`out/held` 里的副本多出 `.DS_Store`**：整批退回和 `edited_copies` 不算它，其他读固定副本的地方仍严格核对，会当成被改过而停下。
- **拆成两段的密钥找不出来**（§12.32）：放行过的密钥，被人拆成两段字符串分别写在文件里（例如两个请求头各一半，靠别的程序拼起来），Continuo 在原文里找不到它，会当作已经没有，新读者能读到这两段。编码过的（base64、另行加密）也一样。只有人故意这样写才会发生；拿不准就去服务那边换一个新密钥。用 TOML 或 YAML 的续行写成两行、再整条注释掉的，找得到；只有断行的地方密钥自己正好是 `#` 开头时找不到，那个 `#` 会被当成注释符号跳过。
- **Continuo 还没见过的新值找不出来**（§12.32）：人在 `secret.set` 之前就把新值手写进了文件，这时本机和知识库里都没有它，状态和新读者的检查都看不到；`secret.set` 以后就找得到。没发布又 `secret.set` 了一次的，只认得最后存的那个。换密钥时先 `secret.set`，再改文件。
- **同一个密钥里，空格一处写成 `%20`、一处写成 `+`，找不出来**（§12.32）：密钥自己要有两个以上的空格，又被人写进地址、两种写法混着用，才会碰到。只用其中一种的找得到。
- **共用技能目录只看权限位**（§12.34）：真实目录用访问控制列表（ACL）放开给别人写，或上层的 `~/.claude` 是 0777，仍然会认。
- **停用真实目录那个落点，共用它的另一个也停**（§12.34）：停用的落点不写，那个目录就没有落点在写。启用后恢复。
- **有一种一处写不了会拖住整台电脑**：目录或文件用访问控制列表（ACL）禁止删除时，事先看不出来。写到那里失败以后，连自己的临时文件也删不掉，这次写入就停在中间（`journal_pending`），别的落点也不更新。文件都没变，报错和 `sync.status` 的 `last_error` 说得出是哪个文件；权限改好以后，下一轮自己收好、补齐。只读的目录、锁定的文件、硬链接都只停那一处（§12.42）。
- **换到目录是软链的布局，刚换完没有提示**：要等来了新内容，才说这个目录是一个链接、不顺着它读写。不会写错地方，只是说得晚。
- **退回和回滚不还原修改时间**：内容、权限和链接文字都还原，重写过的文件和目录的修改时间、文件号是新的。

## 10. B1 格式与组合

### C1 按项合并

`format_v1::merge_list(path: &str, base: &str, left: &str, right: &str) -> crate::Result<String>`。只收仓根相对的 `sets/<id>.toml` 和 `skills.d/<id>.toml`。解析后调用 M0 的 `Set::merge` 或 `SkillMetadata::merge`（三个 `&Self`，返回 `crate::Result<Self>`）和 `canonical_toml()`。两端并发创建同一文件时基线传空串。文件缺失和空文件不同，整文件删改冲突由 C1 先拦。返回错误时保留三版，不写冲突标记。成功后仍需整树复验和效果审核。

### B9 离线快照校验

```rust
// crate::format_v1
pub trait SnapshotVerifier {
    fn verify(&self, root: &Path, paths: &BTreeSet<String>)
        -> crate::Result<BTreeMap<String, SnapshotFile>>;
}
pub struct SnapshotFile {
    pub sha256: [u8; 32],
    pub executable: bool,
    pub len: u64,
}
```

`root` 是隔离仓根，`paths` 只含全量 `vendor/` 实体（锁、快照、存储分片），已经拒绝软链、特殊文件及嵌套 Git 元数据。输入、输出键都用仓根相对路径。实现须离线核对锁、全部变体、归属、执行位、二进制审核、分片及拼回后的摘要，任何缺项都返回错误。输出是按原文件路径索引的逻辑清单，不含锁、分片；库计算删除前摘要时另加锁和同 ID 安装元数据。校验不下载、不写副本、不授予执行权。

`format_v1::validate_with(root, local, &verifier)` 供 B9 联调。原有 `validate(root, local)`（含预提交、推前逐树扫描、布局和库校验）统一使用 `format_v1::SNAPSHOTS`。B9（`47b4e9d`）已把该常量指向 `crate::v2::vendor::Verifier`：逐变体核对真实检出、来源锁、归属、执行位、二进制审核，超过 50 MB 的文件按分片存储并在核验时流式拼回；拒绝分块的 `UnchunkedSnapshots` 仍导出，只供测试对照。

### B2、B3、C4 与 D1 接线

- D1 在 `V/mod.rs` 登记 `pub mod compose;`。登记前 `tests/v2_b1.rs` 用 `#[path]` 直接编译 `V/compose/mod.rs`，登记后可改成 `use continuo_core::v2::compose;`。没有更改服务注册表或既有单目标处理函数。
- `Library::reviewed(&BTreeMap<String, RepoEntry>) -> Result<Reviewed<'_>>` 接收宿主从已批准提交或生效清单取得的**完整**相对路径、原字节摘要和执行位。不得现场扫描活跃树当作批准依据。当前要求传入的库是一份干净的已核验检出或隔离副本。清单不符、文件手改、包内新增未审核文件都暂停。C4 有冻结项时必须给对应的已批准版本。B9 联调用 `reviewed_with(entries, &verifier)`。
- `compose::resolve(view: &Reviewed<'_>, target: ResolvedTarget, project: Option<&str>, vars: &BTreeMap<String, String>) -> Result<Composition>`。B2 先定落点、装法、人格、非敏感变量和通过清单校验的落点选项，五类资源留空。普通落点传 `None`。项目落点传项目自己的目标目录和补充组合 ID，检查三层冲突，只输出项目增量。依赖先于使用者，按声明顺序深度优先。跨层冲突阻断本次解析。
- `Composition.target` 是组合结果。调用适配器前 B3 仍须按可信清单过滤 `x`、把密钥引用转为句柄，执行入口中的 `skill_dir` 由宿主解析到批准副本。HTTP 同服务按规范化协议、主机、端口和路径判断，比较请求头和查询参数绑定的密钥引用；stdio 按程序、参数和工作目录判断。B1 不接触密钥值，不授予写入或执行权限。
- `Composition.origins` 按层保留所有引用（含重复和依赖），`sources(kind, id)` 可反查组合、层、摘要和直接依赖方。`on_demand_paths` 保留按需文字的项目 glob，当前 `ResolvedOnDemand` 没有对应字段，建议 D1 增加默认空的 `paths: Vec<String>` 以便交给适配器。无原生支持时降为按需提示。预算按 Unicode 字符计常驻正文和每条 `标题: 触发语\n`，两者合计除四向上取整估算 token，不计手动或按需正文，实际渲染预算由适配器核算。
- `Library::skill_metadata(id)` 读取可选安装清单，`put_skill_metadata(id, &meta)` 生成单文件变更。`Reviewed::previous(kind, id)` 算逻辑条目摘要，`previous_secret(id)` 只用密文或虚拟记录。`rename_id(parent, kind, id, new_id)`、`delete(parent, kind, id, expected)` 各返回一个 `RepoChangeset`，含旧 ID 删除标记、所有相关文件和引用。仍被依赖的技能、共用组合和在用人格不能直接删除。改 ID 后提示核对仓外本机选择与覆盖，README 由 C1 重建。删除与改名都须由服务层按实际效果授权，锁内复算，交 A5 扫描和提交。
- 整文件密文的编辑要由 C2 联动清单，分片技能安装要由 B9 提供已核验副本，缺少这两项时对应操作返回 `blocked`。本节无新增依赖，§6 没有单独分给 B1 的待办。

## 11. B3 适配器宿主与共享资源规划

原为 B3 另写的 `docs/m1-interfaces-b3.md`，第二批集成时并入本节。代码真源在 `crates/continuo-core/src/v2/adapter/{manifest/,transforms/,host/,planner/}`，B4–B6 三份第一方清单按本节编写。11.6 的接线建议由 D1 处理。

### 11.1 模块总览（`V/adapter/`）

| 模块 | 职责 | 主要公开 API |
|---|---|---|
| `V/adapter/manifest/` | 独立清单 API、清单解析校验、版本变体选择、`targets.x.<agent>` / `mcp.x.<agent>` 校验、`DeclarativeAdapter` | `ADAPTER_API`、`validate`、`validate_target_extension`、`validate_mcp_extension`、`load`、`DeclarativeAdapter`、`version::{Version, VersionReq}`、`extension::{ExtensionSchema, ExtensionField, ExtensionType}` |
| `V/adapter/transforms/` | 内置纯变换与物化器（`MarkedBlock` + `StructKey` + MCP 编解码） | `marked::{START, END, extract, splice}`、`structured::{parse_pointer, encode_pointer, canonical_digest, parse_document, extract, apply, serialize_document}`、`mcp::{McpCodec, StdioFields, HttpFields, SecretStyle, EncodedMcp, DecodedMcp, merge_entry_preserving_unknown, mcp_effects, find_secret_handles}`、`materialize`、`fragment_sha256`、`changeset`、`derive_effects`、`check_owned`、`fragment_effects` |
| `V/adapter/host/` | 适配器宿主：插件注册与哈希钉住、缺插件 / 未知版本只读策略、导入和渲染前字段过滤与密钥句柄替换 | `AdapterHost`、`AdapterStatus`、`HostView`、`MemNode`、`SecretLedger`、`SecretRecord`、`SecretBytes`、`HostImportResult`、`HostRenderResult`、`filter::{filter_structured_file, sanitize_mcp_fields, sanitize_url_string, is_symbolic_ref}` |
| `V/adapter/planner/` | 共享资源规划器：按物理路径（解析父目录软链）和片段 locator 归并多落点计划、展开 Copy 技能并校验摘要、阻断装法/内容冲突、识别读者扩大并报告 `VisibilityExpansion` | `TargetPlan`、`KnownReader`、`PhysicalPaths`、`PlanConflict`、`MergedPlan`、`MergeOutcome`、`plan`、`inspect` |


### 11.2 独立清单 API（Adapter API 1）—— B4 / B5 / B6 编写指南

#### 11.2.1 顶层与各节 Schema

```toml
# 必填外层标识（格式 v1 第 7 节只检查这三项，其余由本清单 API 校验）
id   = "codex"                  # format-1 ID，必填
name = "Codex"                  # 非空字符串，必填
api  = 1                        # 必须为 1；其他正整数 → blocked；<=0/非整数 → invalid_params

# 可选版本与排除规则
supported_versions = ">=0.100, <1.0"  # 可选 semver 范围；不匹配或无法解析 → 自动降为只读
tried_version      = "0.177.4"        # 可选；用真程序试过的最新版本，要在上面的范围里，否则 invalid_params
require_version    = false            # 默认 false；true 时 version = None 也只读
exclude            = ["auth.json", "sessions", "memories", ".env"]  # 自动加入所有 instance.home 的 PathScope.exclude

[detect]                        # 必填（禁止 binary / version / home_env，出现即 blocked）
home                = "~/.codex"      # 必填，必须以 ~/ 开头
profiles_dir        = "profiles"      # 可选（Hermes）：扫描 <root>/profiles/<id>/ 作为具名 profile
profile_file_suffix = ".config.toml"  # 可选（Codex）：扫描 <root>/<id>.config.toml 作为具名 profile
# 可选（Claude Code）：默认扫描时，HOME 第一层里还有哪些目录是配置根。marks 有一个才列；
# used 是 agent 用这个根启动时自己写的文件，有一个才算在用；others 是别的工具常用的名字（单个小写词）
siblings = { prefix = ".claude-", marks = ["CLAUDE.md", ".claude.json"], used = [".claude.json"], others = ["mem"] }

[profiles]                      # 可选（Hermes 等目录式 profile）
dir = "profiles/{native_profile}"     # 必填含 {native_profile}；缺 profile 时 {profile_root} = {home}

[instructions]                  # 必填：常驻指令
file            = "AGENTS.md"         # 支持相对路径、{home}/…、{profile_root}/…；禁 ..
transform       = "marked_block"      # marked_block | toml_string_key（后者必填 key）
# key           = "/developer_instructions"
scope           = "shared"            # format-1 ID（user / shared / profile）
include_persona = false               # 默认 false；true 时把 Persona 层 always 一并渲染进指令文件（Claude / Hermes 用 true，Codex 共享 AGENTS.md 用 false）
import_id       = "codex-instructions"# format-1 ID，最长 56 字符
effects         = ["bang_command", "at_import"] # 可选效果探测器

[persona]                       # 可选：独立人格指令（Codex 写 <profile>.config.toml）
file      = "{native_profile}.config.toml"
transform = "toml_string_key"         # toml_string_key | marked_block
key       = "/developer_instructions" # toml_string_key 必填
scope     = "profile"                 # 默认 profile
import_id = "codex-persona"           # 可选，默认 <id>-persona
effects   = []

[on_demand]                     # 可选：按需文字渲染策略
common_mode  = "skill"                # skill（生成 SKILL.md，无 [skills] 时自动降级为 index）| index
persona_mode = "index"                # 默认 index（不污染共享技能根）| skill（Claude / Hermes 独立技能根可选）

[skills]                        # 可选：技能目录
writes           = ["~/.agents/skills"]                # 至少一项；支持相对路径、{home}/…、{profile_root}/…、~/…
reads            = ["~/.agents/skills", "{home}/skills"] # 省略时等于 writes
scope            = "shared"                            # 默认 user；shared 时人格技能会报 VisibilityExpansion
ignore           = [".system", ".curator_*"]           # 名称或 * 通配，导入时标 SkipReason::OtherTool
bundled_manifest = ".bundled_manifest"                 # 可选（Hermes）：内列技能名标 OtherTool
categories       = false                               # true 时支持 <skills>/<category>/<skill>/SKILL.md（Hermes）
install_modes    = ["symlink", "copy"]                 # 默认两者均支持

[mcp]                           # 可选：MCP 局部合并
file              = "{home}/.claude.json"  # 支持相对路径、{home}/…、{profile_root}/…、~/…
default_root_file = "~/.claude.json"       # 可选（Claude Code）：仅当 instance.home == <user_home>/<detect.home> 时选用
transform         = "json_pointer_merge"   # json_pointer_merge | toml_table_merge | yaml_block_merge
table             = "mcpServers"           # 顶层表键名（mcpServers 或 mcp_servers）
scope             = "user"                 # user / shared / profile；shared 时人格 MCP 报 VisibilityExpansion
type_field        = "type"                 # 可选（Claude Code 写 "type": "http"|"stdio"）
default_enabled   = false                  # 可选（Hermes 设 true，默认写 enabled: true）
secret_style      = "dollar_brace"         # dollar_brace（${VAR}）| env_key（Codex）| handle

[mcp.stdio]
command  = "command"
args     = "args"
env      = "env"                # 可选
env_vars = "env_vars"           # 可选（Codex）
cwd      = "cwd"                # 可选（缺省时若 MCP 带 cwd 会产生 Blocked 降级）

[mcp.http]
url         = "url"
headers     = "headers"         # 可选（Claude / Hermes 用 headers，Codex 可用 http_headers）
headers_env = "env_http_headers"# 可选（Codex）
bearer_env  = "bearer_token_env_var" # 可选（Codex）

# 扩展字段声明：仅允许安全、可移植选项；禁止命令/脚本/钩子/权限/信任/密钥/确认类键名
[x.target.skills_mode]
type    = "string"              # string | integer | boolean | string_array
default = "directory"           # 可选，须符合类型与约束
enum    = ["directory", "external_dirs"] # 仅 string 可用

[x.mcp.startup_timeout_sec]
type    = "integer"
min     = 1                     # 仅 integer 可用
max     = 600
default = 30

# 按版本选择变体（按清单声明顺序，命中第一条生效）
[[variants]]
version   = "<0.150"            # 逗号分隔 AND 子句：支持 =, ==, !=, <, <=, >, >=
read_only = false               # 可选；true 时该版本区间强制只读
[variants.skills]
writes = ["{home}/skills"]
reads  = ["{home}/skills"]
scope  = "shared"
```

#### 11.2.2 路径模板规则

- `<rel>`、`{home}/<rel>`：落在 `instance.home` 下。
- `{profile_root}/<rel>`：当 `instance.native_profile = None` 时落在 `instance.home/<rel>`；当 `Some(p)` 且声明了 `[profiles] dir = "profiles/{native_profile}"` 时落在 `instance.home/profiles/<p>/<rel>`。
- `~/<rel>`：落在 `user_home/<rel>`（由 `AdapterHost` 通过 `DeclarativeAdapter::with_user_home` 传入，单测未传时按 `detect.home` 深度从 `instance.home` 推算）。
- 模板中禁止 `..`、`\`、绝对路径 `/` 和未定义占位符；`{native_profile}` 必须是合法 format-1 ID。

#### 11.2.3 三家第一方清单要点速查（B4 / B5 / B6）

- **B4 Claude Code**：
  - `instructions`: `file = "CLAUDE.md"`, `transform = "marked_block"`, `include_persona = true`, `effects = ["bang_command", "at_import"]`
  - `on_demand`: `common_mode = "skill"`, `persona_mode = "skill"`（各配置根独立）或 `"index"`
  - `skills`: `writes = ["skills"]`, `scope = "user"`
  - `mcp`: `file = "{home}/.claude.json"`, `default_root_file = "~/.claude.json"`, `transform = "json_pointer_merge"`, `table = "mcpServers"`, `type_field = "type"`, `secret_style = "dollar_brace"`
  - `exclude`: `["projects", ".credentials.json", "history.jsonl", "sessions"]`
- **B5 Codex**：
  - `detect`: `home = "~/.codex"`, `profile_file_suffix = ".config.toml"`
  - `instructions`: `file = "AGENTS.md"`, `transform = "marked_block"`, `scope = "shared"`, `include_persona = false`（人格绝不写进全局 `AGENTS.md`）
  - `persona`: `file = "{native_profile}.config.toml"`, `transform = "toml_string_key"`, `key = "/developer_instructions"`, `scope = "profile"`
  - `on_demand`: `common_mode = "skill"`, `persona_mode = "index"`
  - `skills`: `writes = ["~/.agents/skills"]`, `reads = ["~/.agents/skills", "{home}/skills"]`, `scope = "shared"`, `ignore = [".system"]`
  - `mcp`: `file = "config.toml"`, `transform = "toml_table_merge"`, `table = "mcp_servers"`, `scope = "shared"`, `secret_style = "env_key"`, `stdio = { command, args, env, env_vars, cwd }`, `http = { url, headers = "http_headers", headers_env = "env_http_headers", bearer_env = "bearer_token_env_var" }`
  - `x.mcp`: `startup_timeout_sec`（integer）、`enabled`（boolean）等
  - `exclude`: `["auth.json", "sessions", "memories_1.sqlite", "history.jsonl"]`
- **B6 Hermes**：
  - `detect`: `home = "~/.hermes"`, `profiles_dir = "profiles"`
  - `profiles`: `dir = "profiles/{native_profile}"`
  - `instructions`: `file = "{profile_root}/SOUL.md"`, `transform = "marked_block"`, `scope = "profile"`, `include_persona = true`
  - `skills`: `writes = ["{profile_root}/skills"]`, `scope = "profile"`, `categories = true`, `bundled_manifest = ".bundled_manifest"`, `ignore = [".curator_*", ".bundled_manifest"]`
  - `mcp`: `file = "{profile_root}/config.yaml"`, `transform = "yaml_block_merge"`, `table = "mcp_servers"`, `scope = "profile"`, `default_enabled = true`, `secret_style = "dollar_brace"`
  - `exclude`: `["memories", "sessions", "auth.json", ".env"]`（自动记忆零读写）


### 11.3 宿主过滤与句柄替换（`V/adapter/host/`）

#### 11.3.1 导入路径（`HostView` + `AdapterHost::import`）

1. `AdapterHost::scope(&instance)` 从清单生成 `InstanceScope { read, write, fields }`。
2. 磁盘上使用 `HostView::open(&scope.read, &scope.fields)`（Unix 固定根句柄 `openat(O_NOFOLLOW)`，按请求路径和真实物理路径双重匹配 `FieldRule`，满足审查第 19 项）；纯单测使用 `HostView::from_memory(&scope.read, &scope.fields, nodes)`。
3. **带 `FieldRule` 的结构化文件**：
   - 宿主先解析为 JSON/TOML/YAML，只保留匹配 `FieldRule.portable`（支持 `*` 通配，例如 `/mcpServers/*/url`）的字段，丢弃 `oauthAccount`、`projects` 等非可移植字段并记录受管对象内被剥离的未知键名。
   - 再对匹配 `FieldRule.secret` 的字段做句柄替换。读取 agent 文件时，除了已知凭据，认不出来的请求头、环境变量和网址查询值也先换成代号。即使放行到了 `X-Team` 这样的名字，适配器也看不到密钥值。普通读取保留已有的符号引用和 `Bearer ` 前缀。批量导入时另查字面占位符，见 §12.24。
   - 核对本机改动（包括待移除的连接）时，宿主私下比对人选过明文的设置。还没放行或已经收回的密钥按引用比，已放行的要核对放行记录、受管内容摘要和文件权限。适配器看见的临时代号不参与这次比对。
   - 最后做纵深全树 `redact::suspect` 扫描，确保任何疑似凭据都不会原样流给适配器；序列化回原格式字节再交由 `Adapter::import` 读取。
4. **无 `FieldRule` 的普通文件**：与 `ScopedView` 一致，命中 `redact::suspect` 直接 `Code::Blocked`。
5. `AdapterHost::import` 负责把宿主记录的被剥离字段回填到 `ImportItem.untranslatable`，并断言整个 `ImportSet` 序列化结果不含任何已捕获密钥原值。

#### 11.3.2 渲染路径（`AdapterHost::sanitize_target` + `AdapterHost::render`）

1. 缺插件：`AdapterHost::resolve` 返回 `AdapterStatus::Missing`，`AdapterHost::render` 返回带 `Support::Blocked` 和 `EffectKind::Unknown` 的空计划，零写入。
2. 版本认不出，或不在 `supported_versions` 里：`AdapterHost::prepare_instance` 强制 `instance.read_only = true`，写范围为空，`render` 报 `Blocked` + `EffectKind::Unknown`，导入仍可正常只读运行。
3. 哈希钉住：`AdapterHost::register_trusted(manifest_text, "sha256:<HEX>")` 校验 SHA-256，不符拒绝（`Code::Blocked`）。
4. 渲染前净化：`AdapterHost::sanitize_target` 先用清单校验 `target.extension`（拒绝未知选项、密钥引用、疑似凭据、本机绝对路径），再筛查常驻/按需笔记，最后过滤 `ResolvedMcp.fields` 只留可移植键与清单声明的 `x.<agent>` 键、把任何原值密钥替换成 `${secret:host-secret-N}` 句柄后才调用 `adapter.render`。


### 11.4 结构化变换与旧 MCP 编解码（`V/adapter/transforms/`）

- `transforms::materialize` 和 `transforms::fragment_sha256` 已接入 `FileOp::StructKey`（JSON / TOML / YAML）：
  - JSON：RFC 6901 指针局部更新，保留其他顶层键和兄弟服务。
  - TOML：`toml_edit` 局部更新（提取自 `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`），保留注释、格式和无关表。
  - YAML：仅重写受影响的顶层块并重解析核对等价（提取自 `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`），无关块逐字节不动。
  - `StructKey.value == Some(Value::Null)` 明确拒绝（`Code::InvalidParams`，对应审查第 16 项），消除与 `None`（删除键）的往返歧义。
  - `fragment_sha256(StructKey)` = 规范 JSON 值（键排序）的 `sha256_hex`，键被删除时为 `None`。
- `transforms::mcp::McpCodec` 统一承担三家 MCP 编解码，渲染和导入都报告 `EffectKind::McpConnection`，绑定 `${secret:...}` 时同时报告 `EffectKind::SecretDestination`（描述中绝不含密钥原值）。


### 11.5 共享资源规划器（`V/adapter/planner/`）

调用 `planner::plan(&targets, &known_readers, &resolver, target_view, skill_sources, &owned)` 或只读检查 `planner::inspect(...)`：

1. **物理路径归并**：通过 `PhysicalPaths::from_fs()`（解析父目录软链，不解引用叶子本身）或 `PhysicalPaths::from_aliases(...)`（单测用）把多落点路径归一化为物理路径，同一物理文件最多写一次。
2. **片段归并**：同一物理文件的不同 `locator`（多个 `MarkedBlock` 或多个 `StructKey`）折叠进同一条 `FileChange`；相同 `locator` 内容一致时合并 `readers` 和 `sources`，内容不同报 `PlanConflict::Content`（`Code::Blocked`）。
3. **装法冲突阻断**：同一物理技能目录上同时出现 `Symlink` 与 `Copy`（含同路径 `Symlink` vs `Dir`/`WholeFile` 以及祖先 `Symlink` vs 子路径 `WholeFile`）→ `PlanConflict::InstallMode`（`Code::Blocked`）。本机登记过、没被手改的链接可以换成副本，反过来也行（§12.17）。单独应用一个落点时，和同一位置的其他生效落点一起查（§12.17）。
4. **Copy 技能展开**：对 `SkillInstall::Copy` 的占位 `Dir` 操作，从已批准 `skill_sources` 逐文件读取并核对 `len` 和 `sha256` 后展开为 `Dir` + `WholeFile`（保留执行位并检测 `SKILL.md` 超出 `name`/`description` 的 frontmatter → `EffectKind::ToolPermission`）。
5. **读者扩大须确认**：若某片段含 `Layer::Persona` / `Layer::Project` 来源，且该物理路径存在作者落点之外的其他读者（同布局其他落点的 `read_paths` 或 `KnownReader`），自动补充 `EffectKind::VisibilityExpansion`（`Tier::Confirm`），由 `Service::call` 强制本机确认。
6. **最后读者删除与手改保护**：仍有其他启用落点需要的共享资源不会被单个落点的 `Remove` 删掉；无所有权的 `Remove` 报 `PlanConflict::UnownedRemoval`；合并后统一运行 `transforms::check_owned`、`derive_effects` 与 `fragment_effects`。


### 11.6 待集成人（D1）处理的契约 / 接线建议

以下改动超出 B3 允许修改的目录范围，B3 已通过兼容方式完成全部验收，建议集成人合并时按需跟进：

1. **`V/contract/view.rs`（`ScopedView::with_fields`）**：目前 `ScopedView::filtered` 仍返回 `not_implemented("host field filtering...", "B3")`。建议 D1 在 `import_ops` / `native_ops` 接线时改用 `adapter::host::HostView`（或让 `ScopedView` 委托 `adapter::host::filter`）。
2. **`V/contract/plan.rs`（审查第 16 项）**：B3 已在 `transforms::structured` 拒绝 `StructKey.value = Some(Value::Null)`（`invalid_params`），消除空值变删键的歧义；若希望类型层彻底杜绝，可在集成阶段把 `Option<Value>` 升级为显式 `enum StructMutation { Set(Value), Remove }`。
3. **`V/adapter/first_party/mod.rs`**：B4、B5、B6 交付后由集成人在 `BUILTIN` 登记 `codex`、`hermes` 清单。
4. **`V/service/handlers.rs`**：后续接入 `adapter.list` / `adapter.install` / `adapter.trust` 及多落点 `local.plan` / `local.apply` 时，直接路由到 `AdapterHost` + `planner::plan`。

## 12. D1 四入口本机服务（集成分支 `jEasyn1212/m1-batch2`）

App、Web、CLI、MCP 全部只走 `Service::call` 和同一份目录（`contract::catalog`）。入口之间只有两处不同：一是策略（write、network、admin 三位），二是能否本机确认。

### 12.1 入口

| 入口 | 调用者 | 能否确认 | 位置 |
|---|---|---|---|
| CLI（`continuo`） | 控制终端在前台时为 `Caller::cli_interactive`，否则为 `Caller::cli_batch` | 只有前者能确认 | `crates/continuo-cli/src/v2/{mod.rs,terminal.rs}` |
| MCP（`continuo mcp`） | `Caller::mcp(policy)` | 不能 | `crates/continuo-cli/src/v2/mcp.rs` |
| Web（`node web/server.mjs`） | 启动 `continuo mcp --client web`，调用者为 `Caller::web(policy)` | 不能 | `apps/desktop/web/{server.mjs,mcp-client.mjs}` |
| App（Tauri） | `Caller::app`：先用 `Present` 取得待确认请求，本窗口点确认后再用 `ApprovedBinding` | 能，只批准展示过的那个摘要 | `apps/desktop/src-tauri/src/main.rs` |

- 内测入口 `continuo-v2` 并入正式命令 `continuo`。新增 `status`、`reclaim`、`compose`、`layout list|preview|select`、`encrypt`（C2 子模块）和 `call METHOD [--input FILE|-]` 几个子命令。
- 0.7 的 `--data-dir`、`bridge`、`connection` 和进程监管入口已删除，SSH 管理路径（`continuo-client` crate、`/api/connection`、Tauri 的 `connection_control`）也一并删除。`api.ts` 里的 `connectionControl` 只保留签名，调用会明确报「已移除」，留给 D2a 撤下旧视图。
- MCP 默认只读，`--allow-writes`、`--allow-network`、`--allow-admin` 三项各自独立开启。stdout 只输出逐行 JSON-RPC，诊断写 stderr。超过 1 MiB 的帧不整帧缓存，直接以 `-32700` 拒绝，会话继续。每个 `tools/call` 在工作线程里跑，同时最多 8 个。
- Web 只监听 `127.0.0.1`。启动时生成一次性启动令牌，放在打印出的 URL 片段 `#launch=` 里，片段不会发给服务器，也不进日志。`POST /api/session` 用它换一次会话令牌，第二次换取返回 403 `launch_refused`。所有请求都要求 Host 完全一致；浏览器带了 Origin 时，Origin 也必须一致。`OPTIONS` 返回 405，任何响应都不带 `Access-Control-*`。旧的 `/api/bootstrap` 已删除，未登录访问返回 401。浏览器断开或超时，会向核心发 `notifications/cancelled`。
- 演示（`demo:web`、`demo:app`）改为使用隔离的 `HOME`（`.local-demo/home`）；`server.mjs` 新增 `--home`。

### 12.2 接线待办怎么处理的

| 来源 | 待办 | 处理 |
|---|---|---|
| B1/B2 | 注册 compose 和三个 `layout.*` | `compose.preview`、`layout.list`、`layout.preview_switch` 是读操作。`layout.select` 是 Mutate，绑定预览摘要，带 `LayoutChange` 效果，因此总要本机确认；它只改 `local.toml`（保留注释和顺序，0600），原生文件等下一次 `local.apply` 再写（`service/library_ops.rs`） |
| B1/B2 | native_ops 去掉 `local.unsupported`，改用 Selection/Expansion | 新增 `service/targets.rs`：`Approved::load` 固定到 `main` 的清单（`Staging::approved_entries`），并把编辑、删除和未跟踪的库文件一起按路径报 `blocked`。然后打开 B1 的 `Reviewed`，用 B2 的 `expand` 展开本机选择，再逐落点解析。`unsupported` 只剩 `merge_drivers`、`projects`、`trusted_adapters` 和 `auto_apply = "text"` 四项 |
| B1 | `Reviewed` 加路径访问、`ResolvedOnDemand` 加 `paths`、声明 `pub mod compose` | `Reviewed::approved_paths()`（`paths` 已被私有函数占用），`ResolvedOnDemand.paths`（`serde(default)`），`v2::compose` 公开。C3 和四个测试原先用 `#[path]` 私编 compose，现在都改用公共模块 |
| B3/B4/B6 | `ScopedView::with_fields` 改 HostView；import_ops 的 HostView、materializer、只比受管键 | 渲染改走 `AdapterHost::render`（HostView、字段过滤、物化、密钥句柄都在宿主内）。`import_ops` 的 `check_scope` 只检查实际打开的文件和子树：Codex 读 `~/.agents/skills` 时作用域根是 HOME，按根检查会误判包含 `~/.continuo` |
| B6 | 布局保留 `Option<SkillInstall>`，构造 `ResolvedTarget` 前调 `skill_install` | `Landing.requested_install` 记录显式选择链，`targets::resolve` 调 `AdapterHost::skill_install(&instance, requested)` |
| B3 | `StructKey` 改 Set/Remove | 不改契约：B3 已经拒绝 `Some(null)`（§11.6），`None` 只表示删键，不存在歧义 |
| B5 | 注册 Codex；`AGENTS.override.md` 遮蔽时暂停 | 第一方注册表加入 `codex`。清单新增声明式字段 `instructions.shadowed_by`；`AdapterHost::shadowed` 返回存在且非空（或不是普通文件）的遮蔽文件，`targets::resolve` 遇到就报 `blocked` 并列出 `shadowed_by`。存储层和接口层没有任何 agent 专用分支 |
| B8 | 注册 `local.status`、`local.reclaim`；reclaim 加 locator、强制 Always；规划前调 `exclude_unmanaged` | `service/drift_ops.rs`。`local.reclaim` 的确认方式改为 `Always`，新增可选 `locator`；一个文件里有多个受管片段时，不带 locator 会拒绝并列出可选值。`native_ops::native_plan` 在渲染后调 `Drift::exclude_unmanaged`（第二次 prepare 用服务持有的锁，第一次 prepare 自己短暂取锁） |
| B8 | A3 提供安全的基线读取接口 | 暂不做：B8 现在通过 `Drift` 读收据，够用。等 C4 需要跨重启读基线时，再由 A3 维护方提供 |
| B9 | §10 更新 | 已在 e429fd1 完成 |
| C1 | join、init 续做、远端重批、修复操作、服务记录 | 已落实（Codex，`m1-d1-sync-wiring` a7a385e，合入 `m1-batch2` 9f65645）：`repo.join` 分两次本机确认（远端计划，再确认实际检出目标），中断后重调会复核已持久化的远端和检出；`repo.init` 用原参数重调即可续做；`repo.remote` 用 C1 的计划重新批准实际仓库；`sync.repair`（`review_main`、`resume_import`、`abandon`）和 `sync.rebuild`（先把旧头留在本机隔离引用，再从可信远端基线重建）。同步服务接线见 §12.7 |
| C2 | `Vault::publish_import` | 已落实（同上）：B7 在锁内回调，已审仓库内容、整文件密文、MCP 密文和清单只产生一个子提交，沿用串行发布和结果复核 |
| C2 | 注册 `publish::handler` 和 `encrypt::parse`；`LocalConfirmer` 加本机安全输入；三项改 WNA；首次加密的清理回执不能拿来普通回滚 | handlers 末尾转给 `secrets::publish::handler`。清理回执走的是同一个写入器，`local.rollback` 不指定回执时会选中它，把明文放回活动树：现在凡是改动库内路径的回执，指定时拒绝、不指定时跳过（`native_ops::touches_library`，用例 `the_first_encryption_cleanup_is_never_an_ordinary_rollback`）。CLI 的 `encrypt` 子命令走 C2 的 `encrypt::parse`。`LocalInput` 挪进 `contract::caller`，只能通过 `LocalConfirmer::local_input()` 取得，`Service::call` 每次调用时用 `with_local_input` 装入。`library.encrypt`、`recovery.create`、`secret.forget` 改为 WNA；`device.*` 的归属由 M2 改为 C2 |
| C3 | 注册 `secret.grant`、导出 compose、注入可信宿主和安全输入、用 `grants::rollback_plan` 回滚、接 Publication 复检 | C4 接线时补齐：`secret.grant` 已注册，`handlers::with_grant_host` 对 `secret.grant`、`local.rollback`、`sync.run`、`sync.decide`、`sync.undo_apply` 注入 `grants::Host`，`programs`、`variables` 来自本机 `programs.toml`（§12.7）。以下是 D1 当时的处理，留作记录：`secret.grant` 暂不注册：复核 N1 发现间接加载的库内代码不受放行绑定，按 §6 的收口条件要等 C4 冻结活动树里的可执行变化（或保守绑定）之后再接，`grants::handler()` 留在 C3 包里，收口后在注册表加一行即可。现在任何调用者（含能确认的 CLI 和 App）都得到 `not_implemented`。`handlers::with_grant_host` 只对 `local.rollback` 注入 `grants::Host`：内置适配器，加上已批准布局里每个落点探测到的版本；`variables` 和 `programs` 暂时为空，因为本机还没有变量名和可信程序配置，对应密钥保持「待配置」。`local.rollback` 改走 `grants::rollback_plan`。`sync.run` 推送前调用 `Publication::capture`；推送报 `git_failed` 时，用同一把锁调用 `reconcile`：`Published` 记为已推，`NotPublished` 或 `Unknown` 保留原错误码并附上 `publication` 和 `next`，不重试推送。C3 的 resolve 原先对 MCP 的 `x` 再按 agent 取一层，compose 已经展平，这一层会把选项清空，已删除 |
| C2/C3 修复 | 合入 `m1-c23-fixes`（30aeb97）；`Host::programs`、本机安全输入、WNA 目录与二进制入口、保护清理回执（`secrets/REVIEW.md`） | 合并无冲突，§6 待办按 `secrets/REVIEW.md` 补入。安全输入由 `with_local_input` 接入；WNA 和清理回执见 C2 行；`Host::programs` 随 `secret.grant` 一起等 N1 收口 |
| B7 | SkipReason、Codex 注册、Batch 服务接线、PrivateInputs 和仓库变更走同一个 C2 发布事务 | 契约加 `SkipReason::{Managed, Existing}`；A4 的「已受管」「内容相同」和 B7 的 `Omitted` 都改用它们。B7 测试里重复注册 Codex 的代码已删除。Batch 服务接线已落实（Codex，`m1-d1-sync-wiring` a7a385e）：`import.batch_preview` 接受 `sources` 数组，按返回的 `items[].key` 组成 `choices`，再预览一次后把同样的 `sources`、`choices` 和预览摘要交给 `import.batch_commit`（总要本机确认），仓库变更和 `PrivateInputs` 走 C2 的 `publish_import` 同一事务。用设备文件后端时 `local_only` 会挡住整批，必须选加密同步或丢弃，不会降级成明文。没有私有仓时的规则见 §12.20。A4 的单来源 `import.preview/commit` 不变 |
| §6 | 终端确认加固、取消通道（审查 17）、四入口一致性（审查 18）、B7 的 SkipReason 契约 | 见 12.3–12.5 和 §6 表 |
| C4 | 注册 `sync.held`、`sync.decide`（目录改 `Always`）、`sync.undo_apply`；用生效清单取代 `batch_one_gate` 和 `state/targets.toml`；实现 `Hooks`；`local.rollback` 遇到 C4 回执改走撤回 | 已落实，见 12.7 |

### 12.3 取消

- `contract::cancel::Cancel` 由入口持有，通过 `Caller::with_cancel` 带进来。`Service::call` 在开始时、取锁前、commit 前各检查一次；读操作和 prepare 运行期间，它是线程当前令牌。
- `git::control` 的等待循环每 50 ms 检查一次当前令牌，已取消就返回 `cancelled`，并终止整个 Git 进程组。
- `commit` 用 `cancel::uncancellable` 包住：事务开始后只会做完，或者交给恢复处理，不会中途截断。
- MCP 收到 `notifications/cancelled` 时取消对应请求，被取消的请求不再回复。

### 12.4 终端确认

满足以下全部条件，CLI 才是交互调用者，并且每次读回答前都会重新检查：

- stdin 是终端；
- `/dev/tty` 能打开；
- `tcgetsid(0) == getsid(0)`，即 stdin 就是本会话的控制终端；
- `tcgetpgrp == getpgrp`，即本进程组在前台。

macOS 上 `/dev/tty` 报的是它自己的设备号，不能靠比较 `st_rdev` 判断。提示和回答只走控制终端，不经过 stdout 或 stderr。口令和密钥值关闭回显读取，存放在 zeroize 缓冲里。别的程序接到 stdin 上的伪终端只能算批处理（`v2_smoke` 用 `setsid` + `TIOCSCTTY` 做真控制终端，另测了非控制终端的情况）。

### 12.5 验证

- `crates/continuo-core/tests/v2_d1.rs`：
  - 同一策略下五种调用者看到同一份目录；
  - 对每个操作，Web、MCP、后台、批处理 CLI 带确认类参数时都返回 `invalid_params`，`Always` 操作都返回 `needs_local_confirmation`；
  - 预先取消的调用不留痕迹；
  - 布局、组合、状态都来自已批准的库；
  - 手改必须本机确认后才能 `restore`；
  - C2 的处理器已注册；`secret.grant` 未注册，能确认的调用者也得到 `not_implemented`。
- `crates/continuo-cli/tests/v2_mcp.rs`：
  - 握手和只读默认；
  - 全部权限打开时仍不能代批；
  - 1 MiB 帧和坏 JSON 不会中断会话；
  - 把 staging 的 `refs/heads/main` 换成 FIFO 让 Git 阻塞，取消后进程组被终止、该请求不回复，其他请求照常回复。不取消时同一调用会一直挂住，已手工核对。
- `crates/continuo-cli/tests/v2_smoke.rs`：第一批闭环改走正式命令，确认在真实的控制终端里进行。
- `apps/desktop/web/server.test.mjs`：
  - 仅回环、无 CORS；
  - 启动令牌只能用一次；
  - Host 和 Origin 必须一致；
  - 默认只读；
  - 全部权限打开时仍不能代批；
  - 输入上限。
- 0.7 CLI 的三个测试（`interfaces`、`processes`、`sync_control`）和两个 0.7 UI 端到端测试（`ExecutionHosts.test.tsx`、`TaskWorkspace.test.tsx`）测的是已删除的 0.7 入口，随入口一起删除。需要的 MCP 断言已迁移到 `v2_mcp`。

### 12.6 和以前不同的地方、留下的事

- 渲染现在会拒绝任何未跟踪的库文件（B1 `Reviewed` 的清单必须一致）。`.DS_Store` 由 `format_v1` 的树遍历直接跳过，不算库内容，也不会提交。
- `local.toml` 里引用了布局中不存在的落点（`disabled`、`set_override`、`skills.per_target`）时，按 B2 记为过期提示，不再报 `invalid_format_v1`。`set_override` 指向不存在的人格集时，B2 报 `invalid_format_v1`。
- 当时 App 没有确认界面和安全输入对话框，后来分别由 D2a（§12.13）和 §12.23 落实。
- 当时未接的 C1 加入/续做/修复/换远端、B7 批量导入、C4 生效清单和 C3 的 `secret.grant` 都已在本分支接上（§12.2、§12.7）。C5 的三个接管操作也已接上（§12.8）。`library.*` 读写和 `adapter.list` 后来也接上了（§12.14）。仍返回 `not_implemented` 的是 M2/M3 的 `adapter.install`、`adapter.trust`、`merge_driver.register`、`layout.save_from_local`、`vendor.update`。它们都不会被静默降级。

### 12.7 C4 接线（生效清单进服务）

C4 的引擎（`sync::Engine`）在 `service/effective_ops.rs` 里接进服务。每次调用都用本机可信状态新建一个引擎：staging、写入器、内置适配器宿主、活动工作树、`local.toml` 的 `auto_apply`，再加一个 `ServiceHooks`。

- **`Hooks`**：`landings(commit)` 只从已审核的库计算落点。`targets::landings_at` 先用 `Staging::export` 把该提交导出到隔离目录，打开 B1 的 `Reviewed`，用 B2 展开本机选择，逐落点解析，最后把按需笔记和技能的路径改写回活动工作树。没有选布局的机器没有落点。`granted` 走 C3 的放行记录；`drivers` 读 `local.toml` 的合并驱动映射。
- **确认走服务管道**：引擎给出的 `ConfirmationBinding` 就是调用者确认的内容，引擎在锁内提交前还会再核一遍证明。

| 操作 | 种类 | 说明 |
|---|---|---|
| `sync.held` | 读 | 冻结项（已批准版本 → 最新候选、原因、效果）、撤回后的钉住项、应用记录（最新在前）、离线摘要和提示。每个冻结项带 `item`（`目标:槽位:ID`），可以直接交给 `sync.decide` |
| `sync.decide` | 变更，`Always` | `decision = accept` 用引擎的 `prepare_decide` 计划并在确认后应用；`revoke` 保留已批准版本，这个候选不再提示；`defer` 继续冻结。`revoke`、`defer` 绑定当时看到的候选（基线、候选、提交），候选变了确认就作废。可选的 `plan` 与绑定摘要不一致时返回 `plan_changed`。可选的 `version` 核对人看到的是不是这个候选（§12.15） |
| `sync.undo_apply` | 变更，按风险确认 | 默认仅撤回本机并钉住。显式 `revert_repository = true` 还会生成还原提交，需本机确认（§6）。写入器先记录撤回和提交号，切换完成前按原父提交更新 `main`，中断时由切换日志续做 |
| `sync.run` | 变更 | 按批准的远端和可信基线隔离收取，先查收件人，再按逻辑条目合并，复验后交给 C4 并快进推送。C4 结果见 `apply`，失败见 `apply.error`（本机 Git 读不出对象时整轮报错，§9）。没有远端时 `fetched_at` 为空。`head` 是这时的本机头，`remote` 是远端已有的提交，`pushed` 只说这一轮推没推；`unpushed` 是本机比远端多几个提交，推送期间保存的不算已推；`sent` 是这一轮推了几个提交；`recorded: false` 表示推成功了，但还没记到本机，下一轮补记。第③步之后的失败在 `details` 里说明已经发生的事：`received`（取回的改动合进了本机）、`applied`（写进 agent 的项数）、`publication`（`not_published`、`unknown` 或 `published`）；`published` 时另有 `remote`、`sent` 和 `recorded`，错误码仍是原来的失败原因。`cancelled` 也一样 |
| `sync.status` | 读 | 区分 `head`、`checkout`、`applied` 和上次可信 `remote`。报告未推数量、最早时间、最近成功收取、待审外改数、双改和冻结 |
| `sync.check` | 读，管理权限 | 离线检查未发布历史及带工作树外改的候选快照。不会暂存、提交或更新远端 |
| `sync.resolve` | 变更，`Always` | `entry` 取自 `sync.status.conflicts`，`choice` 选 `local`、`remote` 或 `merged`。仅双方都存在的明文笔记可用 `merged` 并提供 `content`。多项双改用 `others` 按条目补齐其余本机或远端选择。重叠草稿先另行审阅。合并后仍由 C4 独立分级。可选的 `version` 核对人看到的是不是这一批冲突（§12.15） |
| `sync.unpin` | 变更，`Always` | `item`（可带 `version`）来自 `sync.held.pins`，或者 `items: [{item, version}]` 一次解除几条，见 §12.17「都不要以后」。因为代码改动钉住的，做完马上重新等你决定；其他的留给下轮重新分级 |
| `sync.acknowledge` | 变更，`Always` | `kind` 取 `notices`（默认，事后通知）、`summary`（离线或大批量摘要）、`disclosure`（首次告知）。确认摘要后下轮仍按风险分级 |

- **生效清单取代 `targets.toml`**：落点批准就是清单里的落点身份（agent、根、原生配置、目标形状）。`import.commit` 在写 `local.toml` 之前记一个只有身份的落点。`local.plan` 和 `local.apply` 遇到没有批准或身份变了的落点，会加一条 `layout_change` 效果，必须本机确认，不再直接 `blocked`。`local.apply` 在同一个写入事务里把每个条目记成当前 `main` 的提交，并更新 `applied`、`checkout`。
- **`batch_one_gate` 删除**：计划里的高风险效果（动态命令、删除、布局变化等）改走正常的按风险确认，`unknown` 仍暂停。目标有冻结项或钉住项时，`local.apply` 返回 `blocked`，不允许绕过冻结。`next` 按情况说：冻结的到 `sync.held` 里看、用 `sync.decide` 决定；选过「不要」的（钉住项）已经没有可决定的，用 `sync.unpin` 恢复跟随。下面几处 `held_back` 和 `next` 用的是同一句。`auto_apply = "text"` 不再算不支持的本机选择。
- **回滚分流**：`Switch` 新增 `record`，记下这次切换属于哪条应用记录。`local.rollback` 指定的回执如果属于某轮 C4，就转去撤回那条记录；不指定回执时，从新到旧找：仍然有效的 C4 记录（不是撤回、也没被撤回）走撤回，普通 `local.apply` 回执走原来的回滚。库内回执（首次加密的清理）和 Continuo 自己的记账回执（只动 `config_dir` 下的文件，比如 `out/held/` 副本和清单）一律跳过，指定时拒绝。返回的 `writes` 和 `files` 不算清单节点。
- **本机可信程序（`<config>/programs.toml`，0600，不进同步库）**：

  ```toml
  [programs.claude-code]
  node = "/opt/homebrew/bin/node"   # 命令名 → 绝对路径
  [variables.claude-code]
  paper = "PAPER_TOKEN"             # 密钥 ID → 环境变量名
  ```

  命令名不能带 `/`，路径必须是绝对路径，变量名只能用字母、数字和下划线，未知表一律拒绝。格式错误返回 `invalid_format_v1`，而且在弹出任何确认之前就返回。
- **CLI**：新增 `continuo held`、`continuo decide --item 目标:槽位:ID --decision accept|defer|revoke [--version SHA256] [--plan SHA256]`、`continuo undo --record ID [--revert-repository]`、`continuo sync status`、`continuo sync check`、`continuo sync resolve --entry 类别/ID --choice local|remote [--version SHA256]`、`continuo unpin --item 目标:槽位:ID`（可以给多个）、`continuo acknowledge [--kind notices|summary|disclosure]`，以及 `sync --background`（后台调用者，从不确认）。
- **验证**：
  - `crates/continuo-core/tests/v2_c4_wiring.rs`：apply 在同一事务里记落点，没有新变化的轮次不改清单，回滚时清单一起回退；动态命令被轮次冻结，`local.apply` 被挡住，`sync.decide` 只有能本机确认的调用者才能接受，`local.rollback` 把这轮转成撤回并留下钉住项，再回滚一次就回到 `local.apply` 之前的字节，清单只退回 apply 记的落点，钉住项和记录保留；`${skill_dir:}` 连接在 apply 时绑定到已核实副本，下一轮不再冻结；`revoke` 和过期的 `plan`；`programs.toml` 的格式检查。整个文件用经符号链接的临时 HOME。
  - `v2_smoke::secret_grant_and_held_through_the_binary`：真实二进制下，批处理得到 `needs_local_confirmation`，控制终端能走到 C3，`programs.toml` 格式错误时直接返回 `invalid_format_v1`，不弹确认；另测 `held`、`undo`。
  - `v2_smoke::effects_need_local_confirmation_and_apply_once_confirmed`：动态命令在批处理里得到 `needs_local_confirmation`，终端拒绝时不写入，确认后写入并记入清单，之后能回滚。
  - `v2_service`、`v2_d1`、`v2_contract` 改成新的预期：效果要确认而不是被挡；导入中断的障碍物改放在清单的位置；`sync.decide` 列入 `Always`；`secret.grant` 等已注册。

### 12.8 C5 接管接线（`m1-c5-takeover` a5b0851）

C5 的协调器（`takeover::Takeover`）在 `service/takeover_ops.rs` 里接进服务。每次调用都用本机可信状态新建一个协调器：staging、写入器、内置适配器宿主、活动工作树，再加一个 `ServiceHooks`。

- **`Hooks`**：
  - `commit` 和 `layout` 取自 `targets::Approved`，也就是已批准的 `main` 和本机选中的布局；活动树有未审核的改动时直接拒绝。
  - `landings` 与 C4 共用 `targets::landings_at`，从该提交的隔离导出里解析落点。
  - `legacy` 固定为五个只能手动的旧入口（`ManualOnlyLegacy`）：Continuo 不停止、不修改、也不宣称禁用任何旧工具。
  - `drivers` 读 `local.toml` 的合并驱动映射。
  - `commit` 和 `layout` 只在 C5 要用时才读。这样中断后工作树不在 `main` 上时，恢复和写回检测仍然能跑。
- **三个操作**：

  | 操作 | 种类 | 说明 |
  |---|---|---|
  | `local.takeover_preview` | 读 | 单页预览：落点、资源、链接、所有权、旧入口、合并驱动、手动步骤，以及要确认的 `plan`；被挡住时列出 `blockers` |
  | `local.takeover` | 变更，`Always` | prepare 重新预览，要求 `ready`，并要求 `plan` 等于预览的绑定摘要，否则返回 `plan_changed`。确认后 commit 调 `execute`，C5 在锁内再核一遍证明 |
  | `local.takeover_revert` | 变更，`Always` | prepare 调 `preview_revert(batch, keep)`。接管后有外部改动时返回 `external_change` 并列出路径，什么都不覆盖；`keep`、`plan` 和重试见 §12.16。确认后 commit 调 `revert` |

  MCP、Web、后台和批处理 CLI 只会得到 `needs_local_confirmation`。CLI 走 `continuo call local.takeover_preview` 等命令。
- **恢复**：服务的锁内恢复（`service::recover`）在跑写入器恢复之前先看 `state/takeover/state.json`。有未完成的接管或退回日志时，交给 `Takeover::recover`：它自己调写入器恢复和 C4 的切换恢复，再处理旧入口。没有这类日志时不调用它，所以写入器原有的恢复报告不会丢。
- **写回检测**：`sync.run`（C4 轮次之前）在有活跃接管批次时调 `detect_writeback` 并记录，结果放在 `takeover` 字段；`local.status` 只看不记（§12.16）。检测到旧标记会报警，并把受影响的落点列入 `paused_targets`，同时写 C4 的 `Status.paused`。
- **其他改动**：
  - `LocalPaths::takeover_state()` 返回 `state/takeover`，`store::root` 改用它。
  - 第一方注册表在 D1 已经内置 `codex`，`v2_c5` 不再另外 `register_verified`。C5 测试里的 `ResolvedOnDemand` 补上 D1 加的 `paths`。
  - C5 的两个 `Switch` 写 `record: None`。`local.rollback` 认出接管和退回的回执：指定这类回执时拒绝，并指向 `local.takeover_revert`；不指定回执时跳过它们。
- **验证**：
  - `v2_c5`：接管、退回、中断恢复、写回检测的完整流程，7 项，直接驱动协调器。
  - `v2_c4_wiring::takeover_is_previewed_on_one_page_and_only_confirmed_locally`：经过服务调用。只有 Claude Code 落点、另两家的配置目录在时，报两条 `missing_required_resource`；布局补上 Codex 和 Hermes 后，Hermes 有可核实的版本，Codex 没装（探不到版本），只剩 `adapter_read_only`。批处理和 MCP 只得到 `needs_local_confirmation`；能确认的调用者遇到被挡住的批次不会弹确认；预览不写任何东西。
  - `v2_c4_wiring::three_agents_are_taken_over_and_reverted_through_the_service`：三家都有可核实的版本（Codex 来自假的固定启动器，Hermes 来自 `VERSION`），预览就绪；批处理和 MCP 只得到 `needs_local_confirmation`，错的 `plan` 返回 `plan_changed`；一次确认接管三家，导入的原文只在受管块里出现一次；接管回执不能当普通回执回滚，`local.rollback` 指向 `local.takeover_revert`；退回恢复原字节，备份保留，第二次退回被拒。
  - `v2_c4_wiring::legacy_write_back_after_a_takeover_is_reported_and_never_overwritten`：接管后旧工具写回标记，`local.status` 报警并暂停 Codex 落点，`sync.run` 报 `paused_targets`，退回返回 `external_change`，文件不动。
- **版本探测**：宿主对 Claude Code、Hermes 和 Codex 都做只读探测（`version_probe::claude`、`version_probe::hermes`、`version_probe::codex`，§6、§12.27）。探不到或版本不受支持的落点照旧只读。

### 12.9 第二批交叉审查 B 修订（75863ce → 本版）

审查 B 列出合 main 前必须改的 M1–M6。本版改了 M1、M2、M4、M5、M6，每项都按报告里的复现写成了用例；M3 等负责人定确认方式，没动（§6）。L1–L9 记在 §6，其中 L4 随 M4 一起改了。同一版合入了 Codex 的审查 A 修复 `m1-review-a-fixes`（fd4904a：审查 A 的 M1、M3、L2、L5、L6、L9）。合并时 `native_ops` 的冲突是这样解的：先按 C3 的 `grants::preserve` 保留已放行的连接，再用 M4 的 `moving_effects` 只统计会变的条目；CLI 的 `sync repair` 用法说明补上了 `normalize_paths`。

- **M1 三家布局走得通**：
  - `import.batch_commit` 在同一个已确认的发布提交里，给本机所跟随的布局（还没选过就是 `default`）补上勾选的每个根对应的 `[[targets]]`。根要在 HOME 下，写成 `~/…`；原有文本、注释和顺序都保留。人格绑定、ID 和冲突规则见 §12.24（`layout::single::bind`）。
  - 布局改动作为 `Batch.layout` 并入同一个变更集，所以出现在预览的 `changes` 里，也在确认绑定之内。`import.batch_preview` 另外返回 `layout: {layout, targets, selects}`，确认摘要里也列出新增目标。
  - 本机还没有 `local.toml` 时，发布并检出后写入第一份 `local.toml`（先对该提交做 `validate_local`），并把新增目标的落点身份记进生效清单（与单源导入的 `approve_root` 相同）：导入读过的根，应用上去不算布局变更。发布之后这一步失败时，返回的错误带 `published: true`，并提示用 `layout.select` 收尾。
  - `layout.preview_switch` 和 `layout.select` 在本机还没选布局时也能用（审查 A L1：新加入的设备能从仓库里的布局中选一组）：起点是空选择，`select` 写第一份 `local.toml`，提交前对已批准的提交做 `validate_local`。这一步照旧带 `layout_change` 效果，只能本机确认；之后对没批准过的落点 `local.apply` 也要本机确认。
  - 用例：`v2_sync_wiring::three_agents_import_select_apply_and_preview_takeover_through_the_service`，全程只走服务，不手写库文件或 `local.toml`。A 批量导入三家，布局和 `local.toml` 同批写入；三个目标的 `local.plan` 为 `auto`；接管预览就绪且不写盘。B 加入后从仓库选布局（批处理调用者只得到 `needs_local_confirmation`，错的摘要返回 `plan_changed`），三家各应用一次，接管预览就绪。`sync_pair` 里 B 也不再手写 `local.toml`，改走 `layout.select`。
- **M2 reclaim 之后能直接同步**：
  - `Staging::commit_confirmed`：父提交本身已识别（活动检出、已审核提交或可信远端提交）时，reclaim 的提交和 `refs/continuo/reviewed` 在同一个 `update-ref --stdin` 事务里推进。父提交没被识别时照旧只推进 `main`，reclaim 不替没审过的历史背书。
  - `local.reclaim` 提交后在同一事务里跑一轮 C4，生效清单、所有权记录和活动工作树随之推进；返回值里的 `apply` 就是这轮的报告。
  - C4 的 B8 判断（`hand_edits`）：如果一个区域的原生字节已经等于候选落点的渲染结果，算收敛，不算手改。`transforms::check_owned` 对「有记录、当前内容已等于本次要写的内容」的区域放行，只更新所有权。没有记录的区域不写，只停那一条，等人决定（§12.40）。
  - CLI 增加 `continuo sync repair --action …` 和 `continuo sync rebuild [--path …]`。
  - 用例：`a_reclaimed_hand_edit_syncs_without_repair_or_holds`（单机 reclaim 后零冻结、区域干净；`sync` 直接推送，零冻结，也不需要 repair）和 `a_reclaim_on_one_device_auto_applies_on_the_other`（审查 A 的另一条路径：A 收回后推送，B 自动应用成普通文字）。
- **M4 重复应用零写入**：
  - `transforms::moving_effects` 只保留会动的节点（要写的，或所有权记录要变的）路径上、路径之内或之上的效果；什么都不动时没有效果。`Effects::dedup` 去掉按落点重复的条目。
  - 全部 unchanged 的计划档位是 `auto`，批处理和 MCP 调用者直接零写入，不要确认。reclaim 的效果只保留被收回条目自己的（L4）。
  - 用例：`v2_c4_wiring::applying_what_is_already_live_needs_no_confirmation_and_writes_nothing`；`three_agents_are_taken_over_and_reverted_through_the_service` 在接管后逐个目标用批处理调用者应用，均为零写入。
- **M5 间接加载按白名单判断**：
  - 只有同时满足以下条件的 stdio 连接才算直接：程序是固定的绝对路径（或 `${skill_dir:ID}/…` 的已核实副本），不是解释器或包装器（名单含 `env`、各类脚本语言、包管理器启动器、`exec`/`xargs`/`nohup`/`timeout`/`sudo`/`ssh`/`docker` 等）；没有 `cwd`；环境里没有以 `PATH`、`OPTIONS`、`PRELOAD`、`LIB`、`OPT` 结尾的键，没有 `DYLD_*`、`LD_*` 或已知加载键；参数和环境值里没有库路径（相对路径、`~`、`..`、带扩展名的裸文件名），程序、参数、环境值里的绝对路径也都不通到知识库目录里。
  - 判断时变量（`${var:名}`）已经换成本机的值，所以固定程序后面跟一个绝对路径，照样可能是库里的代码。绝对路径看它最后通到哪个目录，不看写法：软链、`..`、大小写、变量值里的 `~` 和 `${home}` 都归到同一处；写在 `--参数=` 后面、冒号隔开的列表里、引号里的也找出来。库里还没有的文件，看它上面已有的目录。`${home}` 只在变量的值里会展开；直接写在连接的参数、程序、环境值里的 `${home}` 原样留着，按下面「看不出通到哪里」算（`${home}/tools` 一律会问，要写成变量）。
  - **看不出通到哪里的也算间接**，不逐个写法去认：
    - 没有权限看、断掉的软链、路径里夹着密钥、`${env:名}` 和 `$名`，以及知识库目录本身读不了。
    - 绝对路径里有 `*`、`?`、`[`、`{` 或反斜杠（`/…/lib*/skills/tool/serve.py`）。`#` 和 `?` 另外再当作路径的结尾看一次，两种读法有一种落在库里就算（`/…/library#tool`）。网址里的 `?` 不算。
    - 一个值里超过 100 段路径、100 个词或 20 个 `..`。先数再查磁盘，不会因为一个很长的参数卡住。
  - 不算的：整个值就是一个密钥，或网址里夹着密钥；不带 `/` 和扩展名的单词。
  - 其余一律按间接加载处理，库内代码一变就连同凭据冻结。`local.apply`、回滚、接管也按同样的规则问；说明文字（Markdown）变了问不问，也见 §12.16。
  - **用 `npx`、`uvx` 启动的，带通配或变量时改笔记不问**（以前每改一篇都要机主验证一次）。条件都要满足：
    - 启动的是包或容器：`npx`、`npm`、`pnpm`、`pnpx`、`yarn`、`bunx`、`uvx`、`pipx`、`docker`、`podman`、`nerdctl`。程序和参数里没有别的解释器或 shell（`sh`、`python`、`tsx`、`uv`、`watch` 等），也没有 `-c`、`--call`。
    - 没有写 `cwd`，或者它在知识库外面。
    - 那个参数整个就是一个 `${env:名}`；或者里面有 `*`、`?`、`[ ]`、`<`、`>`、`!`，但没有斜杠、没有空格、没有 `.md`（`*`、`paper-server[cli]>=1.2`）。
    - 满足的只按「可能加载代码」算：改库里的脚本照旧问。差一条就照旧按所有文件算，改笔记也问：`skills/*`、`*.md`、`{run,x}`、`$名`、`${home}`、`Authorization:${env:名}`（只有一部分是变量）、`npx -c "paper *"`、`npx tsx ${env:名}`。
    - 边界：变量的值、通配最后对上什么，Continuo 看不到。包自己把它展开成知识库里的 Markdown 再当代码运行的，会漏。包名带 `@组织/` 又带通配的（`@paper/server@*`）有斜杠，照旧问。环境值里的通配（`ALLOW=*`）这次没放宽，照旧问。
  - **已知边界，不会问**：参数是知识库的上级目录（`--root=~`），或者是外面的一个目录、里面有软链通到知识库（`~/plugins`，其中 `tool` 是软链）。要认出来就得把 `HOME=主目录` 这种也算上，或者遍历外面的目录。路径用 `%72` 这类编码写、前面又没有 `file:` 的，照字面当文件名，也不问。程序自己决定去读知识库、参数和环境里一个字没提的，也看不出来。
  - 用例：`sync::readers::tests::only_fixed_programs_without_loaders_are_direct`，含 `PATH`、名单外解释器等反例；`absolute_paths_into_the_library_are_opaque`（各种写法的表）；`words_count_when_it_is_not_certain`（改笔记问不问的表）；`codex_landings/loads.rs` 的 `a_path_that_leads_into_the_library`、`a_note_is_nothing_to_a_package_that_gets_a_pattern`。`v2_c4` 的样例连接改为绝对路径程序，裸名现在算间接。
- **M6 SKILL.md 头部**：
  - 解析前去掉 BOM，`\r\n` 和 `\r` 归一成 `\n`。
  - 以 `---` 开头但读不出完整头部的，按权限变更处理（高风险）。
  - 用例：`crlf_and_bom_frontmatter_changes_are_permission_changes`、`unreadable_frontmatter_is_a_permission_change`。
  - 头部怎么认，见 §12.9.1。

**12.9.1 哪些改动肯定只是文字**

以前是认「哪些写法是命令、引用、设置」，每家、每个版本读法不同，漏一种就会不问人写进去。现在反过来：只放过肯定只是文字的改动，其余都要确认。规则只有一份：正文在 `effects/prose.rs`，头部在 `effects/head.rs`，经 `effects::note_effects`、`skill_effects`、`skill_text_effects`、`when_effects` 使用。扫描、规划、同步、撤回、回滚、放回手改、导入、接管、知识库编辑的预览都走它，不另写；清单里的 `instructions.effects` 只说明那家 agent 会不会执行、会不会读入，不再自己认写法。三家读法不同时取最严的，不按落点是哪一家分开判断。

**正文**：比较的单位是整行原文。

- 下面这些行「可能会起作用」：
  - 有 `@`，后面不是空白，前面不是英文字母或数字。邮箱、`包名@版本` 不算；一串里有第二个 `@` 的算（`a@b.co@~/x.md` 前半截是邮箱，后半截会被当成引用）。
  - 有 `` !` ``：到下一个反引号为止的几行都算，没收尾的算到文字末尾。两段共用一行的并成一块，因为前一段在哪里结束决定后一段从哪里开始。
  - 三个以上反引号后面紧跟 `!`：从开头到收尾整块算，没收尾的算到末尾。
- 新的里面多出一行、改了一个字，就要确认。只是变少不问。
- **同一行换了处境也算新的**：原来在代码块、注释里，现在露出来了；原来是缩进的代码，现在成了列表里的正文；同一段里别的行改了，让这一行变成表格的一格、变成加粗。为此每一行带着「所在的位置」一起比：在哪种块里、缩进的行上面是什么结构、同段里有没有跨行的反引号、标签或链接。普通段落里的行不带任何东西。
- 上面的内容只按**会影响读法的部分**算进位置：围栏、注释和标签的开合，单独的 `---`、`===`，行首缩进和列表符号，链接定义，空行，以及一行里的各种符号。只换了普通文字、多几行或少几行普通文字，位置不变，不会问。`@` 写在本行已经配好对的行内代码里、这一段又没有跨行的符号时，也不因为同段别的行变了而问。
- 从第一处看不准的地方起（代码块里有一行缩进不够、没成对的注释、`<pre>` 一类的标签、有跨行符号的段落里开始的代码块），上面每一行都算进位置，结构一变就问。
- 一篇笔记结束时代码块或注释还没收尾，也要确认：同一个文件里排在它后面的笔记会被一起读成代码。

**按落地后的整份文件判断**（`sync/native.rs` 的 `standing`，`effects::file_effects`）：

- 几篇笔记写进同一个文件，agent 当成一份文字读。所以除了逐篇比较，还把写入前后的整份文件比一次：笔记按实际顺序排好，区块外面人自己写的文字也在内。前一篇补上收尾、两篇换了先后，后一篇里一个字没改的 `@引用` 会因此被读入，这时要确认，确认框写明是哪篇里的哪一行。
- 轮次、`sync.decide`、撤回、`local.plan`、`local.apply`、回滚、放回手改、接管、`library.preview` 都算这一遍。
- 轮次里查出来以后先分清原因：
  - 几篇笔记的先后变了：这个落点先保持原来的先后，其他文字改动照常生效。等待项挂在会起作用的那篇下面，`reasons` 里有 `{"reason": "order"}`，文字没变，`changes` 里只有写着先后的布局文件，`effects` 里是那一行。接受后换成新的先后，摘要里写出新的排法；共用一个文件的几个 Codex 落点一起接受。撤回会放回原来的先后，之后同样的排法不再自己提起；不要（`revoke`）也一样，排法再变才重新问。
  - 不是先后的原因：这个文件里正在改的笔记都等确认。
  - 换了先后但没有哪一行因此起作用，照常自动写。
- 只改布局里笔记先后的编辑，`library.preview` 不列落点（以前就这样）；写入后那一轮按上面的规则处理。

**头部**（技能里每一份 `SKILL.md`，不只最外层，文件名不分大小写）：

- 只有 `name`、`description` 变了，并且写法一眼就能认定，才算文字。能认定的写法：不加引号的一行或几行（续行有缩进，没有 `: `、` #`，不以 YAML 的特殊符号开头）；单引号、双引号（只用 `\"`、`\\`、`\/`、`\n`、`\t` 这几种转义）；`|`、`>` 开头的多行说明。引号和多行说明里的 `!!`、冒号、`#`、列表都不算什么。注释、空行、`\r\n` 换行不影响。
- 其他设置逐条按原文比，新增、改动、去掉都要确认，确认框里写出是哪一条。
- 下面这些情况各家读到的设置可能不同，**只要文件有改动就问**，不看改的是哪里，并写出是哪一行：头部里除开头和收尾外还有 `---`，或者这两行带了别的字符；没有收尾；有控制字符、单独的 `\r`、U+0085、U+2028、U+2029、BOM；重复的键、合并键、标签；不是规范的 YAML；`name`、`description` 用了上面以外的写法。
- 头部前面有 BOM 或空白时，有的 agent 认不出头部。没有其他设置就不要紧；有的话，加上或去掉它也要确认。
- 按需笔记的「什么时候读」在 Claude Code 里会成为技能的说明，按同样的写法要求；标题、「什么时候读」和正文里的命令、引用照正文的规则。
- `.md` 文件不是 UTF-8 时按非文字文件处理。

**确认框里写什么**：每一行一条，写明是哪篇文字或哪个技能的哪个文件，后面是那一行原文（脱敏），例如 `文字「house」里新增或改动的这一行可能会运行命令：…`。行没变、只是处境变了的，写「有一处没改，但前后的写法变了」。第一次安装、接管这些本来就要确认的，也逐条列全。

**各家实际怎么读**（2026-12 复核时在隔离环境里核实，写法和结果列在 `tests/writings/mod.rs`）：

- **Claude Code 2.1.354**，真程序，头部 32 种、引用 43 种、正文 14 种：
  - 技能正文里 `` !`命令` `` 要在行首或空白后才执行，配对会跨行：前面有个没收尾的 `` !` ``，后面那条就不执行。反引号加 `!` 的代码块会执行，缩进的、列表里的、` ```!sh `、四个反引号的也执行；`~~~!` 和 ` ``` ! ` 不执行。
  - `CLAUDE.md` 里的 `@引用` 按 Markdown 切开以后再认：前面是空白（包括 U+2028、BOM、不换行空格）或者某段格式的开头（`**`、`_`、`>`、`<br>`、注释后面）都会读入，代码里的不读。「代码里的不读」只对 `CLAUDE.md` 成立：技能正文的代码块、注释、缩进里的 `@` 也会读入。路径一直读到空白，`\ ` 算路径里的空格。表格、删除线里的没有读入。
  - 头部在第一个 `---` 处结束，哪怕在说明中间，后面的设置失效；`---` 后面跟别的字符也算收尾。YAML 解析失败时有一套补救读法。前面有空行就认不出头部，有 BOM 能认。
  - 子目录里的 `SKILL.md` 不单独列出。
- **Codex 0.177.4**，真程序，技能写法 6 种：子目录里的 `SKILL.md` 会列成单独的技能。`allowed-tools` 是否生效没有核实。
- **Hermes 0.19.0**，只读了公开安装包的源码：`` !`命令` `` 不跨行配对，要打开默认关闭的 `inline_shell` 才执行；也会列出子目录里的 `SKILL.md`。

**已知的取舍**：

- **删掉或改掉一行普通文字里的禁止，不会问**。删「不要推送」、把它改成「要推送」、去掉命令前面的「不要照做」，都是普通文字改动，自动生效，MCP 也能撤回「加了禁止」的那次改动。规则只看写法，看不懂意思；这和「普通文字自动写」是同一个取舍，不想要就把 `auto_apply` 设成 `off`。
- 正文里的 `@小明`、代码块里的 `@app.route`、`` if (!`${x}`) `` 第一次出现、改到那一行时会问。
- GFM 的单个波浪线删除线没有考虑：读它的程序会把同一段里两个 `@~/…` 之间当成删除线，两处都不读；按它来，去掉其中一行就得多问一次，而目前没有哪家这样读。

用例：`effects::tests`（写法表逐行、换了处境的行、头部逐条）、`effects::prose::tests` 和 `effects::head::tests`（随机插入、删掉各种符号，另写几种读法对照，凡是有一种读法会多做事的都必须问）、`codex_landings/standing.rs`（前一篇收尾、换先后、区块外的文字）、`codex_landings/doors.rs`（写法表 × 每个写入入口）、`codex_landings/heads.rs`。

### 12.10 审查 B 复核 f89f66c 的 N1–N4

复核发现四项，本版都改了，每项都有用例。M3 当时仍等负责人定确认方式（§6），后来在 §12.11 落实。同一版合入了 Codex 的审查 A 复核修复 `m1-review-a-followup`（92b8061）。冲突只在 `drift_ops::reclaim_prepare`，两边都保留：先读生效清单，供 N2 拒绝收回等待中的条目；对 `reclaim` 动作，再按审查 A 复核 N1 要求本机是收件人名单成员（`require_member`）。

- **N2 冻结只挡被冻结的条目**（中）：
  - 「冻结」指 C4 有意把活动工作树留在本机批准过的提交，没有跟到 `main`：有条目等本机决定、被本机撤销，或者某个目标渲染不了。判断条件是三条同时成立：工作树的 HEAD 等于生效清单的 `checkout`；`main` 等于生效清单的 `applied`；两者不同（`state::HeldBack`）。
  - `local.status`、`local.reclaim`：冻结时按生效清单的落点判断（`Ledger::rendered`：来源按上轮实际服务的路径，`${skill_dir}` 展开到已核实的副本），和 C4 判断手改用的是同一份。工作树照旧按它被留住的那个提交核对，有未审的改动仍然 `blocked`。`local.status` 另外返回 `held_back.items`，列出挡着工作树的条目，见 §12.16 的 `layout.list`。`local.reclaim` 收回提交以 `main` 为父，再跑一轮 C4，工作树仍留在原处。
  - 被冻结或被撤销的条目本身不能 reclaim，提示先 `sync.held` / `sync.decide`（冻结与否都这样）。手改还在时 `sync.decide` 也不肯决定，所以 `restore` 后来放开了，只恢复本机批准的版本（§12.16）。
  - `local.plan`、`local.apply`：冻结时按该目标在生效清单里的落点渲染。等待中的条目保持批准版本，和 C4 一致，所以有等待条目的目标也能出计划。`manual_steps` 说明当前渲染的是本机批准的版本。应用不改生效清单，也不移动 `checkout`。生效清单里还没有的落点（新目标，或布局改了），返回和下一条相同的提示。
  - 其余要求工作树在 `main` 的操作（`layout.preview_switch`、`layout.select`、`compose`、`import.*`、接管等；`layout.list` 后来改成照常可读，§12.16）：冻结时 `reviewed_head` 返回 `blocked`，提示「有改动等本机决定，先决定」，附 `items` 和 `next: sync.held / sync.decide`，不再提示「再导入一次」。冻结时，C3 的 `grants::Host` 取各落点探测到的版本，改从生效清单的落点读。
  - 用例：`v2_sync_wiring::a_held_back_worktree_freezes_only_the_waiting_entries`。B 批准一个间接加载的连接后，A 改库内代码并改一条笔记。B 的工作树被留住，连接等待决定，笔记新文字已生效。此时 `local.status` 全部干净并列出等待项；`local.plan` 全部 unchanged，`local.apply` 零写入；`layout.preview_switch` 给出先决定的提示，`layout.list` 照常可读。手改笔记后 reclaim 成功，工作树仍留在原处；`sync.decide` 之后工作树跟到 reclaim 的提交，收回的文字还在。
- **N3 撤销不收回 reclaim 的文字**（低）：
  - C4 的 `hand_edits` 额外返回一组条目：它们在原生文件里的所有区域，要么已收敛到候选渲染，要么本来就干净。也就是说，文字是人自己写进去的，这一轮什么都没写。
  - 这些条目照常在生效清单里前进，但不进这一轮的应用记录。只有这些条目移动时，这一轮没有记录，也没有通知，`sync.undo_apply` 和 `local.rollback` 都不会把它们退回去。同一来源在别的目标或别的设备上照常记录，照常可以撤销。
  - 用例：`v2_sync_wiring::undo_never_takes_back_a_reclaimed_hand_edit`。A 收回后，这一轮的 `record` 为空，没有通知；B 收到同一提交，是普通自动应用，可以撤销；撤销后 A 的文字不变。
- **N1 命令行一律按间接处理**（低）：`command` 里有空白、控制字符、引号或 shell 元字符（``;&|$`'"<>()*?[]{}!\``）时，不算固定程序。`${skill_dir:ID}` 前缀本身除外，它后面的路径照样检查。用例：`only_fixed_programs_without_loaders_are_direct` 新增 `/bin/sh -c '…'`、`/opt/bin/server --config …` 等反例。
- **N4 未闭合头部只比较键**（低）：以 `---` 开头、没有闭合的 SKILL.md 头部记作 `Head::Unclosed`，只取顶层 `key:` 行（`name`、`description` 除外）和它们的缩进续行。两边都未闭合且键一样时，改正文不算权限变更。闭合与未闭合之间的切换，以及新增、改动、挪动键行，仍按权限变更处理。用例：`prose_under_an_unclosed_head_is_text_but_its_keys_are_not`。

### 12.11 审查 B M3：高风险确认要 macOS 验证机主

负责人定的方案：高风险确认走 macOS 系统验证（Touch ID 或登录密码）；低风险仍可在终端回 y，或在 App 的原生对话框里点确认。

- **分档从效果推出**（`V/contract/effects.rs`）：
  - 新增 `EffectKind::needs_owner` 和 `Effects::assurance() -> Assurance { Presence, Owner }`。
  - 要验证机主（`Owner`）的效果：
    - 动态命令、外部引用、工具权限字段、执行位和可执行内容（脚本）；
    - MCP 连接变化，包括带密钥的连接改地址；
    - 凭据去向：`secret.grant`、`secret.grant_again`、收件人、设备信任和配对、恢复密钥、整文件加密。C2 这些操作都报 `secret_destination`；
    - 换远端（`remote_change`）；
    - 接管和退回：新增 `takeover` 效果，C5 的接管预览和退回预览各报一条。
  - 只要 `Presence` 的：改文字（没有效果）、切布局、删除、可见范围扩大、仓库还原。
  - `sync.decide` 按所决定条目的真实效果分档。没有按命令名硬编码的地方。
  - `ConfirmationRequest` 和 `needs_local_confirmation` 的详情新增 `assurance` 和 `code`。`code` 是确认码，取绑定摘要前 8 位十六进制，写成 `3F9A-1C2E`。
- **验证在核心里做**（`V/contract/owner.rs`）：
  - `authorize` 在界面的确认者批准之后，`assurance == Owner` 时调 `owner::verify`。界面看不到这一步，也就跳不过它。
  - 用 LocalAuthentication 的 `deviceOwnerAuthentication` 策略：有 Touch ID 用指纹，没有就要登录密码。
  - 每次新建 `LAContext`，不设复用窗口。系统框文字是「确认「<操作的中文名>」（确认码 XXXX-XXXX）：<摘要第一行>」，§12.12 起后面再接高风险效果的种类计数。120 秒没人答就 `invalidate`，按取消处理。
  - 一次验证只确认一次调用：`authorize` 每次都为它正在判定的这个请求（这个绑定摘要）重新验证，结果只是这个绑定的 `Confirmation`；`Confirmation` 不能复制，由 `Service::call` 交给这一次的 `commit` 消耗。没有留下可以给改过的计划或第二次调用再用的东西，计划在加锁重新准备时变了就是 `confirmation_stale`。（b67916f 里的 `Proof::issue/redeem` 随机数在同一个函数里自发自收，没有安全作用，§12.12 已删。）
  - 失败、取消、超时、不可用（非 macOS、没设登录密码、没有图形会话）都返回 `confirmation_declined`，详情是 `{assurance: "owner", reason: failed|cancelled|unavailable, code, why}`。
- **CLI**（`C/v2/terminal.rs`）：高风险时打印详情、摘要、效果和确认码，说明接下来 macOS 会要 Touch ID 或登录密码，不再问 y。低风险问 `确认吗？[y/N]`，也显示确认码。文字的样子见 §12.22。
- **App**（`apps/desktop/src-tauri/src/main.rs`）：
  - `api_confirm` 不再凭 webview 传来的 binding 直接确认，webview 只能发起请求。它传的 binding 只用来判断看过的预览还是不是最新：不同就返回 `confirmation_stale`，不弹框。
  - 核心要确认时，Rust 在主线程弹 `NSAlert`，内容是核心自己算出的摘要、效果和确认码；绑定摘要等长串在框里可以滚动的「详情」栏（§12.22）。第一个按钮是「取消」，回车就取消；要点「确认」才算。高风险接着走 macOS 验证。
  - 非 macOS 的 App 没有原生对话框，一律不确认。
- **连续不通过就先停一停**（`V/contract/attempts.rs`）：防止程序反复弹框，直到人不耐烦点了通过。
  - 验证框连续 3 次取消、失败或没人答，之后 5 分钟内不再弹。高风险操作直接返回 `needs_local_confirmation`，详情是 `reason: "owner_paused"`、`wait_seconds`、`file`、`next`，加上这次请求本来的各项；原生对话框和终端也不先问。文字改动等低风险操作照常。
  - 通过一次就清零；最后一次没通过之后，隔 24 小时没有新的，也清零。等满 5 分钟后只能弹一次，再不通过就再等 5 分钟。
  - 到期的那一次别的程序也能抢走，所以 `next` 写明：如果不是你点出来的，先找出并停掉那个程序，不要为了解除限制去通过它弹的框；停掉以后还被限制，可以移走哪个文件。App 和终端原样显示。
  - 验证框真的要弹出来时才计数，而且在弹出之前就记下，所以中途杀掉进程、同时开几个进程都算在内。在界面上就取消、内容过期、这台机器弹不出验证框的不算。
  - 弹出以后，除了 macOS 明确说没弹成的（`NotInteractive`，-1004），别的结果都算一次，包括系统自己收走（-4）和认不出的错误。没弹成的只取回自己那一次：几个进程同时要弹、都没弹出来，就一次也不算；旁边真弹出来的照算。
  - 按这台电脑的这个账户算：记录在账户自己主目录的 `~/.config/continuo/state/owner-checks.json`，把 HOME 指到别处也还是这一份。App 和 CLI 共用。演练用的临时 HOME 如果真的弹出了系统验证框，也会写这一份。
  - 时间用开机以来的时间（含睡眠），改系统时钟不影响；重启后按开机满 5 分钟算到期。
  - 记录坏了、认不出，就从现在起停 5 分钟，到期自己恢复。说的是「记录坏过，不知道之前有几次」，不说「连续 3 次没有通过」，详情多一项 `damaged: true`。
  - 弹框开着时次数文件被移走，再取消，按第一次算。上一版写的次数文件（格式 1、`failures / boot / at / id` 四项齐全、没有多余的）当作没有记录，不停 5 分钟；差一点都照旧算坏。
  - 读写不了时返回 `reason: "owner_count_unreadable"`，`file` 是真出问题的那一个：`owner-checks.json`，或锁文件 `owner-checks.lock`。锁文件被占着时另报 `reason: "owner_count_busy"`，最多等 5 秒，`next` 写怎么查是谁占着。锁文件必须是普通文件，打开时不等待，换成管道也不会卡住。
  - 界面显示还要等多久，可以再试，不会让人改去终端做。
  - 用例：`attempts` 单测；`v2_owner` 的 `three_dialogs_in_a_row_that_do_not_pass_are_followed_by_a_pause`、`what_never_became_a_dialog_does_not_count`、`a_dialog_counts_unless_macos_says_there_was_none`；`v2_smoke::a_new_process_does_not_bring_the_dialog_back`；Tauri `after_three_refusals_no_dialog_comes_up_for_a_while`。
- **自动化不会被卡住**：MCP、Web、后台、批处理调用者没有确认者，永远只拿到 `needs_local_confirmation`，不会触发任何系统框。
- **没有后门**：
  - 没有任何环境变量、配置项或参数能跳过验证。
  - 测试替身 `owner::testing` 按线程脚本化通过、失败、取消、不可用，并记录系统框文字；派生的 CLI 测试进程读 `CONTINUO_TEST_OWNER_AUTH`。替身只在 `cfg(test)` 或 `test-owner-auth` feature 下存在。
  - 这个 feature 只有三处 `[dev-dependencies]` 打开（core 自身、CLI、Tauri）。resolver 2 不会把它并进普通构建；release 构建带上它会 `compile_error!`。
  - `v2_owner_guard` 检查这些清单、门控和唯一的调用点。另手动核过：`cargo check --release -p continuo-core --features test-owner-auth` 编译失败，不带 feature 时通过。
- **新依赖**：只在 macOS 上编入，许可证是 MIT 或 Zlib/Apache-2.0/MIT，已登记在 `THIRD_PARTY_NOTICES.md`。
  - core 新增 `objc2` 0.6.5、`objc2-foundation` 0.3.2、`objc2-local-authentication` 0.3.2、`block2` 0.6.2，另带入 `objc2-encode` 4.1.0。
  - Tauri 新增 `objc2-app-kit` 0.3.2（`NSAlert`）。它和 `objc2`、`objc2-foundation` 原本就在 Tauri 的依赖树里。
- **用例**：
  - `v2_owner`：分档、通过、失败、取消、不可用、改计划后重放、自动化不触发系统框，以及经 `Service::call` 的 `repo.init`。
  - `v2_owner_guard`。
  - `owner.rs` 单测：系统框文字、LAError 映射。
  - `v2_smoke::a_script_owned_terminal_confirms_text_but_never_high_risk`：审查 B 的原反例。脚本自开伪终端回 y，高风险拿不到确认；低风险的 `reclaim --action restore` 仍然可以。
  - Tauri `the_webview_binding_alone_never_confirms` 和 `a_high_risk_confirmation_needs_the_dialog_and_then_macos`。
  - 原有用例里会批准高风险计划的确认者都加了 `owner_passes()`，让替身通过。§12.12 改成只为批准的那一个 Owner 请求放行一次。
- **剩余风险**：见 §9（能远程操控桌面又知道登录密码的人、合成点击、非 macOS、测试构建带替身）。

### 12.12 审查 B 复核 M3（b67916f）的 F1–F4、F6、F7 第一点

复核报告结论是 M3 能合、F1 必修。本轮改了 F1、F2、F3、F4、F6 和 F7 第一点；F5、F7 另两点和 `repo.join` 的说明记在 §6。

- **F1 确认文本转义**（新 `V/contract/display.rs`）：
  - `display_safe` 把 C0/C1 控制字符（含 ESC、`\r`、`\n`、`\t`）、方向控制（U+202A–202E、U+2066–2069、U+061C）、零宽和不可见字符（U+200B–200F、U+2028–2029、U+2060–206F、U+FEFF、软连字符、Hangul 填充符、Tag 字符等）换成可见转义：`\n`、`\r`、`\t`、`\x1b`、`\u{202e}`。单行超过 400 个字符截断，末尾加 `…`，不会切开转义。函数是幂等的。
  - `authorize` 构造 `ConfirmationRequest` 时，`summary` 每行和每个效果的 `detail`、`path`、`entry` 都先脱敏再过 `display_safe`。`needs_local_confirmation` 的详情也用这份请求；`repo.join` 第二道过期时自己拼的详情同样过滤。
  - 三个出口只用这份请求：CLI `terminal.rs`（提示抽成 `prompt()`）、Tauri `dialog_text`、`owner::reason`。
  - 用例：`display.rs` 单测；`v2_owner::a_hostile_server_name_reaches_every_confirmation_surface_escaped` 把报告里的恶意 MCP 名写进临时 HOME 的 `.claude.json`，走真实的 `import.batch_preview` 和 `import.batch_commit`，检查请求的每一行和系统框文字都不含原始控制字符，名字以转义形式出现；CLI `terminal::tests::a_hostile_name_reaches_the_terminal_only_escaped` 和 Tauri `a_hostile_server_name_reaches_the_dialog_only_escaped` 用 `authorize` 造出的请求检查终端文字、对话框标题和正文、系统框文字，没有哪一行以「确认 repo.init」开头。
- **F2**：删掉 `Proof::issue/redeem` 和进程内的随机数表。一次性的真实来源写进 `owner.rs` 模块注释和 §12.11：每次 `authorize` 重新验证这一个请求；`Confirmation` 不再 `Clone`，被这一次 `commit` 消耗。
- **F3 操作 × 档位表**（`tests/grades/mod.rs`）：
  - 表里每行是一个操作（同一操作多种情况分行），列出这次调用依次问到的每道确认和它的档位：`repo.init`（带远端）、`repo.join` 两道（Owner、Presence）、`device.setup`、`recovery.create`、`device.request`、`device.approve`、`device.confirm_recipient`、`device.revoke`、`secret.set`、`secret.publish`、`secret.forget`、`secret.grant`、`library.encrypt`、`import.batch_commit`（MCP）、`local.takeover`、`local.takeover_revert`（带不带 `keep` 都是 Owner）、`local.apply`（含脚本和 MCP 是 Owner，纯文字不问）、`local.rollback`（写回脚本是 Owner，只删除是 Presence，纯文字不问）、`sync.decide` 接受脚本（Owner）、暂缓和撤回（Presence）、`local.reclaim` 还原 MCP（Owner）、还原文字和 `unmanage`（Presence）、`layout.select`（Presence）。和复核报告实测的档位一致。
  - `grades::check` 包住测试里一次真实的 `Service::call`，核对确认的顺序和档位，并核对 macOS 系统框恰好每道 Owner 一次、写着那个操作。所在用例：`v2_sync_wiring`、`v2_c2`、`v2_c4_wiring`（新增 `resolving_a_hand_edited_connection_is_graded_by_what_it_does`；撤回用例先暂缓再撤回）、`v2_d1`。`v2_owner_guard::every_grade_row_is_checked_by_a_real_call` 要求表里每行都有调用。
  - 替身去掉了全局的 `set_default`。测试的确认者批准时调 `owner::testing::approve`（或用 `OwnerPresent` 包一层），只给这一个 Owner 请求排一次「通过」；Presence 请求什么都不排。档位低了，调用会因替身「不可用」失败；档位高了，表会多出一次系统框。`v2_owner_guard` 检查替身里没有 `set_default`、原子量这类全局开关。派生的 CLI 测试进程仍只读 `CONTINUO_TEST_OWNER_AUTH`。
- **F4**：`derive_effects` 在放宽权限时，如果原文件只有属主能读（组和他人位全为 0，如 0600），除 `visibility_expansion` 外再报一条 `secret_destination`（Owner）：agent 的令牌和认证就放在这种文件里。其余放宽只是 `visibility_expansion`（Presence）；§12.22 起，让其他人（others）能读或能写的放宽也算 `secret_destination`。用例 `v2_contract::host_derives_effects_from_the_final_diff`。
- **F6**：`system.version` 多一个 `owner_auth`：带替身的构建是 `test-double`，普通构建在 macOS 上是 `macos`，其他系统是 `unavailable`（`owner::mode()`）。CLI 第一次确认前，带替身的构建在 stderr 打一行 `continuo: warning: test build; ...`。`v2_contract` 检查测试构建报 `test-double`；`v2_smoke` 检查 stderr 警告只打一次、`call system.version` 报 `test-double`；`web/server.test.mjs` 要求网页服务用的二进制（`cargo build -p continuo-cli`）不是 `test-double`。
- **F7 第一点**：系统框文字在摘要第一行后面接高风险效果的种类计数，按种类固定顺序，一个就只写名字，例如「确认「接管」（确认码 3F9A-1C2E）：三家整批接管…；需要机主验证：可执行内容 5、MCP 连接 4、接管」。名字来自新的 `EffectKind::label()`。
- **和说明的差异**：F4 没有新增效果种类，复用 `secret_destination`（「谁能读到凭据」本来就归它），线上格式不变。表里的 `secret.*` 覆盖 `set`、`publish`、`forget`、`grant`；`device.*` 覆盖 `setup`、`request`、`approve`、`confirm_recipient`、`revoke`。

### 12.13 D2a：三页外壳和公共层（D2b–D2e 只看这一节就能开工）

> 2026-12-31 起主导航换成 7 个入口，新页面的目录、共用文件和写法看 `apps/desktop/src/pages/README.md`，样子看 `docs/interface-design.md`。本节讲的确认、草稿、出错、陈旧请求这些公共逻辑仍然有效，新页面照用；讲页面和目录的部分只适用于还没拆掉的旧界面。

0.7 的旧视图已全部删除（§6 审查 B L9）。§12.6 说的「确认界面归 D2」已在这里落实；App 的安全输入框见 §12.23。

**目录归属**（都在 `apps/desktop/src/`）

| 目录 | 谁改 | 现在有什么 |
|---|---|---|
| `library/` | D2b | `LibraryPage`：`compose.preview` 按组合列条目、用到它的落点、字数预算 |
| `machine/` | D2c | `MachinePage`：各落点状态，异常排前；`Layouts.tsx`：预览并切换布局，也是确认流程的参考写法 |
| `sync/` | D2d | `SyncPage`：四种状态和各项计数 |
| `onboarding/` | D2e | `ImportEntry`、`RestoreEntry`：真实扫描结果和可复制的终端命令 |
| `App.tsx`、`main.tsx`、`Navigation.tsx`、`api.ts`、`operations.ts`、`common/`、`style.css` | 冻结 | 要改先问协调者 |

- 每个目录只保留 `index.tsx` 的导出名（`LibraryPage`、`MachinePage`、`SyncPage`、`Onboarding`），里面怎么拆随意。
- 页面只从 `"../common"` 引入。不直接引 `@tauri-apps/api`，不自己写 `fetch`。
- 页面专用的样式放自己目录的 `.css`，类名加页面前缀，只用 `style.css` 顶部的颜色变量，深色模式才会跟着变。先看 `style.css` 里有没有现成的：`rows`、`split`、`facts`、`tag`、`notice`、`inset`、`actions`、`muted`、`not-yet`。
- 测试放在被测文件旁边，`npm run test:ui` 收 `src/**/*.test.{ts,tsx}`。

**导航**

- 主导航只有「知识库、本机应用、同步」（`Navigation.tsx` 的 `PAGES`），不能加第四页。页内分区用 `Tabs`。
- 外壳启动时读 `sync.status`：返回 `not_found` 就是没有库，只显示「从这台电脑导入」「从私有仓恢复」；其他错误照样进三页，由页面显示错误。
- `useShell()` 给出 `sync`、`syncError`、`refresh()`（重读状态、agent 和布局）、`refreshing`、`openPage(page, part?)`、`openEntry(entry)`。后两个会先问没保存的草稿。
- 入口组件收 `EntryProps`：`onBack()` 返回，`onDone()` 表示库已建好、去知识库。库在入口中途建好时入口不会自己消失，由入口决定何时 `onDone()`。
- 换页后焦点落到新页的 `h1`，所以每页都要用 `Page`（或自己放一个 `<h1 tabIndex={-1}>`）。

**读数据**

```tsx
const { can } = useConnection();
const plan = useLoad(
  can("local.plan") === "ready" ? `${target}@${sync?.head}` : null,
  () => call<Plan>("local.plan", { target }),
);
// plan.data / plan.error / plan.loading / plan.reload()
```

- `call(method, params)` 只用来读。`method` 只能是 `operations.ts` 里的名字，写错编译不过；`operations.test.ts` 拿真实 CLI 的目录和它双向比对，还检查页面用到的操作服务都已实现。请把操作名直接写成字符串字面量，这样检查才扫得到。
- `useLoad(key, load)`：`key` 要包含决定内容的一切（条目、落点、`sync.head`）。`key` 一变旧内容立刻消失，晚到的旧回答不会覆盖新的；`null` 表示不读。
- 按钮触发的读取用 `useLatest()`：`const isCurrent = latest.begin()`，等结果回来先看 `isCurrent()`。
- `can(method)` 返回 `ready`、`off`（网页没开这个权限）或 `not_provided`（服务还没实现）。不是 `ready` 就不要放按钮，写明原因或用 `NotYet`。
- 错误一律 `<ErrorNotice error={e} retry={…} />`：中文说明加下一步，服务原文和错误码折叠在「排查信息」里。要文字用 `describeError(e)`。不要显示 `error.message`。

**做改动和本机确认**

```tsx
const run = useLocalAction();
const outcome = await run("layout.select", { layout, plan: preview.digest });
```

所有改动都走 `run`，不要用 `call`。它负责整个确认过程：弹窗显示核心给出的摘要、效果和确认码；App 里再由 Rust 弹原生对话框，高风险的还要 macOS 验证机主；连续几道确认（`repo.join`）会逐道问。页面只处理结果：

| `outcome.status` | 意思 | 页面要做的 |
|---|---|---|
| `done` | 已完成，结果在 `data` | `refresh()` |
| `cancelled` | 关掉了，或原生对话框、macOS 验证没通过；已经提示过 | 保持原样 |
| `stale` | 确认前内容变了；已经提示过 | 重新读预览，让人再看一遍 |
| `elsewhere` | 要到 App 或终端里做；命令已经给出 | 保持原样 |
| `failed` | 其他失败 | `<ErrorNotice error={outcome.error} />`，再 `refresh()` |

- `cancelled`、`stale`、`elsewhere` 都没有做任何改动。`failed` 不一定：例如同步可能已经存进本机、只是推送被拒；`connection_lost` 则是结果未知。所以失败后要重读状态，不要自己写「没有改动」。
- 浏览器永远不能确认，只显示同一份摘要和确认码，引导到 App 或终端。终端命令由 `terminalCommand(method, params)` 生成，参数里有控制字符或不可见字符时不给命令。
- 参数里不能放密钥或口令：命令会显示在屏幕上。
- 参数里有 `plan`、`preview`、`version` 或 `expected`，说明人看过的是某一版。这一版过期时 `run` 不会拿同一个值重试，一定交回页面重新读。

**草稿**

- 编辑器里写 `useDraft(dirty, "「护栏」")`。换页、开入口、关浏览器标签时会自动拦下来问，并说出是哪一份。
- App 里关窗口、Cmd+Q、从 Dock 退出、注销也会拦：弹出原生对话框「放弃没保存的修改？」，默认是「继续编辑」。网页只把没保存的有几处告诉 Rust（命令 `drafts`），不传内容和名字，所以框里只写几处。页面不用另外做什么。
- 同一页里换条目要自己问：`const leave = useLeave(); if (await leave()) setSelected(id);`。
- 存好后把 `dirty` 变回 `false`。

**四种状态**（不能互相代替）

`<SaveStates states={saveStates(sync, local)} />` 分别显示「已存到本机」「已推到 Git」「原生文件已写」「需在 agent 中重新加载」。`local` 是 `local.status` 的结果，没有权限时不传，改按同步记录判断。最后一项永远是「看不到」：服务没有 agent 是否已加载的信号，不要在界面上声称已生效。

**agent 和落点**

`useAgents()` 给出 `agents`、`instances`、`layouts`、`layout`（本机在用的布局）、`loading`、`layoutsError`、`scanError`、`reload()`，都来自 `local.scan` 和 `layout.list`。显示用 `<AgentLabel agent landing />`，不认识的 agent 用通用图标，功能一样。不要写死 agent 名字或数量。

落点的名字用 `<LandingLabel agent landing />`，只要文字用 `useTitle()`：服务给了标题就显示标题，没有才退回上面的写法。

**四处页面共用的显示**（`common/`，不要在页面里再写一份）

- 路径一律 `<PathText path />`：主目录写成 `~`，太长时省掉中间，悬停或点一下看全。确认框里仍是完整路径。
- 后端返回的句子一律走 `<Said text />`（`common/plain.tsx`）：给命令行用的操作名、参数名和英文原因换成页面自己的话，路径按上一条写，原文需要时收进「详细」。`Listed` 已经带上。后端加了新的给命令行用的句子，就在那里的表加一条。确认框和「排查信息」照旧显示原文。
- 导入时自动起名的密钥（`import-…`）用 `secretName()` 按用到它的连接来称呼，编号放小字。
- `<Files />` 列文件和差异，`<Effects />` 列影响（中文名在 `effects.ts`，不认识的写「未知影响」），`<Degradations />`、`<Listed />`、`<Bullets />`、`<Fold />` 列其他内容。`<Said />` 只把「中文: english」的前半句放在外面。
- 原生文件、路径、名字里的字先过 `visible()`、`oneLine()`，看不见的字符会写出来。
- `<TakeoverPlan />` 是完整的接管计划，首次使用向导和本机应用页用同一个；接管按钮由页面自己放。
- 读数据时用 `patient(read)`，遇到 `busy` 会等一会儿再问；改动不能包在里面。
- `lab.testing.ts` 的 `Lab` 是测试夹具：临时 HOME、真实 CLI、真实 Web 桥接。`lab.invoke` 顶替 App 的两个命令，确认内容和结果都来自真实服务。在 Mac 上要做确认，CLI 必须带机主验证替身（用 `CONTINUO_TEST_CLI` 指定），否则直接报错，不会弹出系统验证框。要机主验证的用例写在 `*.real.test.tsx` 里，用 `test.runIf(ownerDouble())`；CI 的 `desktop-renderer` 另编一个带替身的 CLI，按这个文件名跑全部，有一条被跳过就算失败，`test:ui` 里没有替身才跳过。`desktop-native` 检查编出来的 App 和发布版 CLI 里没有替身。确认内容是从终端文字里读出来的，改终端的确认文字（§12.22）要同时改 `lab.testing.ts` 的 `requested`。

**其他公共组件**

`Page`、`Panel`、`Reload`、`NotYet`、`Empty`、`Tabs`、`HelpTip`、`Icon`；`Modal`（原生 `<dialog>`，把安全的按钮标上 `data-autofocus`）；`CopyLine`（可复制的一行命令）；`DiffView`（显示服务给的统一 diff）；`MarkdownView`、`MarkdownEditor`（不渲染 HTML，不加载远程图片）。

**还没有的**

- `secret.set`、`recovery.create` 在 App 里可以直接做：`run` 照常返回结果，输入框是 App 的原生窗口（§12.23）。网页版仍得到 `elsewhere`，引导到 App 或终端。
- `library.*` 读写和 `adapter.list` 已经接上，用法见 §12.14。公共层 `useAgents()` 还是把 ID 拼成名字（`claude-code` → Claude Code），没有改用 `adapter.list` 的名字。
- 确认摘要、效果说明是核心给的中文原文，界面照原样显示，不改写，免得和原生对话框里的不一致。
- `repo.join` 第二道确认现在和第一道一样带 `code` 和 `assurance`（§12.14）。界面直接用 `code`，不再自己算。
- 没有浏览目录的操作，所以旧的目录选择器删了。选目录要等服务提供，或让人输入路径。
- 退出时的拦截（`src-tauri/src/leaving.rs`）测到了 AppKit 问委托、草稿数变化和两种回答，没有在真实 App 里点过窗口和对话框，留给真机验收。强制退出、崩溃和断电拦不住，草稿不落盘。

**测试**

`App.test.tsx` 用真实 Web 桥接、真实 CLI 和临时 HOME 跑：没有库、三页、浏览器不能确认、只读网页、用过的启动地址。`common/` 里的测试覆盖草稿保护、陈旧请求、App 确认的取消、过期、验证失败和不可用（只替换 Tauri 的 `invoke`）、错误文案覆盖全部错误码、四种状态。先跑 `cargo build -p continuo-cli --locked`；跑过 `cargo test` 后要重新构建，否则网页测试会发现二进制带替身。

### 12.14 知识库读写、`adapter.list`（D2b 只看这一节就能开工）

实现在 `V/service/entry_ops.rs`、`adapter_ops.rs`、`file_view.rs`；端到端测试在 `tests/v2_library_ops.rs`，加密条目在 `tests/v2_c2.rs`。

| 操作 | 权限 | 确认 | 做什么 |
|---|---|---|---|
| `library.list` | read | 不需要 | 列出 `main` 里的全部条目，没人用的也在内 |
| `library.read` | read | 不需要 | 读一个条目，或技能里的一个文件 |
| `library.preview`（新增） | read + admin | 不需要 | 预览写入、删除或改名：仓库文件、落点、原生文件 diff、字数预算 |
| `library.write` / `delete` / `rename_id` | write | 按实际效果 | 提交到本机 `main`，再跑一轮 C4 |
| `adapter.list` | read + admin | 不需要 | 适配器、本机找到的 agent、当前布局的落点和标题 |

`library.preview` 要管理权限，因为它会给出原生文件的路径和内容。

都读 `main`，不读工作树：工作树可能因为等待确认而落后，也可能有没审过的手改。另一个操作占着本机锁时会排队，等满 10 秒才返回 `busy`，那时稍后重试。

**`library.list`** `{kind?}`，`kind` 是 `note`、`skill`、`mcp`、`set`、`layout`

```json
{"head": "44cb…", "entries": [
  {"kind": "note", "id": "guardrails", "title": "护栏", "description": "…", "version": "e700…",
   "sets": [{"id": "common", "use": "always"}], "layouts": ["default"],
   "encrypted": false, "vendor": false}]}
```

- `title` 总有值：标题、技能名或 ID。`description` 没写就没有这个字段。
- `sets[].use`：`always`、`on_demand`（另有 `when`）、`manual`、`skill`、`mcp`。`sets` 和 `layouts` 都是空的，就是没被用到。
- `sets[].only`（可选）：`["claude-code"]`，这个组合只把它给列出的 agent；没有这个字段就是都给。`layouts` 已按它筛过：布局里没有这些 agent 的落点就不列。
- 技能另有 `required_by`（因为依赖而被装上时）；公共集有 `common: true`。
- 加密条目只有元数据：`encrypted: true`，标题就是 ID，没有描述。
- `version` 是条目内容的摘要，编辑时原样传回 `expected`。

**`library.read`** `{kind, id, path?}`：返回列表里的那一行，加上

- `path`、`content`：原文。技能默认给 `SKILL.md`，用 `path` 读其他文件，路径相对技能目录。
- `content` 为 `null` 时有 `unavailable`：`encrypted`、`binary`、`too_large`（超过 512 KiB）。
- `fields`：解析好的字段。笔记是 frontmatter，技能是 `skills.d` 元数据，组合、连接、布局是整个文件。做表单用它。
- `files`（技能）：`[{path, sha256, executable, len}]`。第三方快照的路径以变体名开头，如 `default/SKILL.md`。
- `pins`（第三方技能）：`[{variant, repo, commit, subdir, license}]`，锁里记的来源，读它不联网。

**`library.preview`** `{action, kind, id, …}`，`action` 是 `write`、`delete`、`rename_id`、`encrypt`（见下面「加密前的预览」）

- 写组合时可以不传 `content`，改传 `fields`：和 `library.read` 返回的 `fields` 同形，改完原样传回，服务端写成规范 TOML。两者只能传一个，`fields` 只用于 `kind: "set"`。改「给谁用」就是改 `fields.only`：`{"notes": {"<id>": ["codex"]}, "skills": {…}, "mcp": {…}}`，去掉键就是都给。条目从组合里移走时，它的键由服务端去掉；键指向这个组合没用到的条目，返回 `invalid_format_v1`。
- 改 `only` 照样按真实落点算：从某家拿走算移除，给更多家按新增内容的效果分档，都在 `targets` 里列出。
- 写：`content`；技能可加 `path`（默认 `SKILL.md`）、`executable` 和 `from`。删除不用别的参数；技能加 `path` 就只删这一个文件。改名加 `new_id`。见下面「技能里的单个文件」。
- `expected` 可以不传，按当前版本预览；传了就要对得上，否则 `plan_changed`。

```json
{"action": "write", "kind": "note", "id": "guardrails", "new_id": null,
 "head": "20a9…", "plan": "b65b…", "version": "e700…", "next_version": "36c5…", "unchanged": false,
 "tier": "auto", "assurance": null, "effects": [],
 "changes": [{"path": "notes/guardrails.md", "change": "modify", "diff": "--- a/…"}],
 "sets": [{"id": "common", "use": "always"}], "layouts": ["default"],
 "targets": [{"target": "claude-code", "title": "Claude Code", "agent": "claude-code", "persona": null,
   "items": ["claude-code:always:guardrails"], "class": "auto", "reasons": [], "effects": [],
   "budget": {"before": {"resident_chars": 37, "index_chars": 0, "estimated_tokens": 10},
              "after": {"resident_chars": 50, "index_chars": 0, "estimated_tokens": 13}},
   "files": [{"path": "/…/.claude/CLAUDE.md", "locator": "<!-- continuo:start -->", "change": "modify", "diff": "…"}]}]}
```

- `plan` 是这次预览的摘要，提交时原样传回。
- `tier`、`assurance`：提交时要不要确认。`assurance` 是 `null`（不用）、`presence`（本机确认）、`owner`（macOS 验证机主）。
- `changes` 是仓库里的文件。改名和删除会把引用它的组合、布局和删除标记一起列出来。不给 diff 时有 `unavailable`；diff 太长被截断时有 `truncated: true` 和 `unavailable: "too_large"`。
- `changes[].executable`：这次改动会改变执行位时才有，是改完以后的值。只改执行位时没有 diff，`unchanged` 仍是 `false`。
- `sets`、`layouts` 是改动前用到它的组合和布局，删除、改名前要显示给人看。
- `targets` 只列本机会受影响的落点。`class` 是写入后怎样生效：`auto` 立即生效；`confirm` 冻结，等 `sync.decide`；`ask` 冻结，因为原生文件被手改过；`pause` 判断不了效果，不能接受。原因在 `reasons`。
- `class` 和 `reasons` 已经算上写原生文件带来的效果（新建链接、共用内容多了读者），和写入后那一轮用的是同一段判断（§12.19）。一个落点里几条结果不同时，`class` 取最严的；轮次按条目处理，其中的纯文字仍会先生效。
- `files` 是接受这次改动以后的样子。落点还没应用过，或换了位置，只能整个接受，所以显示整个落点，不只是这次改到的条目。
- `targets[].waiting`：本来就冻结或钉住的条目，这次写入不会让它生效。
- `targets[].also`：`[{item, class, reasons}]`，这次没改到、但本机还没生效的条目，写入后那一轮会一起处理。刚导入、还没应用过时一定会有。`items` 为空的落点就是只因为它才列出来的。`files` 已经算上其中 `auto` 的部分。
- `targets[].error`：这个落点算不出文件，附错误码和说明。
- `items` 也会因为整个落点换了目录而为空：内容没变，`files` 里有新旧两处的路径。
- `unresolved`：`[{target, title, agent, code, message, details}]`，现在算不出影响的落点和原因，例如缺变量、agent 不在。它们不影响 `targets` 里的其他落点。`targets` 为空而这里不为空时，页面写「暂时算不出影响」，不要写「没有影响」。自己停用的落点不列。确认正文里也有一行「暂时算不出影响的落点」。

**`library.write`** `{kind, id, content | fields, path?, from?, executable?, expected?, plan?}`；**`library.delete`** `{kind, id, path?, expected, plan?}`；**`library.rename_id`** `{kind, id, new_id, expected?, plan?}`

```json
{"kind": "note", "id": "guardrails", "commit": "2ca0…", "written": true, "version": "36c5…",
 "changes": [{"path": "notes/guardrails.md", "change": "modify"}],
 "apply": {"applied": [{"target": "claude-code", "slot": "always", "id": "guardrails"}], "held": [], "record": "ac4b…"},
 "next": "the commit stays on this machine until sync.run publishes it"}
```

- 只提交到本机，`sync.run` 才推送。内容没变时 `written: false`，没有新提交，`apply` 为 `null`。
- 提交后在同一事务里跑一轮 C4：纯文字按现有规则自动生效，用 `apply.record` 可以 `sync.undo_apply`；其余冻结在 `apply.held`，到同步页处理。`apply.error` 表示已经提交、但那一轮没跑成，下次同步会补上。
- `apply.held` 是这台电脑上**全部**在等决定的条目，不只这次保存造成的。每行有 `item`（传给 `sync.decide`）和 `new`：`true` 是这一轮才开始等，或者等的版本变了；`false` 是之前就在等。所有返回 `apply` 的操作都一样。
- 所以高风险改动要确认两次：先确认写进库，再用 `sync.decide` 确认在本机生效。

| 错误码 | 什么时候 | 页面怎么办 |
|---|---|---|
| `plan_changed` | `expected` 或 `plan` 过期，没有写入 | 重新读，让人再看一遍 |
| `already_exists` | 没传 `expected` 而条目已存在，或这个 ID 被删除过 | 换 ID，或先读再改 |
| `external_change` | 工作树里同一个文件有没提交的手改，或者有别的文件、链接占着它要用的位置（`details.paths`） | 先处理手改 |
| `blocked` | 加密条目、第三方快照、本机正在用的布局、公共集、还有别处依赖它、改完后某个落点无法渲染（`details.targets`） | 说明原因 |
| `scan_rejected` | 内容像密钥 | 改用 `secret.*` |
| `invalid_format_v1` | 格式不对，或引用了不存在的条目 | 显示说明；`details.field` 有值时标出那个字段（见下） |
| `out_of_scope` 等，带 `details.reason: "skill_file"` | 技能里的单个文件：名字不能用、重名、不能这样改（见「技能里的单个文件」） | 直接显示 `message` 和 `details.next` |
| `needs_local_confirmation` | 要确认；MCP、后台和浏览器不能自批 | `useLocalAction` 已处理 |

**技能里的单个文件**（`library/files.rs`，用例 `tests/codex_landings/files.rs`、`apps/desktop/src/library/files.real.test.tsx`）

| 要做的 | 怎么传 |
|---|---|
| 新增、改内容 | `library.write` `{kind: "skill", id, path, content, executable?, expected}`。不传 `executable` 时，已有的文件保持原样，新文件不能直接运行 |
| 改名，可以同时改内容和执行位 | 同上，再加 `from`：原来的路径。`content` 是新文件的全部内容，内容没变也要传。两处在同一个提交里 |
| 只改执行位 | 内容照原样传，加 `executable` |
| 删除 | `library.delete` `{kind: "skill", id, path, expected}`。技能本身和它的编号都还在，不留删除标记 |

- `expected` 是整个技能的版本。技能里别的文件在别处改过，也是 `plan_changed`，重新读一次再来。
- `library.write` 会直接换掉已有的同名文件。页面做「新增」时要自己先对照 `files`，已经有就不发。
- 自己的技能才能改。第三方快照、整份加密的技能返回 `blocked`。`SKILL.md` 只能改内容，不能删、不能改名。
- 只能写不超过 512 KB 的文字。已有的二进制和更大的文件只能删，写和改名都返回 `blocked`。删掉二进制时，`skills.d/<ID>.toml` 里对应的 `binary_sha256` 一起去掉。
- 名字不能用时返回 `out_of_scope`：跑出技能目录或没写完整（`..`、开头的 `/`、多余的 `/`）、反斜杠和冒号、控制字符和看不见的字符、Git 自己用的名字（`.git`、`.gitignore` 等，不分大小写）和 `.DS_Store`、不是 NFC 的写法。
- 位置不能用时返回 `already_exists`：已经有这个文件、和现有的文件或文件夹只差大小写（只改大小写的改名也算）、要当文件夹用的是一个文件，或者反过来。
- 上面这些的 `details` 都是 `{reason: "skill_file", next}`，`message` 和 `next` 是给人看的中文，可以直接显示。预览和写入给一样的结果。库里没有软链；知识库文件夹里有人放了链接、挡着新文件的位置时，是 `external_change`，不会顺着写出去。
- 内容照旧先扫一遍，像密钥的、带本机路径的返回 `scan_rejected`。
- **档位不变**：新增、改、删脚本等非 Markdown 文件和执行位的变化，存进库要机主验证，存好以后各落点先冻结，再到同步页逐个确认；新增、改 Markdown 照原来的规则，纯文字不用确认。删除和改名一定要本机确认：Markdown 是 `presence`，提交以后装成链接的落点马上生效，装成副本的落点要从 agent 目录里删文件，仍然先冻结，到同步页再确认一次。
- 链接装的和装副本的落点都会更新；文件从库里删掉、在这台电脑上生效以后，agent 那边也没有了。副本里有手改的，照常先处理手改。

**哪个字段不对**：`invalid_format_v1` 的 `details` 是 `{path, field?, line?}`，`message` 是中文说明，都不含填写的值。

- 连接（`mcp`）给 `field`：`transport`、`url`、`command`、`args`、`cwd`、`targets`、`targets.exclude`、`x`，或者 `headers.<名字>`、`env.<名字>`。名字不像普通的变量名、或者像密钥时，只写到 `headers`、`env`。
- TOML 本身写错时给 `line`；少了必填字段时另有 `field`。有不认识的字段时不重复那个名字，只列出可以用的。
- 其他种类的格式错误大多没有 `details`，照常显示 `message`。

```json
{"code": "invalid_format_v1",
 "message": "mcp/press.toml: headers.Authorization：这里放的是密钥，要写成引用 ${secret:名字}，不能直接写值",
 "details": {"path": "mcp/press.toml", "field": "headers.Authorization"}}
```

**编辑一条笔记**

```tsx
const entry = await call<Entry>("library.read", { kind: "note", id });
const edit = { kind: "note", id, content, expected: entry.version };
const preview = await call<Preview>("library.preview", { action: "write", ...edit });
// 给人看 preview.changes、preview.targets，再提交：
const outcome = await run("library.write", { ...edit, plan: preview.plan });
```

- 新建：不传 `expected`。写一个没用过的 ID，再编辑组合把它加进去。
- 编辑组合、连接、布局：`content` 是整个 TOML 文件。组合会按固定格式重新存一遍，注释不保留。JSON 的字符串和字符串数组就是合法的 TOML，可以直接用 `JSON.stringify` 拼。
- 多行内容在浏览器里要确认时，给不出终端命令，因为命令里不放换行。这时请人到 App 里做。
- 预算按 `targets[].budget` 显示；要看整个落点的组合仍用 `compose.preview`。

**分档**：看实际效果，规则和收到远端改动时相同。纯文字笔记和组合里加减文字条目不用确认。动态命令、`@` 导入、技能脚本、可执行位、`SKILL.md` 里除 `name`、`description` 外的字段、MCP 连接都要确认；其中可执行内容、连接和密钥去向要机主验证。删除、改名和改布局的落点总要本机确认，只改布局的标题和说明不用。

**`adapter.list`** `{}`

```json
{"layout": "default", "adapters": [
  {"id": "claude-code", "name": "Claude Code", "api": 1, "source": "builtin", "trusted": true,
   "supported_versions": ">=1.0, <3.0",
   "instances": [{"home": "/…/.claude", "native_profile": null, "version": "2.1.0", "support": "supported", "writable": true}],
   "landings": [{"id": "claude-code", "title": "Claude Code", "home": "/…/.claude",
     "native_profile": null, "persona": null, "status": {"state": "ready"}}]}]}
```

- `name` 来自适配器清单。库里带的适配器 `source: "library"`、`trusted: false`，只列名字，不会运行。
- `support`：`supported`、`unsupported`（能导入，不能写）、`unknown`（没读到版本号）、`asking`（页面还在等它答，见 §12.27）、`no_answer`（装着，但这次没答上来，再读一次就好，见 §12.27）。
- `landings` 是当前布局里的落点。同一个 agent 只有一个落点时，标题就是 agent 名；有几个时加上组合标题或 profile，如「Claude Code · 工作」；还分不清再加 ID。
- 没有库时也能用，`layout` 为 `null`，`landings` 为空。

**`repo.join`**：第二道确认的 `details` 和第一道一样有 `code`、`assurance`。

**档位表**（`tests/grades/mod.rs`，审查 B 复核 N3）：补了 `sync.undo_apply`、`import.commit`、`library.*` 三个写操作，以及原来漏掉的 `repo.remote`、`sync.unpin`、`sync.acknowledge`、`sync.resolve`、`sync.repair`、`sync.rebuild`、`sync.remove_path_backup`。守卫测试会检查目录里每个 `Always` 操作都有档位，没实现的三个单独列名。`local.apply` 归 `jEasyn1212/m1-local-ops`。

**还没有的**

- 技能的 `skills.d` 元数据（依赖、互斥、变体）不能在这里改；技能里的二进制文件只能删，不能加、不能换。
- 加密条目不能在这里改正文，第三方快照只读。
- 恢复被删除的 ID 没有入口；同一个 ID 不能重新使用。
- 加密条目不能用 `library.delete`、`library.rename_id` 删除或改名（`blocked`）。先从组合里拿掉，本机的明文就会撤除（§12.21）。

**加密前的预览**：`library.preview` `{action: "encrypt", kind: "note"|"skill", id, expected?}`

返回的字段和上面一样，不同的地方：

- `notice`：写全加密以后还剩明文的地方，页面要原样写出来：Git 历史（这台电脑和私有仓）、Continuo 的备份、本机清单里正在用的和能撤回的版本、agent 自己的文件。库工作目录里的原文和本机清单里等你决定的那份，加密成功后当场清掉（见下面）。
- `readers`：本机用到这个条目的落点 ID。加密后它们照样读得到，写进 agent 的仍是明文，只是文件只有本人能读。
- `targets` 只列本机文件会变的落点。写在指令文件里的文字内容不变，`items` 为空；链接到库里的技能会换成一份私有副本，`class` 是 `confirm`。这些改动不在加密的这次确认里，`library.encrypt` 返回的 `apply.held` 列出它们，用 `sync.decide` 接受。
- `tightens`：`[{path, from}]`，加密成功后会收紧权限的本机文件，`from` 是现在的权限，写成 `"0644"`；没有就是 `[]`。范围见下面。
- 不给任何 diff：`changes[]` 和涉及这个条目的 `files[]` 都是 `unavailable: "encrypted"`。
- `plan` 和 `next_version` 是 `null`。每次加密的密文都不同，没有可以预先绑定的摘要；`library.encrypt` 的参数仍是 `{kind, id}`，由它自己的确认绑定，`tier` 是 `confirm`、`assurance` 是 `owner`。

**加密时收紧权限**：`library.encrypt` 推送成功并核对过以后，在同一次操作里把已经含这一条的本机明文文件收紧为仅本人可读（`secrets/encrypt/tighten.rs`）。

- 范围是归属记录里来源包含这一条、别的账户还有权限的普通文件。只去掉组和他人的权限位，内容不动。软链不顺着改，软链装的技能照旧等同步后确认。
- 每个文件和前后的权限都写在确认框里，也绑进确认，档位不变，仍是机主验证。绑定的是第一次确认时的清单（`Ctx::confirmed`）：确认以后哪个文件变了，只跳过它，加密照样算成功。
- 推送失败或结果不明时一个都不动。结果不明的那次，清单跟着待发布记录保存，以后核对出已经发布（`Vault::reconcile`）时，按同一份清单收紧。
- 每个文件单独写，走同一个写入器，有自己的备份、日志和回执。一个写不了不影响别的。
- 在别处还有一个硬链接的文件收不紧。预览里 `tightens` 的那一行多一个 `why`（中文，可以直接显示），确认框里写的也是「收不紧，别的账户还能读」和原因。
- `library.encrypt` 的返回多两个字段：`tightened: [path]`；`not_tightened: [{path, reason, why?}]`，`reason` 是 `edited`（确认以后内容或权限变了、被删掉或换成了别的）、`denied`（系统不让改）、`hard_link`（这个文件在别处还有一个硬链接，带 `why`）或 `failed`（其他）。没收紧的文件会出现在 `local.status` 的 `readable_by_others` 里，下次 `local.apply` 再收紧；被手改过的先按手改处理。
- 推送失败或结果不明时不给这两个字段。已经发布、只是删本机原文没成功的错误（`details.published: true`），两个字段在 `details` 里。
- 发布成功以后，在同一把锁里接着跑一轮本机应用（和 `sync.run` 的后半段是同一段代码，不取回、不推送），返回里的 `apply` 就是那一轮的结果。库工作目录当场前进到加密后的提交，原文文件随之删掉；以明文等待决定的那一份，也当场从本机清单（`effective.json`）里去掉。这一轮守的门槛和后台自动同步一样（`repo_ops::followed`）：还没确认过「自动应用」说明时，只清明文，agent 文件的内容一个都不改，本来会自动写的留给下一次同步（上面说的收紧权限不等这个，当场就做）；没应用过或已退回的落点、版本不支持的 agent、内容要人确认的条目，都照旧不写。那一轮出错，或者工作目录没能前进时，加密照样算成功，`notice` 改成写明这次没清掉、什么时候才没有：出错时是下一次同步成功后，后面附上出错的原因，`apply` 是 `{error}`；有别的改动在等决定时，是决定以后。
- 这种回执带 `tightens: true`，普通回滚不选它，指定它返回 `not_found`，`local.receipts` 不列。更早的写入照常可以回滚，见 §12.20 的「文件权限」。

已经加密的条目、第三方快照返回 `blocked`；`note`、`skill` 以外的种类返回 `invalid_params`。这台电脑还不是批准过的成员设备时返回 `blocked`，`details` 是 `{"reason": "no_recipients", "next": "recovery.create"}`。

**从 agent 里拿掉**：`library.preview` 的 `targets[].files` 会列出要删的文件、链接和要改的配置文件。提交后这些条目在 `apply.held` 里，agent 的文件还没有动。用 `sync.decide` 接受以后才真正删掉，页面到那时才能写「已从 agent 移除」。改名会得到两条等待：先接受旧 ID，再接受新 ID。

### 12.15 同步页的只读字段和 `version`（D2d、D2e 只看这一节就能用）

只加了返回字段和两个可选参数，权限要求和确认规则都没变。带库内容的字段只在 `sync.held` 里，它要管理读权限，MCP 默认的只读权限读不到。

**`FileChange`**：下面 `changes` 里的一项。

```json
{"path": "skills/tidy/SKILL.md", "change": "create|modify|remove", "diff": "@@ …", "truncated": true}
{"path": "notes/diary.md.age", "change": "modify", "unavailable": "encrypted|binary|too_large"}
```

- `diff` 是统一 diff，脱敏和路径处理与 §12.16 的 `diff` 同一处代码，但库里的 TOML 照原文比较，不是只列键名，不然看不出命令和地址改成了什么。没有 `diff` 时看 `unavailable`。diff 太长时只给前一部分，或者不给，同时标 `truncated: true` 和 `unavailable: "too_large"`。
- 上限：每边 512 KiB，每个 diff 64 KiB，一次返回的 diff 合计 512 KiB，冲突两边的全文合计 2 MiB。
- 条目在比较的两个版本或现在的 `main` 里只要有一个是整文件加密的，就只给文件名，标 `encrypted`，以前的明文也不给。

**`sync.held`**

| 字段 | 内容 |
|---|---|
| `held[].version` | 这一项现在的摘要，由已批准版本、候选和是否删除算出，提交决定时带回去。接受这一条会连带接受别的条目时（`with`，§12.17），摘要把它们都算在内 |
| `held[].with` | 接受这一条时一起接受的其他条目，见 §12.17 |
| `held[].loads`、`held[].unloads` | 只有连接有，为 `true` 时才出现。`loads`：它直接读知识库目录里的代码，那里的新代码在等决定，只能和其他这样的连接一起决定。`unloads`：接受这一条以后它就不再读那里的代码，可以单独接受 |
| `code_changes` | 同一处代码变化挡住了多项时，可以一次决定的那几组，见 §12.17「同一处代码变化一次决定」 |
| `declined` | 你选了不要、或者接受后又撤回的代码改动，那几条连接和技能还在用旧的。不算进等你决定的数字，见 §12.17「都不要以后」 |
| `held[].changes` | `FileChange[]`，从这个落点现在生效的版本到最新候选。从组合里移除时，文件还在库里，但对这个落点是 `remove`。条目自己的文件没变时，列出引起变化的组合、布局或代码文件。历史里已经找不到旧版本时是 `null` |
| `conflicts` | `[{entry, version, local, remote, keep}]`，`local`、`remote` 是 `{deleted, files: [{path, text?, unavailable?}], sets: [{id, title}]}`，只列两边不同的文件，`text` 是脱敏后的全文，`sets` 是这一边现在还有哪些组合在用它，没有标题时 `title` 就是编号。`keep` 见下面「一边删、一边改」，两边都还有这一条时是 `null`。同一批冲突要一起决定，所以 `version` 都一样。没有冲突，或冲突之后库又变了，就是空数组 |
| `records[].changes` | `FileChange[]`，这次应用改了什么。只有最新 20 条有，更早的和找不到版本的是 `null` |

**`sync.decide`、`sync.resolve` 的 `version`**：传 `sync.held` 里对应项的 `version`。现在的内容不是它，就返回 `plan_changed`，在问人之前就拒绝，没有写入；这一项已经不在了也一样。`accept`、`defer`、`revoke` 都支持。不传时行为和以前相同。`sync.decide` 接受时的确认摘要会列出 `create|modify|remove 文件`，在终端里确认的人也能看出改了什么。

**一边删、一边改**（P12）：删除一条时会在同一个提交里把它从各组合拿掉，所以选留下就把这些引用一起放回，选删除就从所有组合里去掉，包括改的那一边新加的。在哪台电脑上选，得到的内容都一样。

```json
"keep": {
  "back": [{"id": "common", "title": "共用"}],
  "gone": [{"id": "trip", "title": "出差"}],
  "replaced": [{"id": "work", "title": "工作", "by": "shelving"}]
}
```

- `back`：选留下会放回这些组合。装载方式、触发语和「只给某些 agent」按留下的那一边，位置挨着它原来的邻居。
- `gone`：原来也在这些组合里，但对方把组合也删了。不会恢复那个组合，要用就自己加到别的组合。
- `replaced`：对方其实是改名，组合里已经换成 `by`，不放回，免得同一段内容出现两次。留下的这一条还在库里，没有组合用它。
- 对方在删除之前就单独把它从某个组合拿掉的，不放回，也不列。删过不止一次、从历史分不清的，按放回处理。
- 三项都空，就是没有组合用过它。
- `sync.resolve` 的确认框会写「放回这些组合：…」「从这些组合里去掉：…」等同样的内容。放回以后仍按原来的规则分级，脚本和连接照样要在本机同意才生效。

页面用法：

```tsx
const outcome = await run("sync.decide", { item: h.item, decision: "accept", version: h.version });
if (outcome.status === "stale") reload(); // 重新读 sync.held，让人再看一遍
```

**`sync.status`**

| 字段 | 内容 |
|---|---|
| `repo_id` | 这个库的 ID，和 `repo.join` 返回的相同 |
| `remote_configured` | 有没有配置远端 |
| `remote_url` | 给人看的远端地址，没有就是 `null`。去掉了用户名、口令、查询参数和片段；本机目录只写「本机目录」；认不出来的写「无法识别的地址」 |
| `repair` | `null` 或 `{action}`，`action` 直接交给 `sync.repair`：`review_main`（本机历史有没审过的提交）、`resume_import`（导入记录和历史对不上，但能回到那次导入）、`abandon`（回不去，只能放弃）、`normalize_paths`（技能文件名要改成标准写法，能改才提示）、`give_up` 和 `rebuild_record`（§12.41）。`skip_history`（§12.45）要联网查过才知道，不在这里，由 `sync.run` 的错误带出。导入只是中断了、重跑同一次导入就能接上时是 `null` |
| `publication` | `null` 或 `{operation, title, stop}`：推送时断了、还没核对完的操作，见 §12.41 |
| `failure` | `null` 或 `{plan, count, error}`：上一次写入本机没写成，`count` 是连续第几次。第二次起 `error` 不是 `null`，就是 §12.16「同一处改动连续两次没写成」的那个错误 |
| `disclosure` | `null` 或字符串数组：还没确认过的「自动应用」首次告知，确认用 `sync.acknowledge {kind: "disclosure"}` |
| `external_paths` | 工作树里没审过的改动，最多列 200 个路径；总数看 `external_changes` |
| `declined` | 和 `sync.held` 的 `declined` 一样，只是没有 `files` 和每条的 `version`（这个操作不需要读知识库的权限）。没有就是 `[]`，这次算不出来是 `null` |
| `last_error` | `null`，或上一轮没写成的内容和原因，见 §12.42 |
| `interrupted` | `{method, changed}`，和 `local.status` 的一样（§12.39）：写到一半停了、还没收好。没有中断就没有这一项；另一个操作正拿着锁时也没有，因为那可能就是它正在写，下次刷新再看 |
| `damaged` | `{message, file, next}`，只在接管记录或写入记录读不了时有，这时没有 `interrupted`。`file` 是 `~/…` 的写法，说不出是哪个文件时是 `null`；`message` 和 `next` 是中文，可以直接显示（§12.39） |

**`sync.run`** 因为本机历史没审过而返回 `blocked` 时，`details.findings` 和 `sync.check` 列的一样：`[{path, rule, commit}]`；检查没发现问题就是空数组。

**`device.list`**

- `pending`：`[{device, pairing_code, fingerprint}]`，等批准的申请。配对码和指纹用申请里的公钥现算，不看申请自称的值；申请格式不对时两个都是 `null`，也批准不了。
- `this_device`：`{id, member, key, pairing_code?}`。`key` 是 `file`、`keychain`，还没有钥匙时是 `null`。`pairing_code` 只在申请已经进库、还没被批准时有，用本机记下的公钥算，所以仓库里的申请被人换过时，两台设备显示的码不一样。
- 都不读私钥，不会触发钥匙串。
- 这一版之前发出、还没批准的申请没有本机记录，不显示 `pairing_code`，用当时 `device.request` 返回的码核对。

**`secret.list`** 的 `uses`：`[{id, target, entry, status, with, beside, newcomers, why, manual_steps}]`，`entry` 是连接的 ID，只有标识没有值。`with` 是也读得到这一处的其他落点（几个 Codex 落点共用 `config.toml`），没有这条连接、只是读同一个文件的也算，没有就是空数组：密钥写进去以后，它们都读得到。其中用这条连接的，放行一个就是放行全部，`status` 一起变（§12.32）。`manual_steps` 是字符串数组，写明人要做什么，可以直接显示，没有就是空数组。

`beside` 是经自己的链接也读得到这一处的 agent，Continuo 在写的和现在不写的都算，每项一句话，写明是哪一种，可以直接显示；`newcomers` 是其中放行以后才出现的，因为它们，原来的放行不算数（§12.43）。都说不准时是 `null`。

`why` 是这个文件要先怎么处理才能放行（它是链接、有硬链接、权限不对），一句话，可以直接显示，没有就是 `null`。已经放行过、后来才变成这样的，`status` 是 `lapsed`，`why` 就是原因。

落点已经移出布局、文件里也没有要收回的，不列。

- `granted`：已放行。
- `recorded`：放行已经记下，还没写进文件：这个落点还没应用过，或者已经退回。应用或接管它时一起写（§12.43）。可以用 `secret.revoke` 取消。
- `pending`：还没放行，或连接还没被接受。只有在文件原文里找过、确认没有这个密钥时才是它（人自己原来就有的那一处、别的连接放行的那一处不算，§12.32）。
- `lapsed`：以前的放行已经失效（设备名单变了，例如加了或撤了设备；换了布局、密钥发布了新值、组合里关于它的写法变过、程序换了、读者变多、权限被放宽……），但文件里还留着放行时写进去的密钥。两条出路：`secret.grant` 重新放行，或者 `secret.revoke` 现在就收回，`manual_steps` 里写着。
- `unknown`：现在说不准，或者连接已经用不到了、原生文件里却还留着以前放行的值，所以不写成 `pending`。五种情况：
  - 有过放行，文件里还找得到那个密钥，但不在放行时写的样子里：连接被手改过、改了名字、不归 Continuo 管了，或者整个文件读不懂（例如 YAML 最外层有两个 `mcp_servers`）。人抢先一步、把知识库里换过的新值手写进文件的也算，写「第 N 行有这个密钥在知识库里换过的值」；存好还没发布的新值，写「第 N 行有这个密钥存好、还没发布的新值」；新值不到 8 个字，或者连接自己的内容里就有它，分不清那一行是不是它，写「第 N 行和这个密钥还没发布的新值有同样的内容，新值太短或太常见，分不清是不是它：换一个长一点的新值就行」；只换了密钥、别的都没动时，可以直接重新放行。也可能是现在读不到这个文件（没有权限，或者它所在的目录整个不在），这时写「现在读不到这个文件，里面可能还有放行过的密钥」；或者本机没有办法知道那个密钥是什么，或者知道它在知识库里重新加密过、存了新值还没发布，可能换了值，本机又解不开。`manual_steps` 写明哪个文件、哪条连接、第几行、怎么办（§12.32「密钥还在不在文件里」）。
  - 上一次写入中途停了，还没有恢复。`manual_steps` 写明先运行一次同步；那以后文件又被人改过，同步也处理不了时，写明是哪个文件：先在这台电脑上处理那次写入（命令行是 `local.recover`，接管的是 `local.takeover_revert`），或者把它改回那次写入以前的样子。生效清单正好写了一半时也照常列出，每一行都是 `unknown`。
  - 这个落点已经移出布局，或者不再用这条连接，但放行过的密钥还在文件里。还没接受移除时，`manual_steps` 写着接受移除就一起拿掉，也可以现在就收回；移出以后，写着在第几行、怎么清理。这样的行一直在，直到密钥真的不在文件里了，所以 `target` 可能是布局里已经没有的落点。`local.status` 的 `left[].manual_steps` 里是同一句。
  - 这个连接有别的改动在等决定，或者本机的库和已发布的不一致，例如还没推送。`manual_steps` 是空的。也可以用 `secret.revoke` 收回。
  - 知识库目录里有没经过确认的改动：有人直接改了、删了或者多放了文件。放行要对照知识库才算得出来，所以这时都说不准，不写成 `lapsed`。`manual_steps` 写明是哪些文件、先处理它们：不要的改回原来的样子，要留的另存一份、改回去，再到 Continuo 里改。同步不会收进这些改动。只是改回原来的样子，放行照旧算数，不用重新放行。

**`secret.list`** 的 `again`、`alone` 和 `first`：以前放行过、现在不算数、密钥还在文件里的，每处一行，没有就是空数组。`again` 是能用 `secret.grant_again` 一起重新放行的，`alone` 是要各自用 `secret.grant` 放行的。`first` 是文件里没有放行过的密钥、点了名就能一起放行的：第一次接管或者在新电脑上恢复以后，退回接管再接管以后，换布局移出去又回来以后。一次写入中途停了、还没恢复，或者知识库目录里有没经过确认的改动时，三个都是空的。

- 共有的：`{target, with, entry, ids, message, to, writes, only_read, beside}`。`target` 是用这条连接的落点，`with` 是也读得到这一处的其他落点，`ids` 是这条连接用到的密钥；`message` 可以直接显示。人勾选以前要看的也在这里：`to` 是交给哪个程序或网址，`writes` 是写到哪个文件的什么位置（每项一句话），`only_read` 是 `with` 里没有这条连接、但也读得到密钥的，`beside` 是经自己的链接也读得到的 agent（每项一句话）。`alone` 里判断不了的（`not_now`），这四个是 `null`。
- `first` 另有 `before`：`true` 是以前放行过，只因为退回接管或者布局变了才从文件里拿掉，连接、程序、密钥、设备名单和读它的落点都和那时一样，界面可以默认勾上；别的都是 `false`，要人自己勾。`message` 写着是哪一种：没有放行它的记录；以前放行过，后来又变了什么；以前放行过，但是连接、程序或读它的落点和那时不一样。
- `first` 里没有的：在等决定的连接，被手工改过的，现在说不准的，被旧工具写回的，还没写进 agent 的落点。它们照旧用 `secret.grant` 一条一条处理。
- `again` 另有 `because`，失效原因的数组，`message` 是同样的意思：

| `because` | 什么变了 |
|---|---|
| `device_list` | 设备名单：批准或撤销设备、换恢复口令、确认新名单 |
| `layout` | 布局：换了布局，或者这个落点在布局里、布局的变量改过 |
| `secret` | 名单没变，密钥重新发布过 |
| `agent_version` | agent 的版本 |
| `library` | 这条连接经过组合到这个落点的方式（换了由哪个组合列它、只给哪些 agent，或者拿掉又加回），或者连接、它的脚本改过；这条连接现在和放行时一样。别的条目进出组合不算（§12.32） |
| `permissions` | 配置文件别人也读得到了，写的时候收紧到 0600 |
| `meanwhile` | 中间变过，又变了回来 |

- `again` 还有 `new_value`：`true` 是密钥换了新值，`false` 是和文件里的一样，`null` 是说不准（这次没有解开，或者解不开）。列表不专门为它解密：找手写的值时已经解开了才比，确认框里一定是比过的。
- `alone` 另有 `reason`：`by_hand`（文件里是手写的新值）、`no_record`（记录是旧版本写的，或者丢过，说不出哪里变了；单独放行一次以后就有了）、`device`（这台机器的钥匙、设备名或远端换过）、`connection`（命令、地址或别的设置不一样）、`program`（程序或脚本换过）、`written_back`（旧工具又写了这个文件，§12.16）、`reader`（有落点从没放行过，或者放行以后多了经自己的链接也读得到这个文件的 agent）、`not_there`（文件里不是上次放行写的那一份）、`not_now`（现在还放行不了，例如共用的落点要的不一样）。

**`secret.list`** 的 `sync_first`：`true` 是这台电脑的知识库和已发布的不一样（例如有改动还没推送），所以一条放行都说不准，先 `sync.run` 一次就行。上一次写入中途停了、或者知识库目录里有没经过确认的改动时是 `false`，那时怎么办写在 `manual_steps` 里。知识库目录停在旧的一版时也是 `false`，因为再同步也不会动：知识库里的新代码在等决定，或者选了不要、撤回过，或者有链接、位置挡着。这时另有 `held_back`，和 `local.status` 的一样，`next` 写明原因和怎么办；处理好、目录跟上以后，`first` 等三项才会再列出来。

**`secret.grant_again`**（一起放行）：参数 `{items?: [{target, entry}]}`，不传就是 `again` 里的全部，`first` 里的只有点了名才收。人去掉几条时传留下的那些，`target` 可以是 `with` 里的。需要机主验证，和 `secret.grant` 同一档，整批只验证一次；MCP、网页、后台和批处理只得到 `needs_local_confirmation`。

- 没放行过的连接、落点或密钥，不点名就不会夹带进来：不传 `items` 时一条都不收。点了名的也只收 `again` 和 `first` 里的；连接、程序换过、旧值还在文件里的，人手写过新值的，停着的，都不收，确认框里写明「不在这一批，要单独放行」和原因。
- 第一次放行的那一行以「【第一次放行】」开头，以前放行过、但是和那时不一样的以「【和上次不一样】」开头。这两种另写一遍这条连接的其他设置（请求头、环境变量……），和 `secret.grant` 的确认框一样，接在这一条的末尾。
- 确认框开头写一共几处，再一处一行：哪个密钥、给哪条连接、哪几个落点、去向、写进哪个文件的什么位置、为什么不算数。正文放不下时写「还有 N 行，全部见「详情」」，详情里每一行都是全的。这时才解开重新加密过的密钥和文件里的比，换了值的那一行标「【新值】」，不写出值。解不开的（`closed`）、新值太短或太常见的（`secret_too_common`）、新值有写不进配置的字符的（`unusual_value`）不进这一批，和 `alone` 里的一样写明「不在这一批，要单独放行」和原因。
- 确认以后、开始写之前，任何一条变了（命令、地址、程序、文件、名单、布局、密文、agent 版本），整批都不写，返回 `confirmation_stale`。
- 一处一个写入事务：原生文件、生效清单和放行记录一起写，断电以后要么这一处都写好，要么都没写。同一个文件里有几处时，前一处写的不影响后一处；别人在中间改了这个文件，后一处停下。
- 返回 `{results: [{target, entry, ids, targets, status, receipt, message?}]}`，每处一行。写不了的那一处 `status` 是「待配置」，`message` 写明原因，可以直接显示，别的照常放行。所以调用成功不等于全部放行，要看每一行。

| 错误 | 什么时候 |
|---|---|
| `blocked`，`reason: none_together` | 没有能一起放行的。`details.alone` 和列表里的一样，`message` 写明原因 |
| `blocked`，`reason: not_lapsed` | `items` 里有一条不能放行：已经算数，或者在等决定、还没写进 agent、现在说不准。整批都不写。`details` 有 `target`、`entry` |

**`secret.revoke`**（收回放行）：参数 `{id, target, entry?}`，`entry` 是连接的 ID。需要机主验证，和放行同一档。把文件里的密钥换回密钥的名字，并取消这一处的放行；不依赖库现在的样子，所以库在变、程序换了、设备还没设置好时也能用。落点已经移出布局、换了配置目录、或者不再用这条连接，只要密钥还在原来的文件里，带上 `entry` 就能收回：那一处只把密钥换回名字，别的内容都留着，落点现在的目录不动。文件真的被手改过时，按手改处理（§12.32）。返回 `{status: "待配置", receipt, targets, changed, remains, notice?}`，`targets` 是有这条连接、从此用不了它的落点。它不能回滚，也不出现在 `local.receipts` 里：要再用就重新放行。

- `changed`：布尔，这次有没有改 agent 的配置文件。`false` 是只取消了记录，文件一个字节没动。
- `remains`：收回以后，这个文件里还有没有同样的内容，`"yes"`、`"no"` 或 `"unknown"`。人自己原来就有的、另一条连接放行的，也算 `yes`。只有查全了、一处都没有才是 `no`。文件不在、读不了、写进去的值本机查不全，或者以前写进的是另一个位置的文件，都是 `unknown`。取消的是记下、还没写过的放行时没有去看文件，也是 `unknown`。要说「密钥已经不在文件里」，只看 `remains` 是不是 `no`，别看 `changed`。返回里不带任何值。
- `notice`：可以直接显示，确认框里也有同样的话。文件里还有哪几行是同样的内容、为什么不动（人自己原来就有的，或者是另一条连接放行的）；密钥写进过文件时，再加一句 Continuo 的备份里还有旧的密钥，满 30 天清掉，接管时留的备份不会自动删（§12.46）；要彻底作废得去服务那边换一个新密钥。
- 连接被手改过、改了名字，或者已经选了「不再管理」：能准确找到那个密钥时，只把它换回密钥的名字，别的手改都留着，确认框写明是第几行。做不到就拒绝（`native_changed`），写明人该改哪一行。
- 「密钥不再留在这个文件里」「里已经没有这个密钥」只在文件原文里一处都找不到时才写。还有就写明在第几行。
- 本机查不了（写进去的那份副本不在了，知识库里的也解不开）：确认框写明「本机查不了……请自己打开这个文件，确认已经删干净」。机主验证以后只取消放行记录，不改文件。
- 放行时写的那一处还在，但这个密钥在知识库里重新加密过、可能换了值，本机解不开：照样收回，确认框写「只换放行时写的那一处」，不说「不再留在」；另起一行请人自己打开文件看一遍，`notice` 里也有。
- 同一条连接还写在别的文件里（例如配置根换过）：先收回还有密钥的那一个，那一份的放行记录留着，确认框写明还要再收回一次。

| 错误 | 什么时候 |
|---|---|
| `not_found` | 没有这个落点、这条连接，或者本来就没放行、文件里也没有密钥 |
| `blocked`，`reason: ambiguous_route` | 这个落点有几条放行过的连接用同一个密钥，没说是哪条。`details.entries` 列出它们的 ID，带上 `entry` 再调一次。只有一条放行过时不用说 |
| `blocked`，`reason: native_changed` | 这一项被手改过，密钥不能准确拿掉，所以不动。`details` 有 `path`、`entry` 和 `lines`（密钥在第几行，从 1 数；空数组是说不准），`message` 可以直接显示。`secret.grant` 的说法见 §12.43 |
| `blocked`，`reason: duplicate_key`、`unusual_format` | YAML 里同一张表有重复的名字，或者写法认不出来（§12.33）。`details.path` 是哪个文件，`message` 可以直接显示 |
| `blocked`，`reason: value_remains` | 换回名字以后，文件里别的地方还找得到这个密钥，例如注释里，所以没有写。`details` 有 `path`、`entry` 和 `lines`，`message` 可以直接显示。那几行只是和还没发布的新值一样、新值又太短或太常见的，`message` 写明是这个原因，换一个长一点的新值就行。那一份在另一条放行过、又被手改过的连接里时（两条的密钥相同，其中一条改了名字），分不清是谁的，`message` 会加一句可以先收回哪一条。这个密钥是另一条连接的密钥的一部分时，那一行不能删，`message` 写明是哪条连接的、先收回它。这个密钥在知识库里可能换了值、本机解不开，又有新读者要进来时，`lines` 是空数组。`secret.grant` 也会返回它：放行以前，另一条连接里看不出是密钥的地方已经有同样的内容，放行以后没法收干净，所以不写 |

### 12.16 本机应用页的后端：回滚预览、手改差异、整批退回

页面 worker 只看这一节就能接。新增四个只读操作，都要管理读权限（RA）：MCP 默认的只读权限看不到，也调不到。它们不留下任何写入（用例逐字节比对整个 HOME；接管预览用的隔离导出在 Continuo 自己的目录里，用完即删），不恢复中断的事务；有没做完的事务时返回 `journal_pending`，任意一次改动或 `sync.run` 会先恢复它（`local.takeover_revert_preview` 例外，照样列出来，§12.39）。

**共同约定**

- **先预览，再执行**：预览返回的摘要原样作为 `plan` 传回，内容、落点、参数有任何变化都返回 `plan_changed`，什么都不写。`plan` 都是可选的，不传就按执行时的真实状态确认，和以前一样。确认规则没有放宽：效果和档位由真实计划决定，`plan`、`keep` 不影响档位。
- **`FileSummary`**：`{path, locator?, change: create|modify|remove|unchanged, before, after, diff?, truncated?}`。`before`、`after` 是摘要。
- **`diff`**：文字文件是统一 diff；JSON、TOML、YAML 只列变了的键名，一行一个，`+` 新增、`-` 删除、`~` 改动，例如 `~ /mcpServers/press`，不带任何值。链接、目录、二进制没有 `diff`，看 `change`。
- 例外：整个值都是 Continuo 写入的说明文字的键（现在只有 Codex 的 `developer_instructions`）给文字 diff，键名写在 hunk 头后面：`@@ -1,2 +1,3 @@ /developer_instructions`。同一个文件里其他键照旧只有键名，排在后面。`edit` 也一样。
- 所有 diff 出自同一处（`v2::diff::Differ::show`）：两边先遮掉凭据再逐行比较；主目录写成 `~`，其他本机路径写成 `[local path]`；两边只差被遮掉的内容时，diff 只写一行 `\ Only screened content … differs`。
- **大小上限**：单个文件 64 KiB，一次返回合计 512 KiB，按行截断。`truncated: true` 表示截断了，或太大没有生成 diff。
- **改不了的权限先说**：文件带 setuid、setgid 或 sticky 位，改了或删了就没法原样还原；目录不让属主写入也一样。`local.plan`、`local.apply`、`local.rollback_preview`、`local.rollback`、`local.reclaim_preview`、`local.reclaim`、`sync.run`（`apply.error`）、`sync.decide`、`sync.undo_apply` 都在问人之前返回 `blocked`，`details` 是 `{path, reason: "special_permissions"}`，什么都不写。去掉特殊位再试一次就行。该放链接的位置上是人自己的真实目录时按 §12.40：确认以后换掉，先备份；它或里面的文件带特殊位、不让属主读写，放不回原样的，同样这样拒绝。接管照旧在预览的 `blockers` 里列出（§12.18）。用例 `codex_landings::permissions`、`v2_writer` 的权限用例。
- **写到一半失败**：当场退回，不留给下一次调用。同步轮次里只是某一处写不了时，那一处的落点停下，别的照常写，不算这一轮出错（§12.42）。`local.apply`、`local.rollback`、`local.reclaim`、`sync.decide`、`sync.undo_apply`、同步轮次（`apply.error`）和其他会写文件的操作都一样，只有一处实现（`service::put_back`）；接管和整批退回自己退，规则和下面的 `rolled_back`、`kept` 一样（§12.39）。返回原来的错误码，另有 `details`：
  - `rolled_back: true`：写过的文件、生效清单和知识库检出目录都回到这次操作之前。排除原因后可以直接再来一次。
  - `finished: true`：出错的是收尾，恢复时发现文件其实都写好了，就把它做完。重新读一次状态再决定。
  - `rolled_back: true` 又有 `kept: ["~/…"]`：这些文件还没轮到写，或轮到时已经被别人改了（改内容、删掉、换成链接都算）。它们原样留着，写过的照样退回。新建的目录里有别人放的文件，那个目录也留下，一起列在 `kept`。没有东西停在半路，看过那几个文件就能再来。
    - 只有看得出没写过才这样。写入器核对完一个文件、真正动它之前，先在写前日志旁边记一笔（`progress`，私有文件，写完随日志一起删），没有这一笔的就是没动过；记了但准备换上去的临时文件还在旁边，也是没写成；临时文件要是写完了的新内容才算，没写完的说明不了什么，因为退回时也是这样准备旧内容的。只看文件内容不算数：写过的文件可能被人改回了旧内容。
    - 这份记录只在这次开机里有效，因为没有逐条落盘，断电时可能少几笔。重启过、旧版本留下的日志、记录缺了一截，都当分不出。写过又被别人改了的、分不出写没写过的，整批停住，见下一条。
    - 本来要删的文件：别人在轮到它之前先删了，就保持删掉，也列在 `kept`；已经轮到、分不出是谁删的，退回时会放回来。删掉以后又有人在那里新建了文件，留着新的，也列在 `kept`。
  - 退回也没做完：返回 `journal_pending`。能退的都已退回，`paths` 是卡住的文件，`stuck: [{path, code, reason}]` 是各自的原因（没有写权限、文件被锁定、写好以后又被别人改了），`moved` 是不在原处的目录，`aside` 是那个目录已经删掉时要手工挪开的文件（§12.17），`next` 是处理办法，`cause: {code, message}` 是最初的原因。写过又被改了的（或分不出的），另有 `before: [{path, was, mode?, backup?}]`：那次写入之前是什么。目录被挪走、写过的文件又被改了这两种，发现时什么都不动。
    - `before` 列的文件要改回**那次写入之前**的内容和权限，写成别的内容都不会继续，所以先把现在的另存一份。`was` 是 `nothing`（那时没有，把现在的移走）、`file`、`link`、`directory`；`mode` 是权限，例如 `0644`；文件的 `backup` 直接指向 `state/texts/` 中核对过的原文文件。链接的 `backup` 指向 JSON 清单，其中的 `data.target` 是原来的链接目标。退回卡住期间，人又改了已经退好的文件，也按这一条处理。报错里不带文件内容。
    - 处理完之前，别的改动都返回同样的错误；解开以后再运行一次 `sync.run`，会先接着退完，再做这一轮。
    - 不想改回去也行：在 `local.recover`（接管和整批退回是 `local.takeover_revert`）里确认，改过的和不在原处的留着不动，其余的退回（§12.39）。`next` 里写着用哪一个。
    - `paths` 里名字像 `.continuo-…-20.tmp` 的，是 Continuo 自己还没换上去的临时文件，不用看也不用改；它清不掉是因为所在目录现在不能写，把目录改回来就行。
    - 这时 `local.status` 也返回 `journal_pending`，带 `paths` 和 `interrupted`（§12.39），不再照常列出落点：文件有的是新的、有的是旧的，照常列出来会让人以为没事。写到一半进程被杀、还没恢复的也一样。例外：接管没退干净的（`takeover.revert_incomplete`），状态里本来就写着，照常返回。
  - 用例：`v2_writer` 的 `what_cannot_go_back_is_named_and_the_rest_goes_back`、`writer_races::a_file_that_was_not_written_yet_does_not_keep_the_others_from_going_back`、`writer_races::a_file_put_back_does_not_make_the_next_one_look_untouched`、`writer_races::without_knowing_how_far_it_got_a_changed_file_stops_the_batch`、`writer_races::what_is_left_alone_stays_so_however_often_going_back_is_interrupted`、`writer_races::a_new_directory_stays_with_somebody_elses_file`；`codex_landings::halfway` 的 `a_file_changed_before_its_turn_stays_and_the_rest_goes_back`、`files_that_cannot_go_back_are_named_until_they_can`、`a_directory_that_was_deleted_halfway`、`a_checkout_that_cannot_go_back_either`。
- **同一处改动连续两次没写成**：之后只有人在 App 的「同步」页点「立即同步」，或在终端运行 `continuo sync`，才再试一次。后台、网页、MCP 和没有终端的命令行不再试，照样取回、合并和推送。每次再试都先把上次没写完的收好；人可以一直试，不设总次数。再试还是没写成，`apply.error` 也是下面这个错误，次数加一。
  - 错误是 `blocked`，`details` 为 `{reason: "failed_before", count, path?, cause?, next}`。`path` 是停在哪个文件（`~/` 开头），`cause: {code, message}` 是那次写入报的错；没有 `cause` 说明是写到一半程序被关掉了。
  - `sync.run` 的 `apply.error`、`sync.status` 的 `failure.error`、还有因此停下的 `local.status`、`local.plan`、`local.apply`，返回的是同一个错误，都指向「立即同步」。
  - 「同一处」是停在的那个文件，加上要写给它的内容。只有它写成了，或者一整轮里已经没有它了，才不再算。别的操作成功（例如 MCP 撤回另一条）、别的内容又来了新的，都不重新计数；要写给这个文件的内容变了，才从头算。只是某个落点的一处写不了时不算在内：那个落点停下，别的照常写（§12.42）。
  - 用例 `m1::killed::what_failed_twice_is_only_tried_again_for_the_person`、`what_works_meanwhile_does_not_start_the_count_again`、`a_switch_cut_short_never_shows_an_agent_what_waits`。
- **退回后留下的空目录**：`out/held` 里只剩目录、一个文件都没有的副本按「没有」处理，下次重新写入。以前会当成有人改过副本，`local.apply` 和同步轮次从此一直返回 `external_change`。少了部分文件、内容不同或多出东西的，照旧拒绝。访达留下的 `.DS_Store`（普通文件，和 §12.21 同一个判断 `swap::litter`）在副本目录里不算东西：只剩它时按空目录处理，和副本文件放在一起时也不算改过；同名的软链或目录照旧算。
  - 副本被改过（`external_change`）或读不了（`io_error`，如没有读权限）时，报错里写明是哪个文件或目录，`details.path` 也有。子目录被换成文件，点名的是那个子目录。
  - 用例 `codex_landings::halfway::a_copy_that_was_taken_back_is_written_again`、`effective::held` 的 `what_is_wrong_with_a_copy_is_named`。
- **知识库检出目录**要么整个到新版本，要么留在原来的版本。Git 遇到替换不了的文件只给警告，照样移动 `HEAD`；检出后会逐个核对内容，对不上就把这次换过的文件换回去再报错。换到一半 Continuo 或 Git 被强杀的，下次接着换；其中有人改成别的内容的，不覆盖，返回 `external_change`。
  - Git 被强杀（`kill -9`、断电）会留下锁文件：自己仓库里的 `staging/worktrees/<名>/index.lock`，以及 `HEAD.lock`、`ORIG_HEAD.lock`。拿到自己的事务锁、又确认没有 Git 在这个检出目录里工作以后，Continuo 自己清掉再接着做，不用人去找隐藏文件。只清这个目录的这三个文件，用户别的仓库不碰。
  - 怎么确认：列出正在运行的程序，名字里带 `git`、工作目录在检出目录里（或查不到在哪）的都算正在用，不管是谁启动的，包括服务被杀后还在跑的 Git，和用户在知识库里打开的提交编辑框。先等 3 秒，还在就不清，也不开始换。
  - 确认不了时返回 `git_failed`，写到一半的返回 `journal_pending`：`paths` 是锁文件，`git: [{pid, name}]` 是占着它的程序（列不出程序时为空），`next` 写明什么情况下可以手工删。等那些程序结束，再同步一次就好。
  - **第一次建检出目录**时 Git 被强杀，留下的是一个缺文件的目录。以前会当成已经建好，缺的文件像是有人删的；现在没有索引文件的检出目录算没建完（`worktree_head` 返回空），下次把缺的补齐，`repo.init` 和 `repo.join` 重来时也认得它。期间有人放进去的不同内容不覆盖，返回 `external_change`。
  - 换的时候有人改了其中一个文件：以前整个都不换回去，`HEAD` 却停在新版本，下一轮就当成已经换好了。现在那个文件留着，放在 `details.kept`，其余换回旧版本，`HEAD` 也回去；下一轮再换时返回 `external_change`，点名那个文件。
  - 换回去也失败：报错里点名没换回去的文件，这一轮留着没做完。恢复时不看 `HEAD` 停在哪，而是把两个版本之间变过的文件逐个核对，该接着换的接着换（`Staging::resume`）。Git 是先删旧文件再写新的，所以可能缺文件，或只写了开头（后面可以跟着空字节，长度不超过原文，和写入器的临时文件用同一条规则 `writer::begun`）；恢复时这样的文件算 Git 停下的地方，不算有人改过。平时的检出（`Staging::checkout`）遇到缺文件，照旧当作有人删的。
  - agent 的文件已经退回、只有检出目录退不回去的，下次恢复从检出目录接着做。以前会把那张已经退掉的回执当成还算数，从此一直停着。
  - 用例：`v2_git` 的 `a_checkout_goes_back_around_a_file_somebody_else_wrote`、`a_checkout_that_cannot_go_back_either_is_not_taken_for_done`、`a_git_that_is_killed_locks_nobody_out`、`a_lock_that_is_held_stays`、`a_first_checkout_that_is_killed_is_made_again`；`codex_landings::halfway::a_git_that_is_killed`。

**回滚**

| 操作 | 参数 | 返回 |
|---|---|---|
| `local.receipts` | `target?` | `{receipts: [{id, kind, targets, files: [{path, change}], latest, at?, record?, batch?}]}`，新的在前 |
| `local.rollback_preview` | `target?`、`receipt?` | `{receipt, binding, effects, files, kept, kept_packages, manual_steps, record?}` |
| `local.rollback` | 另加 `plan?` | 不变 |

- 只列**现在**还能退的：文件之后又变过（手改，或被后来的应用覆盖）、已经退过、轮次里的条目后来手改过，或同一处又批准过新内容，还有涉及的落点里有一个没开始、已退回或接管记录不见了（§12.38），都不列。所以人把手改还原以后，那一行会重新出现。
- 能不能退，列的时候只看回执、应用记录和文件本身，**不算预览**（`service/receipts.rs`）。条目能不能退回去和预览用同一处判断（`sync::Back`）。要算过才知道的，点开那一条时由 `local.rollback_preview` 说明原因，那一行照样列着：别的落点后来批准了新内容（`blocked`）、agent 的版本现在不支持、手改了连接、连接后来又接受过知识库里的新代码，备份丢了、只剩半截（见下面），或者那次写入动过密钥的放行，而要放回去的那一处和知识库现在的内容对不上（`blocked`，`details` 是 `{reason: "source_changed", path, at}`）。最后这一类单去放行没有用：先把知识库里那一处改回当时的内容，再撤回，撤回以后那条连接是待配置，要重新放行；`message` 可以直接显示。只放行或收回过密钥的那几次例外，它们的记录前后一样，仍然各算一遍：收回放行不能退，也就不列。
- **后来接受过新代码的那一轮也列出来**：代码在知识库目录里，一份文件只有一个版本，退回这一轮就要把代码换回以前那份，后来接受的就没有了。点开时返回 `blocked`，`details.item` 是退不回去的那条连接，`details.holding` 列出谁在用现在的代码，`details.next` 说先撤回后来接受新代码的那一次。`local.rollback`、`sync.undo_apply` 也不退，什么都不改。
- 列的时候**不拿锁**，不挡别的操作。读之前和读完各看一眼写入目录和接管状态有没有变过，变了就整个重读；正在写就等它写完，最多等一次拿锁的时间，再不行报 `busy`。写到一半被杀留下的（没有人拿着锁），马上返回 `journal_pending`，和以前一样。
- **备份不在了，只影响用到它的那几次**，别的照常列、照常退。用到它的是那次写入自己，还有它前面最近一次写过生效清单或放行记录的写入：前一次写完以后是什么样，要从后一次的备份里看。
  - 满 30 天清掉的（§12.46）：不列，不传 `receipt` 时也不选它；直接点名返回 `not_found`，`details.reason` 是 `backup_expired`。
  - 没满 30 天就不在了，或者只剩半截、内容对不上：照样列着，点开返回 `io_error`，`details.reason` 是 `backup_lost`。`message` 可以直接显示：什么都没改，要回到知识库里的内容就重新应用这个落点。
- `kind`：`apply` 是一次 `local.apply` 或处理手改时的写入；`round` 是一次同步应用，`record` 是它的应用记录，回滚它等于 `sync.undo_apply`；`takeover` 是接管批次，另有 `batch`，**不能**用 `local.rollback` 退，要用 `local.takeover_revert {batch}`。
- `latest: true` 的那条就是不传 `receipt` 时 `local.rollback` 会选的。最多一条，接管批次永远不是。
- `at` 是 1970 年起的秒数，只用来显示。`apply` 取回执文件的写入时间，拷贝过状态目录就不准。
- 预览返回 `external_change`：文件在那之后被改过，不会覆盖。`not_found`：没有可退的，或者那次写入的备份已经到期清掉（`details.reason` 是 `backup_expired`，§12.46）。`local.rollback` 也一样，`details.path` 是那个文件（`~/…`），`message` 里也写着，例如后来又写过同一个文件，再指名退旧的那一次。
- **先退哪一次**：因为后来的写入才退不回去时，`local.rollback_preview`、`local.rollback` 和 `sync.undo_apply` 的报错多一项 `details.first`，按要撤回的顺序排，最近的在前：`[{kind, receipt?, record?, batch?, at?, items}]`。`kind`、`at` 和 `local.receipts` 的一样；`items` 是其中挡住这次的条目，`落点:位置:条目` 的写法。`apply` 用 `receipt` 调 `local.rollback`，`round` 用 `record` 调 `sync.undo_apply`，`takeover` 用 `batch` 调 `local.takeover_revert`。照着退完，再退这一次。
  - 只多了提示，能不能退的规则、错误码和其他字段都不变。
  - 只有说得准、而且列出的每一次都没退过、备份和记录也都在时才给：文件是人手改的，挡住的不是后来的写入（例如目录里有没提交的改动），或者其中一次已经退不了（备份到期、应用记录已经清掉、那一轮没有记录、它写过的条目或文件后来又变成了别的样子），或者其中一次是接管、管着这次写过的落点（接管一退，那个落点就归人，§12.38，这次照样退不了），都不给 `first`，照旧看 `targets`、`holding`、`next`。
  - 同一个落点后来又写过同一个文件（`external_change`）、别的落点后来加入或批准了新内容、改了装法、用上了新代码、后来的同步又改了同一行，都按这个说。
  - 命令行一次打印一行：要运行的命令、多久以前、哪些条目。App 写明时间、条目和在哪一页退，超过三次时先写最近的三次。
  - 用例 `codex_landings::first`、`codex_landings::whole::what_came_later_keeps_the_new_code`、`given_back::a_takeover_is_not_named_before_an_earlier_apply_of_its_landing`。
- **别的落点也在用的文件**：退回以前的写入时，按现在的归属和其他落点现在生效的版本重新算，不照那张回执原样倒回去。
  - 那次写入新建、后来又有别的落点开始用的文字、链接或配置键：留着不动，只去掉这次退回的落点。预览的 `kept: [{path, targets}]` 列出文件和还在用它的落点，确认里也写明。
  - 那次写入只登记了读者、没改字节的，同样只去掉这个落点，后来加入的登记都保留。最后一个落点退掉时，这段内容一起移除（`deletion`）。
  - 最后一个落点退掉时，技能目录里有陌生或手改的文件：整个目录留下，`kept_packages` 列出是哪几个文件（形状见 §12.21），确认摘要里也写明。
  - 要还原的是更早的内容，而别的落点在那之后按新内容加入，或者批准了新内容：两边没法同时满足，返回 `blocked`，`details` 带 `targets`、`paths`、`items`、`next`，什么都不写。先退 `first` 列出的写入，再退这次。
  - 要把共用位置的装法改回去（链接换回副本，或副本换回链接），而别的落点后来批准了现在这种装法：同样返回 `blocked`，不替它们改。`details.conflicts[]` 是 `install_mode`，写明 `path` 和 `targets`（要先处理哪些落点），`details.next` 说明怎么办。预览和 `local.rollback` 报的一样，不会先弹确认再失败。

**手改**

| 操作 | 参数 | 返回 |
|---|---|---|
| `local.reclaim_preview` | `target`、`path`、`locator?`、`action?` | `{binding, effects, other_targets, native: [FileSummary], source: [{path, diff, truncated?}], edit: {diff, truncated?}}` |
| `local.reclaim` | 另加 `plan?` | 不变 |

- `restore` 的返回里有 `backup`：恢复前的完整原文文件路径（`~/…/state/texts/…`），打开就能读到手改的内容。链接的备份仍是记有 `data.target` 的清单。
- `edit` 是这一处从 Continuo 上次写入到现在的变化，只含受管部分，块外的文字不出现。没有留存上次内容时（链接、目录）`diff` 是 `null`。
- `native` 是原生文件会怎么变：`restore` 有 diff；`reclaim` 和 `unmanage` 不改文件，`change` 是 `unchanged`。
- `source` 是知识库文件会怎么变，`path` 是仓内路径；只有 `reclaim` 有。`other_targets` 是用到同一份来源的其他落点，收回后它们按同步规则更新。
- 不同 `action` 的 `binding` 不同，不能混用。这个动作现在做不了时返回 `blocked`，和 `local.reclaim` 一样。
- **不传 `action`** 时只返回 `{edit}`，没有 `binding`，也就没有可执行的东西。`actions` 是空的那些行也能用它看差异。`local.reclaim` 仍然必须传 `action`。
- **认不出属于哪条来源**：一处由多条常驻文字拼成，库里和本机都改了，或者分界标记被改掉了，就不知道手改属于哪一条。这时 `candidates` 列出全部来源，`actions` 是 `["restore", "unmanage"]`，不给 `reclaim`，不猜。`restore` 把整段换成库里现在的版本，手改的和库里新改的都在 `native` 的 diff 里。
- **条目在等本机决定**（`sync.held` 里有它，或本机撤销过它）：`actions` 只有 `["restore"]`。它恢复的是**本机批准过的版本**，不是库里的新版本；`reclaim` 和 `unmanage` 返回 `blocked`，`details.items` 是等着的条目。同步过一次之后，库里和本机都改过的条目就是这种状态：先恢复，再同步，库里的新版本按平常的规则走，普通文字自动应用，高风险的留着用 `sync.decide` 决定。`message` 分两种：还在等你决定的（`sync.held`、`sync.decide`），和你选过不要的（在 `declined` 里，用 `sync.unpin` 重新决定）；`details.next` 先提醒恢复会换掉手改的内容、要留就先另存。以前这里是死结：`local.reclaim` 要求先决定，`sync.decide` 要求先解决手改。

**接管和整批退回**

`local.status.takeover`：这台机器接管过（包括失败或已退回的）就返回，否则没有这个字段。

```ts
{
  alerts: { batch_id, path, targets, marker, observed_digest, detected_at }[],
  paused_targets: string[],
  active: { batch_id, layout, targets, created_at, backup_path } | null,
  revert_incomplete: { batch_id, reason, paths, recorded_at } | null,
  given_back: { target, batch_id, at }[],   // 退回后先不自动写的落点，见 §12.29
}
```

| 操作 | 参数 | 返回 |
|---|---|---|
| `local.takeover_preview` | `replace_links?`（§12.18） | 原有字段；`resources[]` 每项加 `diff`、`truncated?`；顶层加 `backup_root`、`replaced_links`、`kept_links` |
| `local.takeover_revert_preview` | `batch`、`keep?`、`restore?` | `{batch_id, ready, plan, binding, effects, summary, restore_paths, external_conflicts, unwritable?, restorable, replaced, taken_back, already_restored, kept, backup_path, legacy_entries_to_restore, legacy_entries_manual, gives_back, read_along?, fixed_links}`。`read_along` 每行一句，可以直接显示：哪个 agent 自己的文件是指到要退回的文件的链接，退回以后它读到的也跟着变 |
| `local.takeover_revert` | `batch`，另加 `keep?`、`restore?`、`plan?` | 原有字段加 `kept_paths`、`replaced`、`apply`（退回后的那一轮，§12.29） |

- 批次里每个文件按现在的内容分三类：
  - `restore_paths`：还是接管后的样子，或者接管后只由 Continuo 自己写过（同步轮次、`local.apply` 改写的，按回执逐次对得上），这次恢复；接管后 Continuo 新装的文件也在这里，会撤掉；
  - `already_restored`：已经是接管前的样子，不再写；上次退回写到一半停了时，已经写回去的也在这里；
  - `external_conflicts`：两者都不是，人没有点名以前**不会覆盖**。
- 有不一致的文件时 `ready` 是 `false`，`plan` 为空，执行返回 `external_change` 和 `paths`。三种办法：把文件改回接管前或接管后的内容；把它的路径放进 `keep`，留现在的，其余照常恢复；或者放进 `restore`，换回接管前的。
- `keep` 只收 `external_conflicts` 里列出的路径（可以写 `~/…`），多一个都返回 `invalid_params`，`details.allowed` 是可选的那些。`keep` 计入摘要：带 `keep` 重新预览一次，拿到新的 `plan` 再执行。
- `restore` 只收 `restorable` 里列出的路径，也不能和 `keep` 重复，否则同样是 `invalid_params` 加 `details.allowed`。`restorable` 是 `external_conflicts` 的一部分：现在和接管前都是文件、链接或者不存在，而且所在的文件夹还在。文件夹、合并驱动、已经放手的文件不在里面，只能留着或者自己改回去。`restore` 同样计入摘要。
- 选了 `restore` 的文件在预览的 `replaced` 里；执行结果的 `replaced` 是 `[{path, backup}]`，`backup` 是换掉的内容在本机的备份文件，原来就没有文件时为空。预览以后文件又被改了，绑定失效，返回 `plan_changed` 或 `confirmation_stale`，不会覆盖新的改动。
- `taken_back`：上次写到一半停了，确认以后要先恢复成那次写入以前样子的文件。摘要里也逐个写出来，预览本身不动它们。
- **现在写不了的**（`m1-hardlink-preview`）：有硬链接、上了锁、所在目录不能写、或者整个目录不在（外接盘没插上）的，也列在 `external_conflicts` 里，另外在 `unwritable` 写明原因：`[{path, reason}]`，`path` 是要处理的那个文件或目录，`reason` 是 §12.37 表里的话，写着怎么解开。没有就不出现。
  - 一样有两种办法：解开以后再退；或者把这个 `path` 放进 `keep`，它和它下面的内容留现在的，其余照常退回。没处理也没选之前不能确认。
  - 只有写不了的、没有被改过的，执行时返回 `blocked`，不是 `external_change`；`message` 写着每一处是哪里、为什么，`details.unwritable` 是同样的内容。什么都没写，也不会变成「退回未完成」。
  - 整个目录不在时只列这个目录，里面的不逐个列，也不算「已经是接管前的样子」。
  - 留下的内容还记在 Continuo 名下，以后解开了，可以重新接管。
  - 预览以后才多出来的：写之前查到，同上；写的时候才碰到，这一次写的全部复原，返回 `io_error`，`message` 和 `details` 的 `{target, path, reason}` 写的是硬链接，不写「检测到外部改动」。连复原也被它挡住时才记「退回未完成」，原因也照实写。
- `kept` 除了 `keep` 里的文件，还包括因为里面有东西而删不掉的目录。
- `external_conflicts` 也会列出：内容变了的合并驱动程序或配置；接管建的目录里后来多出的文件；接管后 Continuo 写过、之后又被别人改过或已经放手的文件。
- **`退回未完成`**（`revert_incomplete` 不为空）可以重试，用的是同样两个操作和同一个 `batch`。没退完之前，新的接管会被挡住。成功后标记、报警和暂停一起清掉。
- 中途失败会把这一次写的全部复原，返回 `external_change` 或 `io`，`details.rolled_back: true`；原来有标记的，标记保留。只有连复原也遇到外部改动时，才会新记一次 `退回未完成`。永久备份从不删除。
- 整批退回一直是高风险，要 macOS 验证机主，有没有 `keep` 都一样。
- `legacy_entries_to_restore` 只有接管时由 Continuo 停掉、退回后会重新启用的旧工具；只能手动运行的在 `legacy_entries_manual`，Continuo 没停过它们，也不会替人运行。批次编号和备份位置（`backup_path`）在确认框里收进「详情」。
- `local.reclaim` 选 `unmanage` 时，效果只有一条 `layout_change`：以后不写这一处，文件里现有的内容不动。以前写成 `deletion`，会让人以为要删内容。档位没变，还是本机确认。

**旧工具写回的报警**

- 一条报警对应「批次 + 路径 + 标记」，只记一次，`detected_at` 和 `observed_digest` 是第一次发现时的。标记没了，报警和它引起的暂停随之解除。以前版本重复追加的记录，下次同步时合并。
- `local.status` 只看不记；写进 `state.json` 的只有 `sync.run`。以前每读一次状态就追加一批，已改。
- 报警在的时候，`paused_targets` 里的落点先不自动写，和已退回的一样（§12.38 的「被旧工具写回」）：后台同步、保存以后的自动应用、`sync.decide`、`sync.undo_apply`、`local.rollback`、`secret.grant` 都不写它，返回里 `details.reason` 是 `written_back`；`secret.grant_again` 也不带它，排在 `alone` 里；`sync.run.apply.written_back` 列出这一轮跳过的（`library.*`、`layout.select` 返回的 `apply` 一样），改动预览里它的 `reasons` 是 `written_back`。别的落点照常。
- 几个落点共用一个文件或技能目录时，其中一个的有报警，读那里的都停，后来才接进来的也算。一个落点停就是整个停，不只停那一个文件（和 §12.42 一个规矩）。停着时知识库照常前进，它的技能链接先改指内容一样的固定副本，agent 读到的不变。
- 每条报警多了 `tool` 和 `stop`：是哪个旧工具写的（`me sync`、`link-rules`、`link-skills`），怎么停掉它。`sync.status.paused` 也写明停的是哪些落点、哪个工具、怎么恢复。
- 人自己可以写：`local.apply`、`local.reclaim`（把旧工具改坏的那一处还原或收回）、再接管一次、整批退回。`local.apply` 的影响里多一条 `layout_change`，写明是哪个旧工具、怎么停，所以一律要在本机确认，MCP 和后台只能得到 `needs_local_confirmation`。旧工具写的内容还在时，应用完仍然算停着。
- 怎么恢复：停掉旧工具，删掉它写的内容。每次要写之前都现查，所以下一次同步或保存就接着写，不用另外点。停着期间攒下的改动照常分档，该问的还是要问。
- 只看当前这批接管动过的位置。退回以后，或者从来没有接管过的，不看。
- Continuo 自己写进去、之后没人动过的不算：说明文件里它那一段，复制安装的技能文件，配置里它写的那条连接。知识库的笔记或技能里本来就可以有旧标记。那一段以外的照样认；那一段被改过，也当作可能是旧工具改的，一起看。人自己改了那一段、里面又正好有旧标记时也会停，把那一处还原或收回就恢复。

**冻结时的布局**

有改动等本机决定、工作树停在旧提交时（§12.10 N2），`layout.list` 照常返回，内容是本机批准的那个版本，另有 `held_back: {items, next}`，和 `local.status` 的一样；还可能有 `unreachable`（§12.37）和 `links`（§12.21）。`items` 只列真正挡着知识库文件夹的条目：跑的是里面的代码、新代码在等决定或者被你不要过的连接，和所属 agent 现在读不到、认不出版本的条目。别的等待项和选过保持不变的笔记、技能不挡它，不在里面；要列全部等待项用 `sync.status.held`。`next` 是中文，可以直接显示，按这个顺序只说用得上的：

| 挡着的是 | `next` 说什么 |
|---|---|
| agent 读不到，或者版本认不出 | 怎么让它恢复，然后再同步一次；不用先决定什么 |
| 等决定的共用代码 | 在同步页接受或者不要；不止一个连接时，一起接受或者一起不要 |
| 不要过、撤回过的共用代码 | 在同步页「等你处理」的「还在用旧代码」里点「重新决定」，就会再来问；不止一个连接时一起来问 |
| 位置（`unreachable`）、链接（`links`） | 处理好，再同步一次 |

「重新决定」就是 `sync.unpin`，它本身不会让知识库跟上，接受以后才会。必须一起恢复的看 `declined` 每一行的 `together`（§12.17），和一起决定用的是同一个字段。`layout.preview_switch` 和 `layout.select` 照旧返回 `blocked`。

**限制**

- 接管或退回写到一半停了、又有文件被别的程序改过时，预览照样能列出来，选好 `keep` 就能退完（§12.39）。
- 退回时留下的内容（被 `keep` 的）还记在 Continuo 名下，不会再自动写；可以重新接管，写不了的先解开，照常先预览。
- 接管后推送过的导入提交不撤回，知识库内容不变。
- 写文件时顺带建的上级目录（如原来没有的 `~/.claude/skills`）没有记录，退回后留下空目录。
- 回滚的档位看两样，合起来算：字节级的真实效果（还原脚本、链接要机主验证，删除要本人确认），加上**回滚后会重新出现的内容**，见下。

**写进 agent 文件的内容怎么分级**

对 agent 来说，磁盘上现在没有、写完以后会有的内容就是新增，不管以前有没有批准过，也不管从哪个入口来。所以轮次之外的每个写入入口都用 `sync::graded`，和轮次判断条目用同一个函数（`sync::item_effects`），不另列一份种类。以后那个函数多认一种效果，所有入口自动跟上。

- 分两处看，结果合并，同一处内容只列一次：
  - **条目**（`sync::between`）：这次会让哪些落点的批准版本变化，由生效清单得出，逐条判断。按需笔记的正文、链接背后的技能不在 agent 自己的文件里，靠这一处。
  - **磁盘上的字节**（`sync::native`）：每一处受管内容现在是什么、写完是什么，都从真实的文件读。回执只用来知道位置在哪、是哪一条，不用来判断「现在有没有」。只在文件里出现过、知识库和回执都没有的内容靠这一处。
- 适配器和规划器另外报告的（布局、可见范围、删除、可执行标记等）接在后面，已经说过的不重复。
- 会列出的：可能会运行的命令、可能会读入的文件、`SKILL.md` 名字和说明以外的设置（怎么认见 §12.9.1）、技能里的脚本和其他非文字文件、新增的 MCP 连接，以及**把连接改回以前的值**（命令、参数、环境变量、地址、认证）。MCP 和后台只会得到 `needs_local_confirmation`。
- 首次应用、接管这些本来就要确认的，也照样列全。已经写进去、没有变的内容，再应用时不重复问。
- **连接从知识库目录加载的代码**：间接加载的连接（§12.9 的 M5）运行的是知识库目录里的文件，所以生效清单给它记下批准时的提交号。它的定义没变、要写的文件也没变，但两个提交号之间有代码文件变了，就算这个连接变了：列一条 `executable_content`，写明是哪个连接、从哪个版本到哪个版本、共几个文件、哪些文件（连接里点了名的排在前面，太长会截断，所以先写总数），要机主验证；带密钥的再列一条 `secret_destination`。没有这次确认，记下的提交号不动。
  - 判断在 `sync::content_effects` 里，表里每个会改生效清单的入口都经过它，提交号往回走（回滚、撤回）也一样列。以前只有同步轮次会查：`local.apply` 不提这件事，却把提交号移到最新，之后的轮次就不再问。
  - 知识库目录只有一份，所以直接读它的连接，批准记录里的代码始终等于目录里的那一份（`sync/checkout.rs`），见 §12.17「同一处代码变化一次决定」。
  - `local.rollback` 不动知识库目录，所以也不退这部分批准：定义没变的连接继续用目录里现在的代码；要退回去的那一份批准的是别的代码时，返回 `blocked`，`details.holding` 点名。要回到旧代码，用 `sync.undo_apply` 撤回接受它的那一次。
  - 同步以后，同一处代码变化挡住的条目可以一次决定，见 §12.17。
  - `layout.select` 和等待决定期间的 `local.apply` 不移动提交号；接受别的条目、换别的落点也不会带着它走。
  - 不知道连接具体加载哪个文件，所以知识库里除 Markdown 和条目自己的 TOML 以外的文件都算。用裸名启动的连接（如 `npx`）也属于间接加载，改了任何一个技能脚本都会问到它们，和同步轮次一致。
  - **Markdown 只在有把握时才不算**。下面几种情况，连接可能把 Markdown 当脚本跑，又说不准是哪一个，知识库里的所有文件就都算，改一篇笔记也会问：
    - 有一行命令交给 shell：程序或参数里有 `sh`、`bash`、`npx` 一类，又有 `-c`（`-lc`、`--command` 也算）；`env -S`；程序本身写成带空格的一行。
    - 程序、参数、工作目录里有通配、引号、`;`、`|` 这类 shell 认的符号，或者有没展开的变量。环境值里有通配或变量也算。用 `npx`、`uvx` 这类启动的有例外，见 §12.9 的 M5。
    - 点了名的文件是 `.md`、`.markdown`，或知识库自己的 TOML。写出来的文字里有 `.md` 就算（`run.md#L1`、`--code=run.md`、JSON 里的也是）；不带 `.md` 的，顺着软链走到的文件是 `.md` 也算（`sh ~/words`，`words` 是指向 `run.md` 的软链）。相对路径从工作目录、知识库和主目录各看一次。
    - 看不出通到哪里的路径，和上面 M5 说的一样。
  - 其余的不问：`python3 …/serve.py`、`sh …/run.sh`、`npx -y 包名`、`docker run …`、网址里带 `?a=b&c=d` 的，改说明文字照旧自动写。只点了目录的不算点名。
  - 整个环境值就是一个 `${env:名}` 的（`REGION = "${env:REGION}"`），只按间接加载算：改脚本会问，改说明文字不问。写在参数里的，除了用 `npx`、`uvx` 这类启动的，算「没展开的变量」，都会问。这个变量正好指向知识库里的 `.md` 时会漏。
  - 所以不能说「代码变了一定会问」：没问的，是按上面的规则有把握没有关系的；已知边界见 §12.9 的 M5。
  - `local.apply` 的确认绑定了这些效果：预览以后代码又变了，返回 `plan_changed`。
  - 用例：`codex_landings/loads.rs`。
- 纯文字照旧不问。文字变少、整条拿走，照旧只看字节级的效果。
- 读不出来的（文件不是文字、配置解析不了）记 `unknown`，暂停，不猜。
- 加密条目只说种类和条目名，不引用原文；预览、确认框和报错都一样。

| 入口 | 用不用同一套 | 说明 |
|---|---|---|
| `sync.run`、`sync.decide`、`sync.undo_apply` | 就是这一套 | 条目逐条判断，结果记在等待决定的那一条上 |
| `local.plan`、`local.apply` | 用 | 换布局（`layout.select`）之后的应用也一样 |
| `local.rollback` | 用 | 选中同步轮次时走 `sync.undo_apply` |
| 已离开布局的落点的 `local.apply`、`sync.decide` | 用 | 只撤除（§12.21），所以只有删除，没有新内容可列 |
| `local.reclaim` 的 `restore` | 用 | 只列这一处的效果，同一落点别处的不列。放回一个技能文件时，文件里有的命令、引用和设置都列，不管这次手改有没有碰到。一直要本机确认，MCP 和后台做不了 |
| `local.reclaim` 的 `reclaim` | 用 | 收回笔记和技能副本都按改了什么列，说明写到哪一行。技能副本会从一个 agent 的目录进到所有用它的落点和设备，所以另外照旧更严：文件里原来就有命令或 `@`、开头的设置有任何改动、改了可执行标记、不是 `.md` 的文件，都问；两套都算到的，只列说得更具体的那条。用例 `codex_landings::copies` |
| `local.takeover_preview`、`local.takeover` | 用 | 一直要机主验证 |
| `local.takeover_revert` | 用 | 整批退回固定带 `takeover`，一直要机主验证；写回去的原文、技能和连接里比现在多出来的也列出来，说不出是哪一条的写文件名 |
| 导入 | 用 | 看的是要导入的那一份，和「没有」比。预览不引用原文：命令、引用和设置都只说有这一类，同一类只列一次 |
| 中断后的恢复 | 不分级 | 只把没写完的那次事务退回开始前一刻，那些内容在那一刻就在文件里，没有真正撤掉过 |
| `sync.repair` | 不用 | 只动知识库的历史，不写 agent 的文件；带来的改动由下一轮同步按平常的规则判断。其中「统一文件名」（`normalize_paths`）会换掉这台电脑上正在用的知识库目录，原来的整份留作备份；文件内容和可执行标记不变 |

`codex_landings/doors.rs` 按「入口 × 内容种类」逐格核对每个入口说的是不是一样。新加一个会写的操作、或者一种新的效果，没有归类就失败。

**副本安装的技能**

`local.apply` 单独应用一个落点时，副本安装的技能以前只建了空目录，文件没有写进去（同步轮次和接管没有这个问题）。现在逐文件写入，并和轮次、接管一样，把来源记成 `out/held` 里批准的副本，之后的轮次能正常更新它。旧版本留下的空目录，再应用一次就补齐。

**用例**：`v2_c4_wiring` 的 `local_ops`（服务层）、`v2_sync_wiring::a_round_is_previewed_without_writing_the_copy_its_undo_needs`（两台设备的轮次）、`v2_c5` 的 `c5_revert`（故障、进程被杀、重试）、`v2::diff` 单测、`v2_sync_wiring::a_held_back_worktree_freezes_only_the_waiting_entries`。

### 12.17 技能目录和软链互换

技能先用软链装好，后来要换成副本（布局改了 `install`，或整文件加密后必须是权限 700 的副本），或者反过来，都是一次普通的写入。以前这里一律阻断，`sync.decide` 会一直报「a symlink and a copy cannot share the same install path」。`local.apply`、`sync.run`、`sync.decide`、`sync.undo_apply`、`local.rollback` 现在都能用，没有新参数。

**什么时候换**（`adapter::transforms::swap`）

- 链接换目录：路径上的链接必须是本机登记过的，目标没被改过。新目录权限 700，里面的文件从批准过的副本逐个写入。计划和写入都不会顺着旧链接去读写它指向的地方。
- 目录换链接：目录里的每个文件、子目录和链接都必须是本机登记过的，字节和权限都没变。多出文件、内容变了、有特殊文件都不换（Finder 留下的 `.DS_Store` 除外，见 §12.21），并说出是哪个：`local.plan`、`local.apply` 返回 `external_change`，`details.paths` 列出路径；同步轮次把这条留着等决定，`sync.decide` 返回 `blocked`，`details.conflicts` 里是 `unowned_removal` 和路径。
- 其他互换照旧是 `Unknown`，阻断；位置上是没登记过的内容时按 §12.40 处理。

**怎么写**：目录本身是一条变更，里面每个节点各是一条变更，全部在同一个写入器事务里，备份、日志、恢复都走原来的流程。`NodeState` 多了一种 `dir_mode`，带目录的权限位，只有核对过的互换才用它，这样整个目录能按原权限恢复；摘要不变，旧回执照常能用。

**目录权限也要核对**：目录的摘要不含权限，所以另外记。回执每条多两个可选字段 `before_mode`、`after_mode`，`Writer::ownership()` 的整节点片段带上 `mode`（写入时留下的权限；别人后来改的不算进去，也不算所有权变化，重复应用照样零写入），接管备份的节点多一个 `after_mode`。

- 按回执回滚：目录权限和回执留下的不一样，返回 `external_change`，不覆盖。
- 目录换链接：目录或里面的子目录权限被改过，和文件被手改一样处理，列出路径，不换。
- 整批退回：见 §12.18。
- 只比九个读写执行位。写文件时顺带建的上级目录、接管时原样留用的目录没有这份记录，旧版本写的回执、日志和备份也没有：没有记录的不核对权限，照旧恢复。
- 放宽目录权限和放宽文件同样分级：别的账户多了权限是 `visibility_expansion`；原来只有属主能进，或者所有账户多了读写权，再加一条 `secret_destination`，要机主验证。

- 目录换链接：先删里面的文件，再删子目录，备好临时链接后删掉空目录，最后把临时链接改名过去。
- 链接换目录：备好权限正确的临时目录，删掉链接，改名过去，再写子目录和文件。
- 「旧的已经拿走、新的还没放上」是日志认识的中间状态，`recover` 从这里退回原样。目录里这时多出别人的文件，恢复会停下来（`Blocked`），不删它。
- 新节点放到一个空位上时，用「已存在就失败」的改名（macOS `RENAME_EXCL`，Linux `RENAME_NOREPLACE`），新建文件、链接、目录和恢复时都一样。空档里别人放了东西，写入报 `external_change`、`details.paths` 指出位置，那份东西不动；日志留着，`recover` 报 `Blocked`，把它挪走再试就退回原样。文件系统不支持这种改名时报 `blocked`。
- 写之前先记下每条变更所在目录的设备号和文件号，放在日志旁边的 `places.json`（私有文件，写完随日志一起删；本次要移走的目录没有固定编号，记它上面最近的那个）。每个会改动文件的步骤前后都核对一次，恢复前再核对一次。目录被挪走或换掉后，写入器报 `external_change`；`recover` 报 `Blocked`，`paths` 只列这个目录，不说下面的文件已经退回，也不去动它们。`Writer::displaced()` 单独给出这些目录，服务层放在 `journal_pending` 的 `details.moved` 里。把原来的目录放回去再试，就接着恢复。旧版本把编号写在日志里面，照样认；更早的日志没有编号，照旧恢复。
  - **这次新建的目录**也一样。以前只记它上面那个，写进去以后新目录被挪走，恢复看到「那里没有」就当成已经退回，写好的文件其实留在别处。现在所有目录先建好，往里写之前补记它们的编号；退回时每移走一个，先把它从记录里去掉，所以退到一半再中断也不会把自己移走的当成别人挪走的。
  - **目录已经删掉、放不回来**：把 `places.json`（`details.aside`，通常是 `~/.config/continuo/state/writer/places.json`）挪到别的文件夹，再运行一次 `sync.run`。之后不再问目录是不是原来那个，按现在各处有什么接着退：本来就没有的算退好了；那次写入之前就有、又写过的，按 §12.16 的 `before` 逐个点名，从备份放回去就能继续；还没轮到写的算被人删掉，保持删掉，在 `local.status` 里处理。没有挪开之前什么都不动。
- 目录权限里没有属主的读、写、进入权，或带 setuid、setgid、sticky 位的，不换（`blocked`），因为恢复不回去。
- 目录留着、只有权限不同时，原地改权限，里面的东西不动。接管后换成 700 副本的目录，整批退回时靠它恢复原来的权限。

**显示和确认**：文件列表里，互换的那个路径是一行 `modify`、没有 `diff`，目录里的文件各占一行 `create` 或 `remove`。确认规则没变，按实际效果算：换成链接是 `external_reference`，外加一条 `deletion`（换掉一个目录和里面的东西），要机主验证；换成副本看写了什么，含脚本是 `executable_content`，要机主验证。同步轮次里，装法变了本来就是 `layout_change`，不会自动应用。

**几个落点共用一个安装位置**：Codex 的根落点和各个 profile 读同一个技能目录，装法必须一致。同步轮次把所有落点放在一起规划，本来就会查；`local.plan`、`local.apply` 只写一个落点，现在也查（`service/installs.rs`）。

- 这次要在共用的位置上新装或换一种装法时，看本机已生效、还在用这个位置的其他落点。它们要的装法按知识库和布局现在的内容算，所以所有落点一起改成副本时，可以一个一个应用；工作树等决定期间没有布局可比，按已批准的算。暂停的落点也算在内，它的 agent 还在读那里。算不出来的，当作要保持原样。
- 有矛盾就返回 `blocked`，不确认、不写入。`details.conflicts[]` 和同步轮次的格式相同：`kind: "install_mode"`、`path`、`targets`（两边的落点都列）、`detail`；`details.next` 说明先统一装法。
- 库里已经不给这个技能的落点不算，它下次应用时自己退出。
- 回滚也查，看的是其他落点**已经批准**的装法（§12.16）。几个落点先后换了装法，只退最早那次会让它们一起变回去，所以拦住；从最后一次往前退就能退完。用例 `codex_landings/rollback.rs` 的 `a_change_of_install_others_followed_is_not_taken_back_alone`。

**接受时，共用同一处的落点一起接受**（`sync/together.rs`）

几个落点读同一个技能目录、同一份 `AGENTS.md` 时，那里只能有一种内容。以前 `sync.decide` 一次只接受一个落点，另外几个仍是旧版本，于是每一条都互相挡着，返回 `blocked`，`local.apply` 又要求先决定，没有出路。换装法、改成整文件加密、技能脚本变了、共用文字里多了动态命令，都会这样。

- 接受一条时，把其他落点里**同一位置、同一条目、等的是同一个版本**（内容和装法都相同）的等待项一起放进这次确认。确认摘要列出全部落点，绑定包含每个落点各自的版本，验证档位按合起来的效果算。一次事务写入，一起记为已接受；中途失败就一起退回，都继续等。
- 一条笔记对几个落点都是新的、要写进同一处时也算共用，那个文件里还没有托管文字时同样算（按各落点将要写的位置比）。比的是同一条笔记写到哪里：两个 Codex 各有自己的 `AGENTS.md`、只共用技能目录的，按需笔记一起接受，常驻笔记各自决定。
- 只并入那一条。那些落点在等的其他条目不动，继续等。原来因为布局变化才等的，之后仍按布局变化等你决定，不会因为接受了一部分就自动应用。例外有两个，都是整个落点一起接受：落点整个换了目录；落点已经移出布局，而它的目录现在不在（只去掉一部分的话，剩下的没法判断，几个 Codex 落点会互相挡着，哪个都移不掉）。
- 直接接受某个落点的布局变化，照旧是这个落点的所有布局项一起接受。其中每一项又各自并入共用同一处的其他落点。
- `defer`、`revoke`、`sync.unpin` 不并入，只作用于选中的那几条。例外是直接读知识库目录的连接，它们只能一起决定，见下面「同一处代码变化一次决定」。
- 有落点在那里要别的内容或别的装法，照旧返回 `blocked`，不确认、不写入。`details.others[]` 逐个列出：`item`、`target`；`state` 是 `waiting`（它自己也在等决定）、`kept`（本机撤销过或不要那个候选，保持原样）或 `unchanged`；`wants` 是它现在要的：`{install?: "symlink"|"copy", same_content}`，要移除时是 `{removed: true}`，判断不了时是 `null`。`details.next` 说明怎么办，`details.conflicts` 和以前一样。有落点是 `kept` 时，`message` 点名是哪一条选过不要，`next` 写明先对它恢复跟随、同步一次、再接受，带着能直接照抄的命令。
- 人看确认框期间，其中任何一个落点等的版本变了，整次作废，都不写：版本变了返回 `confirmation_stale`；带了 `version` 而等待项变了返回 `plan_changed`；某个落点已经不再要这个版本，返回 `blocked` 并点名。
- 这样接受的是一条应用记录。`sync.undo_apply` 撤销它，所有落点一起回到原样，各留一个钉住项。只解除其中一个再接受，会返回 `blocked`，`others` 里另外几个是 `kept`；都解除后就能再次一起接受。

| 字段 | 内容 |
|---|---|
| `sync.held` 的 `held[].with` | 接受这一条时会一起接受的其他条目，格式同 `item`（`落点:槽位:ID`），没有就是空数组。包括同一落点的其他布局项、布局里接手同一处文件的落点，和共用同一处的落点。`version` 的摘要也把它们算在内 |
| `sync.decide` 接受后的 `with` | 这次实际一起接受了哪些，格式相同。`revoke`、`defer` 没有这个字段 |

用例：`v2_library_ops` 的 `codex_landings::decide`（换装法、一个落点要的不一样、确认期间变化、写入失败、脚本和共用文字）、`v2_import_layout` 的 `beside`（两边都新的笔记、文件里的第一条、另一边选过不要）、`v2_sealed::a_package_several_landings_link_becomes_a_private_copy_for_all_at_once`（改成加密）。

**同一处代码变化一次决定**（`Engine::one_change`）

改一个技能脚本，会挡住装了这个技能的落点，也会挡住每个落点里可能加载它的连接（用 `npx`、`python3` 启动的都算，§12.16）。三条无关的连接在七个落点上，以前要确认 15 次。现在它们是一个问题，回答一次，验证一次。

`code_changes[]` 每项是一组：

```
{
  items: [{item, version, more?}],          // 直接传给 sync.decide；version 和 held[] 里那一行的相同
  together: [["codex:mcp:crane", "claude-desk:mcp:crane"]],   // 每个数组里的必须一起决定
  connections: ["crane"], skills: ["fold"], targets: ["claude-desk", "codex"],
  files: {total: 62, paths: ["skills/tool/server.py", …]}   // 最多列 50 个，连接里点了名的在前；total 是全部
}
```

| 在哪里 | 内容 |
|---|---|
| `sync.held` 的 `code_changes` | 现在所有的组，没有就是 `[]` |
| `sync.run`、`library.*`、`layout.select` 返回的 `apply.code_changes` | 同上，这一轮之后的；算不出来时是 `null`，以 `sync.held` 为准 |
| `local.plan`、`local.apply` 因为有等待项返回 `blocked` 时的 `details.code_changes` | 涉及这个落点的组。`details.next` 说明用 `sync.decide` 一次处理；`details.items` 照旧是这个落点的全部等待项 |

`sync.decide` 的参数：`item`（可带 `version`）和 `items: [{item, version?}]` 二选一，`decision` 和 `plan` 不变。

- **读同一份代码的连接是一个整体**。知识库在这台电脑上只有一份目录，直接读它的连接跑的永远是同一份代码，做不到一条用新的、另一条用旧的。所以对同一处代码变化，它们一起接受、一起不要、一起先不决定、一起撤回。`together` 列出这些条目，页面可以显示成一行。
  - 没列到的可以单独决定：技能自己的文件，和命令里用 `${skill_dir:}` 的连接（它们读批准时留下的副本）。没有必须一起的就是 `[]`。
  - 只传其中一部分，返回 `invalid_params`，不弹确认，什么都不改，也不自动补齐。三种决定都一样，用 `item` 单条传也一样。`details.missing` 是缺的 `item`；`details.together` 是整个数组的 `[{item, version}]`，可以直接当 `items` 重新提交。接受时会被带上的（`with`）不算缺。
  - 其中有的除了代码还在等别的，比如定义也改了。它照样要一起决定，所以也在 `items` 里，那一行带 `more: true`，等的是什么看 `held[]` 里同一个 `item`。`items` 的行原样传回即可，`more` 会被忽略。
  - 接受以后不再读知识库目录的（`held[].unloads`，例如改成了 `${skill_dir:}`，或者这条被删了），可以单独接受。
- 除了上面这一条，`items` 可以是整组，也可以只挑一部分，但必须都在同一组里。三种决定都能用：`accept` 接受，`revoke` 全部不要，`defer` 先不决定。每次都是一次确认、一个事务，一起成一条应用记录；接受要机主验证。
- 哪些进组：等待的原因**只有**代码变化，或者属于上面说的整体。连接的定义和批准时一样；技能除了代码文件，其余文件、装法、说明都一样。还改了定义或文字、被手改过、布局变了、密钥没放行、排法变了、新装、要移除的，都不进组，照旧一条一条决定。一条接受时会带上不在组里的条目（`with`），它也不进组。
- 按共同变了的文件分组：两处代码分别改、没有任何一项同时受两处影响时，是两组。只剩一项，或者接受其中任何一项本来就带上整组时，不列。
- 共用同一处的落点还是上面那一套：只挑其中一个落点，另外几个照样一起接受，写在返回的 `with` 里。
- 确认框先写「一次接受同一处代码改动：连接 3 个、技能 1 个、落点 7 个，共 28 项」，再写「变了 N 个文件：…」，然后每条连接、每个技能一行，后面是它的落点。连接的命令和「会加载哪些变过的代码」各只说一次；带密钥的连接照旧另列一条「密钥会交给变过的代码」。文件很多时正文里截短，详情里是全部，一行太长就分成几行。
- **确认以后跑的是哪一份**，确认框里有一句（版本号是知识库提交号的前 12 位）：
  - 接受：「知识库目录从版本 X 换到 Y，从那里加载代码的连接都跑那一版的代码」。撤回时是「从版本 X 退回到 Y」。
  - 接受的只是连接的定义，那里的新代码以前选过不要：「从知识库目录加载代码的连接跑那里现在的代码（版本 X），不是知识库里更新的那一版」。
  - 只接受了技能：「从知识库目录加载代码的连接还没决定，继续跑那里现在的代码（版本 X）」。
  - 不要、先不决定：「知识库目录不动，从那里加载代码的连接继续跑现在的代码（版本 X）」。配置文件现在不在的另有一行，不写成它正在跑哪一版。
- **接受就要真的换到新代码**。写入、批准记录和知识库目录在一个事务里，有一样到不了就都不算：返回 `blocked`，什么都不改，`details.holding` 是 `[{item 或 path, reason}]`，写明谁挡着。会挡住的有：整体里有一条被手改过、停用了、现在算不出来，或者它的配置文件现在不在（见下面「配置文件暂时不在」）；知识库目录里有没提交的改动；别的 agent 用自己的链接直接读着那里，会读到没确认的代码（§12.37「直接读着知识库的」）。`reason` 都是中文，可以直接显示。因为手改挡住时错误码是 `external_change`，另带 `details.item`。这时仍然可以选不要。
  - 手改挡住的，出路只有一条：先用 `local.reclaim` 的 `restore` 恢复成上次批准的样子，再来接受。这样会换掉手改的内容，所以 `reason` 先提醒自己另存一份，也写着恢复时的备份放在哪个目录。
- 看确认框期间，其中任何一项变了，整次作废，什么都不写：版本变了是 `confirmation_stale` 或 `plan_changed`，多了别的改动是 `invalid_params`，已经被决定掉是 `not_found`。写到一半失败，全部退回，都继续等。

**配置文件暂时不在**：agent 正在重装、外接盘没插上、有人把文件挪走了，账上这条连接还在。文件一放回来，它跑的就是那时知识库目录里的代码，所以不管文件现在在不在、读不读得到，它一直算在整体里。

- **后台同步**：知识库目录停在原处。普通文字、技能，和读固定副本的连接照常送到别的落点。
- **接受、撤回**：整组退回，不弹确认，返回 `blocked`。`details.holding` 一个文件一行，写着是哪个 agent、哪个文件，例如「Codex 的 ~/.codex/config.toml：这个文件现在不在，…」。整个目录不在时写的是那个目录，说法和 §12.37 相同。
- **两条出路**：
  - 把文件放回来，再接受。内容和挪走以前不一样的，照手改处理。
  - 真的不用了，把落点移出布局，同步一次，再接受移除，其余的就能继续。移除的确认框把那个文件里拿不掉的**全部**列出来，不管它读不读知识库目录：「Codex 的文件 ~/.codex/config.toml 现在不在，里面的连接 crane、kite、press 拿不掉。哪天放回来，它们还在里面，Continuo 不再管，要你自己删；其中 crane、kite 跑的是那时知识库目录里的代码，不会再问你」。文字也一样，写「里面的文字 …」。整个目录不在的，记录留在 `local.status.left`，放回来以后还能用 `local.apply` 拿掉（§12.21），那一句写的是「「本机应用」页会列出来，在那里拿掉」。
  - 那个目录里还有链到知识库目录的链接时（Claude Code 的技能），要先单独接受移除这个落点，再接受其余的。直接整组接受会被挡住，`details.holding` 写明先接受哪一项，例如 `claude-trip:always:house`。
  - agent 已经卸载、但它的目录还在时，照旧不动它的东西（§12.27），移除不能接受。`details.holding` 会写明下一步：把那个目录也挪走或者删掉，同步一次，就能接受。
- **只移除一条，落点还在用**：文件不在，不等于人已经删掉了这一条，文件放回来它就又在 agent 里。所以同样返回 `blocked`、写「这个文件现在不在」，放回来再接受。它读不读知识库目录、是连接还是文字、Claude Code、Codex 还是 Hermes，都一样。只改了定义的、撤回一次新装的，也是这一句，不说成「被手改过」。文件还在、人只是把那一条删了的，不用先恢复，直接接受（§12.21）。
- **要往里加一条**：撤回一次移除、接受一条新连接时文件不在，也返回 `blocked`、写同一句，不在原处另建一个只有那一条的文件：那样原来的文件就放不回去了。撤回移除时，哪怕那个文件里已经没有别的知识库内容，只要 Continuo 最后一次写它时里面还有字，也等它回来。不等的有两种：文件从来没有过，或者最后留下的是空文件。
- 原来的文件真的没有了，又还要用这个 agent：`local.reclaim` 的 `restore` 会新建一个，里面只有知识库的内容。里面本来就没有知识库内容的，没有东西可恢复，自己建一个空文件就行。`details.next` 里写着。
- **不要、先不决定**：照旧可以。确认框里给每个不在的文件加一行「Codex 的连接 crane、kite 现在没在跑：它的文件现在不在（~/.codex/config.toml）。放回来以后，跑的也是这一版」。文件全都不在时，前面那句只写「知识库目录不动，还是现在的代码（版本 X）」。
- 是不是不在，和 §12.37 用同一处判断（`reach.rs` 的 `not_there`）。
- 用例 `codex_landings::away`：一个文件不在、整个目录不在各走一遍接受、放回、移出布局、不要；三家的文件同时不在时跑一轮后台；撤回；agent 卸载了；落点改了名字；移除之前人已经自己删掉的。`codex_landings::leaves` 三种 agent 各一遍：移除、改定义、新装、撤回新装、撤回移除时文件不在；从来没有过的和留下是空的文件照常新建；人自己删了那一条；技能单独不在时移除；落点移出布局时文件或整个目录不在。`codex_landings::one_code` 的随机操作里有「文件不在、再放回来」。

**没决定之前，知识库目录不换**。只要有一条连接会读到的代码变了，不管那个技能装没装到落点上，目录都停在旧提交，等决定了再动。别的 agent 用自己的链接直接读着那里的技能或文字，也一样停（§12.37「直接读着知识库的」）。改动来自页面保存、别的设备推送、`import.commit`、`import.batch_commit` 都一样；批次导入以前提交完就直接换目录，等于没批准的代码已经能跑。人自己在知识库目录里改文件是例外：连接马上就会读到，Continuo 不还原，下一次决定时会点名。

旧版本允许只接受其中一条，于是批准记录是新的、跑的还是旧的。更新后的第一轮同步把这样的记录改回它实际在跑的那一版，新代码重新和其他几条一起问。

| 错误 | 什么时候 |
|---|---|
| `invalid_params` | `item` 和 `items` 同时给或都没给、`items` 是空的或有重复；有的条目不在同一组里，`details.items` 点名，`details.next` 说明 |
| `invalid_params`，带 `details.missing` | 只传了必须一起决定的一部分，见上 |
| `blocked` 或 `external_change`，带 `details.holding` | 知识库目录换不到新代码，见上 |
| `not_found` | 有的条目已经不在等待，`details.items` 点名 |
| `plan_changed` | 带了 `version` 而这一项变了，`details.item` 点名 |

返回：`accept` 和以前一样是轮次报告，另有 `with`（`items` 以外又带上了哪些）和 `items`；`revoke`、`defer` 是 `{items, decision}`。传 `item` 时返回不变。命令行里多个 `--item` 时不能带 `--version`，用 `--plan`。

旧版本写下的生效清单没有记「只有代码变化」，更新后要先同步一轮，才会出现分组。

**都不要以后**

- **不再问**：等待项的版本以前把知识库的提交号也算进去，所以不要一处代码改动以后，知识库再有任何提交，同一份改动又会冒出来。现在按这条连接会加载的代码算：代码没再变就不问，再变才问。撤回（`sync.undo_apply`）以后也一样；以前撤回过的连接，代码再怎么变都不会再问。
- **一直看得见**：知识库目录留在旧代码，这些连接还在用旧的，`sync.held` 和 `sync.status` 的 `declined` 一直列着，不算进 `held` 和 `code_changes`。每一项是一次决定，形状和 `code_changes[]` 一样，多三个字段：

  | 字段 | 内容 |
  |---|---|
  | `at` | 什么时候选的，秒 |
  | `by` | `revoke`：点了不要；`undo`：接受以后又撤回 |
  | `record` | `undo` 时是撤回的那条应用记录，`revoke` 时是 `null` |

  代码再变、重新在问了，或者代码改回去以后，自己消失。
- **重新决定**：把这一项的 `items` 原样传给 `sync.unpin`，只确认一次。只传 `together` 的一部分是 `invalid_params`，和 `sync.decide` 一样；`version` 对不上是 `plan_changed`；哪条没被钉住是 `not_found`；后两种 `details.item` 点名。做完马上回到 `code_changes` 里等决定，新代码不会因此生效。返回 `{method, scope, items, code_changes}`；`code_changes` 是 `null` 时（当场算不出来，或者解除的和代码无关），以 `sync.held` 为准，再不行先同步一次。
- 目录留在旧代码期间，第一次应用新落点、导入、换布局需要知识库里最新的那一版，会返回 `blocked`，`details.next` 写明有几个连接、在哪里点「重新决定」、之后会一起再来问，`details.items` 是这几个连接。页面照 `declined` 那一行的 `items` 整行传给 `sync.unpin`。

**撤回也按整体**：`sync.undo_apply` 撤回接受代码的那一次时，连接的定义、批准记录和知识库目录在一个事务里一起回到写入前，目录退回到旧提交。后来又有别的条目用上了新代码、旧提交在 `main` 里已经找不到、目录里有没提交的改动，都会退不回去：返回 `blocked`，`details.holding` 点名，什么都不改；是后来的写入挡着时，`details.first` 写明先撤回哪几次（§12.16）。`local.rollback` 选中同步轮次时走的也是这一套；选中普通应用时不动目录，见 §12.16。

命令行：`continuo decide --item A --item B … --decision accept`，`continuo unpin --item A --item B …`。

用例：`codex_landings::at_once`（一次接受、全部不要、只传一部分、带着别的改动的、各种错误、确认期间变化、写入失败、文件很多）、`codex_landings::whole`（目录换不过去就不算接受、整体撤回、后来的条目用上了新代码、不要以后一直看得见、旧版本留下的状态、几种入口都不提前换目录）、`codex_landings::loads::a_refusal_lasts_until_the_code_is_another`、`codex_landings::one_code`（随机操作和进程被杀，每一步之后核对：每条连接实际读到的代码，等于账上它批准的那一份）。

**给其他包**：把一批节点放在一起核对时，用 `Writer::digest_among(&managed, path)`，不要用 `node_digest`。同一批里上层是链接时，它把下面的路径当成不存在，不会顺着链接去读。

**用例**：`v2_writer` 的 `writer_swap`（两个方向，在每个写入步骤真实退出进程再恢复，恢复过程也逐步中断）和 `writer_races`（空位上突然多出东西、写到一半目录被挪走或换掉、本次新建的目录被挪走、目录已经删掉时怎么接着退）、`v2_c4` 的 `c4_swap`（轮次、决定、撤销、中断）、`v2_c4_wiring` 的 `local_ops::an_apply_swaps_a_linked_skill_and_a_copy_both_ways`。

### 12.18 接管时已有的技能

本机装 Continuo 之前就有的技能，导入后可以直接接管。以前 `local.takeover_preview` 返回 `unknown_effect`，有现成技能的电脑都接管不了。没有新操作；`local.takeover_preview` 和 `local.takeover` 多一个可选参数 `replace_links`，见下面的「链接」。`local.apply` 也能换掉没登记过的目录，要本机确认，见 §12.40。

**要安装技能的位置上已经有东西**（`takeover::skills`）

| 现有的 | 怎么办 |
|---|---|
| 普通目录，含子目录 | 每个文件和库里的一致才换成软链；安装方式是副本时，一致的文件原地认领，目录留着 |
| 目录里的文件是软链（如只有 `SKILL.md`） | 按软链指向的内容核对，一致才换；软链指向的文件不动。最终位置不在允许读的范围内就不读，按「链接」列为 `unverified_link`，可以选择移走 |
| 整个目录是软链 | 核对它指向的内容，一致才换；它指向的目录不动。核对不了的见「链接」 |

- **一致**：文件一个不多、一个不少，字节和执行位都和库里这条技能的现在或历史上某个版本相同。导入不记来源位置，但原样存下每个文件，所以拿库的历史来认。导入之后在库里改过、改名导入的，也认得出来。空子目录和权限不影响判断，照样备份和恢复。
- **Finder 留下的 `.DS_Store`**（§12.21）不算多出来的文件，也不在 `resources` 里。换成软链或移除目录时它一起删，退回时放回来；目录留着的（安装方式是副本），它也留在里面。
- **不一致**：预览 `ready: false`，每个对不上的文件各是一条 `blockers`，`kind: "hand_edit"`，`path` 是那个文件，`detail` 说明属于哪条技能。多出来的、改过的、少了的、特殊文件、超过 8 MiB 的，都算。什么都不写。有硬链接的文件没法核对，也是一条，`detail` 说的是硬链接和怎么解开，见 §12.42。
- 目录没有属主写权限或带特殊权限位、目录名和技能 ID 只差大小写：同样停在预览，因为退回时恢复不成原样。
- 普通文件带特殊权限位（setuid、setgid、sticky）也停在预览（交叉审查第 6 项），每个文件一条 `hand_edit`。写入器不写这些位，以前接管能成功、整批退回却会卡住。凡是这批要改、要换、要删的文件都查，包括 `CLAUDE.md`、`.claude.json` 这类只改其中一段的。

**同一份技能还在别处**（Hermes 分类目录、`~/.codex/skills`、另一个名字的目录）：在同一个事务里移除，agent 不会读到两份同名技能（§6 的 L2）。同名但内容不同的，停在预览并逐个文件说明；和库无关的技能不动。来源是软链的只移除软链，条件见「链接」。移走技能后空下来的分类目录留着。

**链接**（交叉审查第 5 项）

以前只要链接指向的目录和库里的某个技能重名，就当成导入来源移走，可能移掉别的工具的入口。现在分三种，按需读取的文字（整个目录是软链，或只有 `SKILL.md` 是软链）和技能一样处理：

| 链接 | 怎么办 |
|---|---|
| 指向的内容核对过，和库里现在或历史上的某个版本一致 | 自动换掉或移除，不用再问 |
| 自己的名字和库里的技能或文字相同，但内容对不上，或者没法核对 | 停在预览，等人选。每个链接一条 `blockers`：`kind: "unverified_link"`，`path` 是链接的位置，`link` 是链接里写的目标原样（相对路径也不展开），`behind` 是固定值：`unread` 没批准读或读不到、没核对过，`different` 核对了但内容不同；`detail` 是同一件事的整句说明 |
| 名字不同，只是它指向的目录或文件和库里的重名 | 保留，不拦接管，列在 `kept_links` 里 |

- **包里的链接**（交叉审查 C）：以前核对技能包时，包内链接指到哪就读到哪。现在每个链接逐个按解析后的最终位置核对范围，中间再经过一个链接也一样；范围之外的不读，当作对不上。安装位置上、库里也有这个文件的，可以用 `replace_links` 选走；多出来的链接，以及别处同名目录里的链接，仍是 `hand_edit`。技能根目录本身在范围外时，里面什么都不看，由规划器拦下。
- **可以读哪里**：这批落点各自的适配器读范围；为导入批准过的来源目录；Continuo 自己的工作树和 `out/held/`。每个链接都先解析到最终位置，在这几处之内才读，否则只看链接里写的目标。目录里属于适配器排除范围的部分（如 `~/.codex/skills/.system`），不读内容也不进去看，这一份就算对不上。不会为了核对扩大范围。
- **批准过的来源目录**：`import.batch_commit` 确认后，把这批真正存进库的第三方技能的来源目录（`vendors` 里点名、核对过的那个技能目录，不是整个检出）记到本机的 `import-sources-<repo_id>.json`，仅本人可读，不进同步仓。只有接管核对时用它。目前需要批准来源的只有第三方技能；自有技能本来就在适配器读范围内，将来有了单独的来源入口，也记在这里。以前导入的、在别的电脑上导入的没有这份记录，按「没法核对」处理。
- **`replace_links`**：要移走的链接位置，取自 `blockers[].path`，可以给一部分，也可以全给；不选就不传（空数组按目录规则返回 `invalid_params`）。选中的链接只移链接本身，它指向的目录和文件不动，和其他节点一样记进这批备份，退回时原样恢复。列了不需要选的路径没有作用。
- **返回**：`replaced_links` 是按选择移走的链接，`kept_links` 是保留的，每项都是 `{path, targets, original_target?, new_target?}`；`new_target` 只在原位换成指向库里的软链时才有。只要还有没选的，`ready` 仍是 `false`，两个列表照样返回。
- **确认**：选择进入计划摘要和确认绑定，确认框写明移走几个、每个在哪、原来指向哪，验证方式不变。`local.takeover` 要带同一份 `replace_links`：确认前链接被删、改了目标，返回 `plan_changed`；没带或少带，返回 `blocked`。MCP 和后台带这个参数，两个操作都返回 `needs_local_confirmation`。

**显示和确认**：换掉和移除的每个节点都在 `resources` 里。效果按实际写的算：换掉一个目录是 `deletion`，建软链是 `external_reference`，含脚本的技能是 `executable_content`。接管本来就要机主验证，没有变。`blockers[]` 有路径的都带 `path`，页面可以直接列出。

**退回**：每个文件、目录和软链恢复成接管前的字节、权限和目标，接管备份不删。

- 接管后有人在技能的位置放了自己的目录：`external_conflicts` 只列这个目录，不逐个列里面的文件；`keep` 它就整个保留。
- 接管后安装方式又变过（如换成 700 的副本），也能退回。
- 目录的权限在接管后被人改过：`external_conflicts` 列出这个目录。改回去就照常退回；`keep` 它就保留现在的权限，里面的内容照样退回。接管时原样留用的目录，退回本来就不动它。

**限制**

- `~/.claude/skills` 这样的技能根目录，或 `~/.codex` 这样的配置目录，**本身**是软链时，导入那一步就返回 `out_of_scope`，到不了接管：v2 不顺着没批准过的软链走。`details.path` 是那个目录（`~/` 开头），`details.reason` 写着原因和怎么办：换回原来的目录，里面放链接指向的内容，再试一次。App 直接显示这两项。不会列出链接指向哪里。
- 指向没批准过的位置、名字也和库里的对不上的软链，认不出来，留在原处；连它指向的名字都不同的，也不列进 `kept_links`。
- 扩展属性不备份，和其他写入一样。

**用例**：`v2_c5` 的 `c5_skills`（各种形态一起接管再退回；每一种写入步骤被杀后恢复；三家的互换逐个被杀、逐个写入失败；十一种不一致各在三个位置上点名；Finder 留下的文件不碍事），`v2_sync_wiring` 的 `takeover_skills`（只走服务：批量导入 → 接管 → 再次应用零写入 → 换成副本 → 退回后逐字节、逐权限一致；改名导入又在库里改过的；三家各 12 个指向同一个外部检出的软链，批准过来源的不用选，没批准的全选后接管，退回后逐个恢复，外部检出不变），`v2_writer` 的 `writer_swap::a_directory_that_stays_only_changes_its_permissions`。

### 12.19 几个落点共用一处内容：预览和实际一致

Codex 的根落点和各个 profile 读同一个 `AGENTS.md`、同一个技能目录。知识库页用七个落点（Claude Code 两个，Codex 根加两个 profile，Hermes 两个，原生文件五处）测出三个问题，都已修。没有新操作，也没有新参数。

**改一次共用文字，Codex 三个落点被冻结**

- 原因是首次应用留下的基线不对，不是判断错。`local.apply` 一次只算一个落点，回执里共用片段的读者（`Fragment.readers`）每次都被最后应用的那个覆盖。下一轮把三个落点合在一起算，另外两个就成了「新增的读者」，得到 `visibility_expansion`。
- 现在应用一个落点时，保留这处内容上已经登记的其他读者。五处都自动更新，再应用一次是零写入、不用确认。
- 判断规则没有动。真的多了读者照旧要确认：新落点第一次应用；某个 profile 开始用另一个 profile 已经装在共用目录里的技能。
- 用旧版本逐个应用过的电脑，回执还是旧的，下一次改共用文字会再问一次。接受以后就正常，或者先把每个 Codex 落点再应用一次。

**预览说自动、实际被冻结**

- `library.preview` 以前只看库里内容的效果，不看写原生文件带来的效果。把技能加进一个组合，预览说 `auto`，那一轮却因为新建链接或多了读者而冻结。现在两边都用 `sync::Engine::derived`，`targets[].class`、`reasons`、`effects` 和 `also[]` 都算上。
- 仍可能不同的：离线太久后第一轮的汇总确认、还没授权的密钥、几个落点写同一处但内容冲突。这些只有轮次里才知道，碰上时那一条会冻结等决定，不会悄悄写进去。

**还没应用的 Codex profile，预览说 `AGENTS.md` 受管段被删除**

预览以前只渲染这次改到的条目，共用文字没算进去，那一段就成了空的。现在显示整个落点（§12.14）：改人格文字只列这个 profile 的配置文件，改共用文字时三个落点给出同一份差异。用 `sync.decide` 接受其中一条，整个落点一起生效，和预览一样。

**`developer_instructions` 只有键名**：见 §12.16 的 `diff`。只有这个键的来源全部是笔记、值是文字时才显示；来源里有连接，或没有来源记录的，照旧只给键名。出口仍是 `Differ::show`，它按来源拦下的内容会退回成一行键名，所以加密条目不会漏出原文。

**用例**：`v2_library_ops` 的 `codex_landings`（七个落点；每次改动都把预览和轮次的结果逐条对照），`v2::diff` 单测。

### 12.20 加密条目能用、纯本机导入、首次写入（`m1-encrypted-use`）

**整文件加密的条目怎么解开（`V/secrets/sealed.rs`）**

- `Opener` 在内存里解开 `notes/<id>.md.age` 和 `skills/<id>.tar.age`，只用本机设备钥匙，并且本机已确认当前收件人名单。`Approved::opened`、`landed_at`、`Staging::clear` 带着它去组合、渲染和读取；`Approved::view` 不解密，返回资料库内容的操作都用这一个。
- 解不开时只挡住引用它的落点，返回 `blocked`，`details` 里有 `encrypted`（`notes/<id>` 或 `skills/<id>`）、`reason` 和 `next`：

| `reason` | 意思 | 怎么办 |
|---|---|---|
| `not_recipient` | 本机不在收件人名单 | `recovery.create`，或 `device.request` 后在可信设备批准 |
| `recipient_confirmation` | 名单变了，本机还没确认 | `device.confirm_recipient` |
| `key_unavailable` | 读不到设备钥匙 | 解锁后重试 |
| `ciphertext_invalid` | 密文损坏、被换掉，或解开后不是合法条目 | 在可信设备上重新加密发布 |
| `credential` | 正文里有像凭据的文字 | 改用密钥引用后重新发布 |

- 同步时，解不开的落点整个暂停：保持本机已批准的版本，不当成删除，也不当成布局变化。接管是一整批，有一个落点解不开就停在 `missing_required_resource`，并写明原因；`local.apply` 仍可以单独写其他落点。
- 恢复之后要先 `sync.run` 一次，本机资料库才会前进到名单更新后的提交。

**明文留在哪里**

- 明文只在五处：写进 agent 的原生文件、`out/held/` 的副本、写入器事务进行中的自包含日志、`state/texts/` 的备份和获准版本（手改比对和冻结时的渲染要用）、接管批次里接管前的原文件（`state/takeover/`，Base64 形式，整批退回要用）。文件都是 0600 或 0700，目录是 0700。不再使用的 `out/held/` 副本由下一轮同步清理。写入器的备份满 30 天就清，没退回过的接管批次例外（§12.46）。
- 加密技能一律装成副本，不用软链；脚本保留属主的执行位。按需读取的加密文字，索引行指向 `out/held/notes-<id>/` 里的副本。
- 手改不能收回到资料库，否则明文会进 Git：`local.reclaim --action reclaim` 返回 `blocked`，`details.actions` 是 `restore` 和 `unmanage`。

**谁能看到（`Confidential`）**

- 判断依据是「本机有的任何提交里加密过」，查不出来就按加密处理。`conceals` 决定一个文件给不给差异正文，来源不明的部分也不给；`screen` 去掉效果说明里引用的原文，风险种类和档位不变。所有带效果的预览、确认和写入前的重新核对都先经过它，包括恢复和收回手改。
- 恢复和收回只列要写的那一段实际触发的效果，不带同一落点里其他条目的。
- 导入时还不知道哪些文字会选加密，所以导入预览从来不引用原文：只写「文字里引用了外部文件」「文字里有会运行的命令」或「SKILL.md 开头除了名字和说明，还有别的设置」。
- 新增返回内容的操作要先问 `Confidential`。`library.read` 对加密条目只给元数据。
- 守门测试 `v2_sealed::no_operation_returns_the_text_of_an_encrypted_entry`（一组五条，按状态分开，可以同时跑）合起来遍历整个操作目录。目录里加了操作而没在 `reaching` 里登记，就会有一条不过。

**文件权限（`Confidential::tighten`）**

- 含加密内容的原生文件去掉组和他人的权限，属主的读写和执行位不变。预览的 `manual_steps` 和确认摘要里写明「因为含加密内容，权限会收紧为仅本人可读」。`local.apply`、接管、同步自动应用、`sync.decide` 和收回时的恢复都用这一个函数。
- 文件里不再有加密内容时，不自动放宽。
- 别的程序又放宽权限时，不算手改，也不为此单独写一次；`local.status` 的 `readable_by_others` 列出这些文件，下次写入时收紧。
- 加密的那一刻就收紧已经含这一条的文件，见 §12.14「加密时收紧权限」。只收紧了权限的写入（`Receipt.tightens`）不能回滚，写入器核对更早的回执时把它当作没有改过文件。
- 普通回滚写回去的内容如果还含加密条目，文件仍是仅本人可读，预览和结果的 `manual_steps` 会说明。写回去的是不含加密内容的原文件时才恢复 0644，这属于放宽，会多一次系统验证。`local.takeover_revert` 是整批退回接管前的样子，照旧给回原来的权限。原来就有的目录保持原权限。

**分级**：按解密后的真实效果。加密文字里的动态命令、加密技能里的脚本照样等确认；纯文字照常自动应用。

**没有私有仓时的批量导入**

- 本机批准过远端、并且已经首推过，才走原来的「提交并推送」。否则只提交到本机，返回 `published: false`；连上之后由 `sync.run` 推送，远端核对、私有性检查和全历史扫描不变。
- 有下面任何一类就整批挡住，什么都不写：`details.reason` 是 `private_remote_required`，`details.needs_remote` 分成 `synced_secrets`（要同步的密钥）、`local_secrets`（仅本机的密钥）、`encrypted`（要加密的内容），`next` 是 `repo.remote` 或 `sync.run`。仅本机的密钥也要私有仓，因为资料库的密钥清单要记它的名字，而清单只和收件人名单一起发布。选 `discard` 的不挡。
- `import.batch_preview` 在这种情况下多返回 `local_only.needs_remote`，可以在提交前提示。
- 确认的是「怎么存」，不只是内容：推送还是只存本机、已批准的仓库（地址和它背后仓库的身份）、上面核验过的提交，都进预览摘要和确认绑定。等人确认时任何一样变了，返回 `plan_changed`，什么都不写；重新预览后按新的文案再确认。提交只按确认过的方式做，不再另外判断一次（`batch_ops::Store`）。用例在 `v2_import_layout`：本机变推送、推送变本机、同一地址换了仓库、仓库上多了提交。
- 别的操作没有「有时推、有时不推」又没绑定的情况。会推送的只有三处：批量导入；`sync.run`（绑定里有本机提交、远端地址和路径，有远端就推，没有就不推）和 `sync.resolve`（绑定里有仓库身份和它的提交，总是推）；设备和密钥类操作（`library.encrypt`、`secret.publish`、`secret.forget`、`device.request`、`device.approve`、`device.revoke`、`recovery.create`，绑定里有远端地址，总是推；`secret.set` 和 `device.confirm_recipient` 只改本机）。其余写入知识库的操作只提交到本机，等下次 `sync.run`。

**先选布局、再同步**

- 本机从没写过的落点（包括导入时只登记了位置、还没写入的），同步跳过它，不写也不列成等待（§12.31）。`local.apply` 一次确认整个落点，按布局变化和全部真实效果分级，成功以后才开始自动更新。
- 写过、又被退回或不再管理的落点不走这条，仍要逐条决定。预览后又同步进新内容，带 `plan` 的 `local.apply` 返回 `plan_changed`。

### 12.21 撤除：不再使用的内容从 agent 里拿掉

条目从组合里拿掉、从库里删除、依赖它的技能不再安装，或者整个落点离开布局以后，agent 里由 Continuo 写入的文件、目录、软链和配置键一起撤掉。以前它们留在原处，服务却报已生效。没有新操作，也没有新参数。

**撤什么**（`adapter::planner::retire`）

要同时满足四条，缺一条就不动：

1. 所有权账本记着这一处是 Continuo 写的，读者里有正在写入的落点；
2. 当前内容和回执一致。技能目录以整个包为单位：里面每个节点都一致才撤，有一个陌生或手改的就整个包都不动。核对方式和 §12.17 的互换是同一个函数（目录权限不在内，见下表）；
3. 这个落点现在渲染的计划里没有它；
4. 没有别的落点还在用。按实际文件和键判断，不看落点编号，所以两个 Codex 目录共用的技能根要等最后一个不用了才撤。

配置文件只删 Continuo 写的那个键和它旁边的分隔符，其余字节不变：别的连接、单独成行的注释、空格和换行都留在原处。JSON、TOML 和 YAML 都是这样，包括 Hermes 写成一行的 YAML（`mcp_servers: { a: …, b: … }`）。没有账本记录的一律不碰。

TOML 和 YAML 每次删完都拿结果和原文比对：除了这一项和它的分隔符，还有别的字节变了，就算没法只删这一项。例如 YAML 里用了锚点、`? 键`，同一张表里有重复的名字，键在三层以上又有手写的排版，或者 TOML 写成一行、文件里又混用两种换行。这时不重排文件，按「要手工删」处理：文件保持原样，账本记录留着，其余改动照常执行。`local.plan` 的 `manual_steps`、确认摘要，以及 `sync.decide`、`sync.undo_apply` 返回的 `manual_steps`（没有就不返回这个字段）写明哪个文件要删哪一项；`local.status` 里这一处是 `kept`。人删掉以后，下一次 `local.apply` 清掉记录。

| 情况 | 结果 |
|---|---|
| 写法没法只删这一项 | 不动，提示手工删 |
| 被手改过 | 不动。`local.status` 里是 `edited`，`local.plan` 的 `manual_steps` 说明。用 `local.reclaim` 决定：`restore` 移除，`unmanage` 留给自己管 |
| 技能目录里有陌生或手改的文件 | 整个目录都不动，列出是哪几个文件（见下面「整个留下的技能目录」） |
| 还在用的技能少了一个子目录，里面有别人的文件 | 这是更新：只撤 Continuo 写的文件，子目录留下 |
| 别的程序放宽了文件或目录的权限 | 不算手改，照样撤；回滚按撤除前的权限放回 |
| 读不到已批准的提交 | 返回错误，不撤 |
| 加密条目解不开 | 落点暂停，不撤（§12.20） |
| agent 不在、版本未知、落点停用 | 落点暂停，不撤；占着同一个目录的旧落点也不撤 |
| 落点离开布局，同时 agent 刚卸载或版本变成未知 | 也先暂停：`fate` 是 `keep`，`sync.decide` 返回 `blocked`，`waits_for` 是这个落点自己。agent 恢复后，同一个决定照常撤 |

**整个留下的技能目录**（`kept_packages`）

只拆一部分会留下不能用的技能，所以要么整个撤，要么整个不动。`kept_packages` 一直是数组，没有就是 `[]`：

```json
[{"path": "/…/.hermes/skills/fold", "entry": "fold", "targets": ["hermes"],
  "files": [{"path": "/…/.hermes/skills/fold/user.txt", "reason": "foreign"},
            {"path": "/…/.hermes/skills/fold/SKILL.md", "reason": "edited"}]}]
```

`reason` 只有两种：`foreign`（不是 Continuo 写的）和 `edited`（Continuo 写的，后来被改过）。陌生的子目录只列它自己，不展开。

**Finder 留下的 `.DS_Store`**（`adapter::transforms::swap::litter`）

Mac 上用 Finder 打开过的文件夹都会有这个文件，它不是谁的内容，所以不算陌生文件，也不会让目录留下。

- 只认普通文件，而且名字正好是 `.DS_Store`。同名的软链或文件夹照旧算陌生。
- 目录里没有别的陌生或手改内容时，它随目录一起删，先备份，`local.rollback` 会放回来。`sync.undo_apply` 是按生效清单重新写一遍，只放回 Continuo 的内容，不放回它。有别的东西时整个目录不动，它也不动，`kept_packages` 只列别的那些。
- 撤除、换布局、换装法（§12.17）、接管和退回接管（§12.18）、`local.rollback` 用同一个判断。
- 预览、确认内容、`files`、`effects` 都不列它。它仍在写入计划里，确认绑定的也是带着它的计划：预览以后 Finder 又改了它，确认时返回 `plan_changed` 或 `confirmation_stale`，重新预览一次就行。

| 在哪里 | 位置 | 别的变化 |
|---|---|---|
| `local.plan` | 顶层 | `files` 不列这个目录，`manual_steps` 有一句同样意思的中文 |
| `local.status` | 每个 `targets[]` | 目录里没改过的节点是 `kept`；手改过的仍是 `edited`，可用的动作不变 |
| `layout.preview_switch` | 顶层，和 `retire` 并列 | 目录里每一处的 `fate` 都是 `keep` |
| `local.rollback_preview` | 顶层，和 `kept` 并列 | `files` 不列这个目录 |
| `sync.held`，以及 `sync.run`、`library.*`、`layout.select` 返回的 `apply.held` | 每一条 | 意思是「现在接受，这个目录会整个留下」 |

`local.apply` 和 `sync.decide` 的返回值里没有这个字段，确认摘要里写明哪个目录留下、因为哪几个文件。`sync.decide` 遇到手改过的文件仍然返回 `external_change`，要先决定那处手改；只有陌生文件时可以接受，条目不再等待，目录留下。陌生文件移走、手改处理完以后，下一次撤除（或 `local.apply`）把整个目录一起移除。

**怎么确认**：删除不会自动应用。

- 收到的删除、`library.*` 提交后的那一轮：条目留在 `sync.held`，文件不动。`sync.decide` 接受后才撤，`sync.undo_apply` 放回。
- 直接改完库再 `local.apply`：预览的 `files` 里列为 `remove`（配置文件是 `modify`），效果是 `deletion`，确认后和其他改动在同一个事务里写。`local.rollback` 放回，权限和软链也还原。
- 写到一半失败，当场整个退回（§12.16），条目继续等待，原因解决后可以再接受一次。
- 从共用的配置文件里拿掉连接时，确认摘要除了文件，还逐条写明是哪个连接（`从 …/config.yaml 移除连接「crane」`）。
- 要撤的某一处读不到，或路径上有软链时，只有这一处不撤，记录留着，`manual_steps` 说明；其余照常撤。

**`local.status`** 多一个状态 `remove`：库里已经没有它，本机还有，等 `local.apply` 或 `sync.decide`。以前显示成 `update`。还有一个状态 `kept`：库里已经没有它，但会留在本机（要手工删的键，或整个留下的技能目录），`actions` 是空的。

**离开布局的落点**

- `layout.select` 记下选择以后，在同一事务里按新布局算一轮，结果放在返回值的 `apply`，形状和 `library.*` 提交后的一样。这一轮不联网，也不动 agent 的文件；本来可以自动应用的纯文字留给下次同步。确认的内容和档位没有变。
  - `apply.held`：在等决定的条目，`sync.held` 里也有。离开的落点原因是 `layout`，接受其中一条就是接受整个落点，生效清单里也去掉它。撤销这条记录时，落点连同内容一起放回。
  - 新布局里从没写过的落点不在 `held` 里，列在 `apply.not_started`（§12.31）。它不用逐条决定：直接 `local.plan`、`local.apply`，一次确认整个落点（§12.20）。
  - 以前就有、内容随布局变了的落点，用 `sync.decide` 决定，这时 `local.plan` 返回 `blocked`。
  - `apply.error`：布局已经换好，只是还没算出要撤什么。页面写「已切换，要移除的内容还没算出来」，不要报成切换失败；下次 `sync.run` 会列出来。
- 新旧布局里编号不同、目录相同的落点算接手：原地改写，不会先删再装。`sync.decide` 把两边放在一次确认里；直接对新落点 `local.apply` 也可以，`manual_steps` 写明接手了谁。新布局不要的部分一并移除。
- **两个布局里都有的落点算同一个**：编号、agent、配置目录的真实路径、profile、人格和装法都一样，只是由另一个布局列出来，就接着原来的往下走。换布局时确认过一次，之后来的纯文字照常自动写，别的照常分级；已退回、没开始的状态也跟着它走。以前的生效清单里记着布局编号，升级后照样认得出，不会重问，也不会变成没开始。
- 密钥放行仍然只对放行时的那个布局有效。`layout.select` 的确认框先写明有几处要重新放行；换完以后 `secret.list` 对这些连接写 `lapsed`。在重新放行之前，agent 文件里已经写好的密钥不动，后台不会拿走。接着又换回来，以前给原来那个布局放行、之后没有失效的会重新算数，确认框也写明：「以前给布局「default」放行过的 6 处密钥会重新算数，不用再放行：gate、press」。换过去以后在那边又放行过一次的，原来那些就不再算了。
- 密钥发布了新值，用到它的连接也要重新放行；同一条连接的几个密钥里换了一个，整条都要。别的密钥的放行不受影响。`secret.publish` 的确认框写明有几处、是哪些连接和落点，例如「发布以后有 3 处密钥要重新放行：press（claude-code、codex、hermes）。在那之前，agent 用的还是文件里现在的值」；没有放行过的，或者现在说不准的（`secret.list` 里是 `unknown`），不写这一行。说的和发布以后真正失效的用同一个判断（`grants::released_when`）。推上去了却没收到回音、下一轮才核对出来的，失效的也是这几处。
- 放行绑着这台电脑信任的设备名单，名单一换，所有放行都要重来。`device.approve`、`device.revoke`、`recovery.create`、`device.confirm_recipient` 的确认框同样多一行：「做完以后有 6 处密钥要重新放行：gate（…）、press（…）。在那之前，agent 用的还是文件里现在的值」。
- 还有连接要用的密钥移除不了。`secret.forget` 在问人之前就返回 `blocked`，消息写明是哪些连接，`details.connections` 是它们的 ID；先从连接里去掉它，或者删掉连接，再移除。
- 同一个编号换了目录（换布局，或改了本机的目录映射）：条目内容没变也会整个落点进 `sync.held`，原因是 `layout`，效果里有一条 `layout_change`。接受后新目录写入、旧目录撤除，是一次确认；撤销时回到旧目录。
- 旧目录直接改名成新目录的（包括只改大小写、原处留一个指过去的软链）：新目录里有 Continuo 以前写的内容，但这台电脑没有在那里写过的记录，不自动当成同一个目录，按 §12.40 当成 agent 自己的内容。这些条目在 `sync.held` 里等着，原因里有 `own`，文件不动。两条路：
  - 用新名字：逐条接受（或 `local.apply`），先备份、再换成知识库那份。放行过的密钥这时会从文件里拿掉，要重新放行一次。旧名字的记录留在 `local.status.left`，用 `local.reclaim` 的 `unmanage` 去掉。只改了大小写、按旧写法找到的还是同一个文件时，接受以后旧写法不再列出来，也不能按旧写法移除（`local.reclaim` 返回 `not_found`）：那就是现在在用的内容。
  - 用回原来的名字：把目录和布局都改回去，没有东西要重写；放行过的密钥还在文件里，要重新放行一次。原处留着软链的先删掉它，只改大小写和留软链的回去时还会再问一次。
  - 旧名字那里又有了一个目录（例如 agent 自己重新生成的），里面没有 Continuo 写的内容：接受时返回 `external_change`，`message` 写明原来的目录、新的目录和改回去的办法（先把现在的旧目录挪开），`details` 另有 `old_home`、`new_home`；内容真是人删掉的，照手改处理。
- 新布局里占着同一个目录的落点还没准备好时，`sync.decide` 返回 `blocked`，`details` 有 `target`、`waits_for`、`next`，文件不动。
- 整批退回时，如果文件里有现在已经加密的条目，确认框多一行，列出每个文件会恢复成接管前的明文和当时的权限，例如 `~/.claude/CLAUDE.md（0644）`。
- 接管过的落点可以离开布局，接管的备份和批次不受影响。之后 `local.takeover_revert` 仍然恢复成接管前的字节，不用先撤销。
- 离开之前手改过的，`sync.decide` 返回 `external_change`，`details.next` 指向 `local.reclaim`。落点虽然不在布局里，`restore` 仍然可用：恢复成批准过的样子，再接受移除。要移除的内容人已经自己删掉了的，不算手改，直接接受；整个文件都不在的不算删掉，要等文件回来（§12.17）。
- 技能和按需文字有自己的目录或链接，它单独不在时算人已经删掉，一接受就完成。人也可能只是暂时挪走，所以移除的确认框逐个写明：「Claude Code 的技能「fold」现在不在（~/.claude-trip/skills/fold）。哪天放回来，它还在那里，Continuo 不再管，要你自己删」。落点移出布局时也写；那时装着它的 `skills` 或 agent 的整个目录不在的，记录还留着，最后一句是「「本机应用」页会列出来，在那里拿掉」。别的落点还在用同一处的不写。

**离开以后留下的内容**（`drift::left`、`service::leaving`）

落点离开布局，或者换了目录，有些内容撤不掉（陌生文件、手改、要手工删的键）。生效清单的 `left` 记下它离开的是哪个目录，每次 `sync.run`、`local.status`、`local.apply` 都重新判断那里还记着的每一处：

| 现在的情况 | 怎么处理 |
|---|---|
| 内容确实不在了（人删掉了键、文件或整个目录） | 下一次同步或写入清掉记录，不问。文件不动 |
| 和 Continuo 写的一样，没有别的东西挡着 | 列成可以移除，等人用 `local.apply` 确认。同步不会自动删 |
| 手改过 | 留着。`local.reclaim` 的 `restore` 移除，`unmanage` 留给自己管 |
| 技能目录里还有陌生或手改的文件、要手工删的键 | 留着，说明差什么 |
| 现在看不到（见下表） | 留着，记录也留着，等看得到了再判断 |
| agent 不在、版本不认识或没答上来 | 留着，记录也留着 |
| 现在有别的落点在用 | 不算留下的，由那个落点管 |
| 整批退回时没动、记录还留着的（§12.34） | 落点还在布局里也列出来，`target` 就是它。`removable` 是 `false`，`manual_steps` 说怎么办：自己删掉，下一次同步去掉记录；或者重新应用、重新接管，同样的内容直接认领。落点移出布局以后，照上面几行处理 |

「不在了」要能列出它所在的目录、确认里面没有它。Continuo 自己建的目录（技能目录和它的子目录）连同内容一起没了也算；装着它们的 `skills`、agent 自己的目录不在，就不算。

**现在看不到**：看不到不等于不在，记录都留着，文件和链接都不动。`regions` 里是 `blocked`，`manual_steps` 写明是哪个路径、为什么、怎么办。

| 情况 | 能做什么 |
|---|---|
| 它自己，或路径上任何一级，被换成了软链 | 不顺着链接看，那边有没有同名文件都一样。把链接移走、原来的放回来；或者 `unmanage` |
| `skills` 或 agent 的整个目录不在 | 放回来以后照常判断；或者 `unmanage`。落点还在布局里时，它整个停着（§12.37） |
| 配置文件是空的，或 `mcp_servers` 是空值（写成 `{}` 的不算，那是删干净了） | 内容回来以后照常判断；或者 `unmanage` |
| 没有权限读，或内容读不懂 | 先让它能读。这时没有可用的动作 |

`local.reclaim` 的 `unmanage` 在这里只去掉记录。`path` 可以是 `regions` 里的一处，也可以是那个链接、不在的目录或空文件，后者把它挡住的几处一起去掉。这也是「不要了、也不会再放回来」的出路。确认摘要写明那里可能还留着什么，逐条列出：指令、哪个技能、哪条连接；放行过密钥的，写明是给哪条连接的哪个密钥，去掉记录不会清掉它，要彻底作废得换一个新密钥。以后那个文件又看得到、密钥还在里面，`secret.list` 和 `manual_steps` 会再提醒，照样能收回。agent 不在时也能用。落点以后换回来，不再写这些地方，回滚那张回执才恢复；回滚只写 `receipt`，不带 `target`，因为记录去掉以后那张回执不再属于哪个落点，返回的 `next` 写明。重新接管不一定走得通，所以 `next` 不提：去掉的里面有指令时，那一段还在文件里、这台电脑却没有记录，接管会停在预览（`planner_conflict`）；只有技能和连接时可以。去掉的里面有放行过密钥的连接时，不能直接回滚（`blocked`，§12.32）：等文件又看得到，先用 `secret.revoke` 收回那条放行，再回滚，最后重新放行。确认摘要里先说这一点，返回的 `next` 写明 `target` 和 `entry` 填什么。返回里 `commit` 是 `null`，`local.reclaim_preview` 的 `native`、`source` 是空的。

一处判断不了只影响这一处：同步照常进行，别的 agent 照样收到新内容，布局也照样能换。

**留下的链接还指着知识库的检出**　检出一前进，那里读到的内容就跟着变，而那里已经没有落点在管。所以：

- 链接还是 Continuo 当时写的那样、同步的那一轮又没有落点在写它（离开以后留下的、退回后没恢复的、选过「不再管理」的），检出前进之前先把它改指 `out/held` 里的一份副本。副本就是它现在读到的内容，以后不变，`steps` 里写一行。副本放在 Continuo 自己的目录里，只有本人能读（目录和可执行文件 0700，其他文件 0600），检出里原来是 0644 的也一样；同一台电脑上别的用户从那个链接读不到了。副本在链接还指着它的时候不清理。
- 改不了的才留住检出：链接被人改过、要经过人自己建的链接才到得了（Continuo 不顺着链接写）、那里的 agent 现在判断不了。它所在的目录变成了一个文件，或者没有权限读，`next` 说的是那个目录怎么处理，不叫人删链接。这时没有条目在等决定，`local.status.held_back.links` 和各个 `blocked` 的 `details.links` 逐个列出 `path`、`reason`、`next`（中文，可以直接显示），报错正文也写明；`local.plan` 的 `manual_steps` 按实际原因写：有改动要决定的、选过「不要」的、agent 停着的、位置要处理的、链接挡着的，各一句，没有的不写。照 `next` 做完再同步一次就恢复。`links` 只在有的时候才出现，`layout.list` 的 `held_back` 也带。`local.status.held_back.next` 是中文，按实际情况写；没有别的挡着时，只说照 `links` 做。
- 指进检出的按磁盘上的真实位置认：相对路径、`/var` 和 `/private/var`、大小写不同、中间又经过人自己的链接，都算。中间经过的是另一条在归属记录里的链接时，看那一条。
- 要经过人自己建的链接才到得了的，不看有没有别的落点正在用同一份技能，也不看这条链接的落点自己开没开：没有哪次写入能改到它，检出一前进它就读到新内容。检出停着时，别的落点照常更新，改读 `out/held` 里的新版本。
- 技能目录变成链接以后，只停那一处，路径写在 `links` 里；别的 agent 照常同步，`local.status` 也照常能用。

```json
{"held_back": {"items": [], "next": "…",
  "links": [{"path": "/…/.claude-personal/skills/crane",
             "reason": "~/.claude-personal/skills 现在是一个链接，Continuo 不顺着它改里面的东西",
             "next": "把 ~/.claude-personal/skills 移走、原来的目录放回来，或者删掉 ~/.claude-personal/skills/crane"}]}}
```

- 参数没有变：`local.plan`、`local.apply` 的 `target` 写已离开的落点编号，就是移除它留下的内容，不写入任何东西。预览里 `files` 是要移除的，`manual_steps`、`kept_packages` 说明还留着什么。没有东西能移除时写入 0 处。`local.rollback` 放回来以后，它仍然算离开以后留下的。
- 落点还在布局里、只是换了目录时，旧目录留下的内容随它自己的下一次 `local.apply` 移除，同样要确认。旧目录这时看不到的，移除不了，记录留着：以后不管是谁写新目录、写几次（`local.apply`、接受、撤销，同步自动写的文字也一样），`left` 都一直列着它，放回来以后再移除，或者 `unmanage`。写入只放手它自己这一次又写了同一处的记录。
- 换回原来的布局（或目录）时直接接上：没动过的认回来，人删掉的重新写，不用先同步一次。手改过的要先用 `local.reclaim` 决定，返回的 `details.next` 会写明。
- 记录已经清掉、东西后来又放回来的：和当时批准过的逐字节一样，就直接认回来，不重写，也不返回 `blocked`。技能按整个目录算，有一个文件不一样就都不认，照旧由人决定。以前选过 `unmanage` 的不认。
- 落点已经不在布局里、移除还在等决定时，`local.plan`、`local.apply` 返回 `blocked`，`details.items` 是在等的条目；以前返回 `not_found`。

`local.status` 新增顶层数组 `left`，没有就是 `[]`。`targets` 只列当前布局的落点，同一处不会两边都出现：

```json
[{"target": "hermes", "agent": "hermes", "home": "/…/.hermes", "state": "left", "waiting": [],
  "removable": false, "regions": [ … ], "kept_packages": [ … ],
  "manual_steps": ["…整个留下，技能 fold 还在：…"]}]
```

| 字段 | 意思 |
|---|---|
| `state` | `left`：已经离开，只剩留下的内容。`waiting`：布局里没有它了，但移除还在等决定，内容都还在用 |
| `waiting` | `state` 是 `waiting` 时，在 `sync.held` 里等决定的条目；否则是 `[]` |
| `home` | 内容留在哪个目录。同一个编号可能有几行，每个目录一行 |
| `removable` | 现在就有内容可以用 `local.apply` 移除 |
| `regions`、`kept_packages` | 和 `targets[]` 里的一样。已经不在的不列；现在判断不了的是 `blocked`，能放弃的 `actions` 是 `["unmanage"]`，否则是空的 |
| `manual_steps` | 还差什么、怎么处理，都是中文，可以直接显示 |
| `stopped` | 只在 `state` 是 `waiting`、agent 的版本又有问题时有，和 `targets[].stopped` 一样。这时等的是版本，不是决定（§12.27） |
| `error` | 只在 agent 现在判断不了时有，形状和 `unavailable[].error` 一样，`message` 是中文 |

`sync.run`、`library.*`、`layout.select` 返回的 `apply` 也多一个数组 `left`，每行只有 `target`、`home`、`removable`，用来提示「还有东西留着」。

`local.status` 只判断不写，已经不在的内容它不再列出，记录由下一次同步或写入清掉。

`layout.preview_switch` 的 `retire[].fate`：

| 值 | 意思 |
|---|---|
| `release` | 接受以后会移除。以前的意思是「不再管理，文件留下」，页面文案要改 |
| `drop_reader` | 还有别的落点在用，留下 |
| `keep`（新增） | 不会移除：被手改过、要手工删、技能目录里有陌生或手改的文件，或者现在判断不了 |

`release` 列出的路径和键，与接受以后真正移除的逐项一致，用例直接比对。按需文字的外层目录（`skills/<编号>`）随它一起移除，不另列一行。

**按需文字的外层目录**　它只为里面那一个 `SKILL.md` 建，没有单独的记录。撤掉这个文件时，里面没有别的东西（访达留下的 `.DS_Store` 不算）就一起移除，回滚时一起放回；有别人的文件就留着，那些文件不动。人先建好同名的空目录、Continuo 再写进去的，分不出来，也会一起移除。

**已知限制**

- 撤掉的内容还会在写入器的备份里留一段时间，加密条目的明文最多 30 天，没退回过的接管批次例外（§12.46）。备份仅本人可读。
- 这个版本之前已经留在 agent 里的内容，账本里没有对应的落点，不会补撤，`local.status` 的 `left` 也不列。
- agent 版本从未知恢复后，第一轮同步更新落点，第二轮才判断撤除。

**用例**：`v2_c4_wiring` 的 `retire`（三个入口乘三家 agent；手改、共用、判断不了；整个留下的技能目录；要手工删的写法；离开、改编号、换目录、停用；离开时 agent 不在；切换后直接写新落点、决定离开的落点；切换成功但没算出来；写到一半失败；接管后离开再退回）和 `retire::left`（离开以后留下的内容：人删掉、移走、手改、换回来、换成软链、看不到、读不到、又放回来、换目录、共用），加密条目在 `v2_sealed`。

### 12.22 确认内容：中文正文和「详情」

确认的绑定（方法、范围、旧内容摘要、目标版本、操作摘要）和档位都没有变，变的只是给人看的文字。核心一次算出全部文字，终端、App 原生对话框、网页弹窗只负责显示，不再各写一套。

**`needs_local_confirmation` 的 `details`**（`ConfirmationRequest::fields()`，每个操作、每道确认都一样，包括 `repo.join` 第二道）

```json
{
  "method": "library.write",
  "title": "保存条目",
  "binding": "3f9a1c2e…",
  "code": "3F9A-1C2E",
  "assurance": "owner",
  "summary": ["保存 MCP 连接「press」", "受影响的落点：claude-code"],
  "details": ["…长校验码、提交号、完整设置、被截短的长行…"],
  "effects": [{"kind": "mcp_connection", "entry": "press", "path": "~/.claude.json", "detail": "新增 MCP 连接「press」"}],
  "overview": null
}
```

| 字段 | 内容 |
|---|---|
| `title` | 操作的中文名，来自 `contract::catalog::title`，和 `apps/desktop/src/operations.ts` 用词一致（单测核对） |
| `summary` | 要做什么、影响谁、来自哪里。不放长校验码；主目录下的路径写成 `~/…` |
| `details` | 需要核对时才看的：摘要、提交号、指纹、收件人公钥、连接改动前后的完整设置，和正文里被截短的行的全文。路径写全 |
| `effects` | 和以前一样按真实效果列出，`detail` 改成中文。总是完整的 |
| `overview` | 正文放不下时先显示的那一部分，放得下是 `null`，见下面「太长时」 |

- **正文的样子**（`ConfirmationRequest::text()`）：先是 `summary`，空一行，再是「影响：」，每个效果一行 `· 种类：说明（条目，路径）`；说明里已经写过的条目和路径不重复。绑定摘要在详情的最后一行。
- **三个出口**：
  - 终端先打「详情」，再打正文、确认码和问题，问题总在最后。机主档不问 `y`。
  - App 的 `NSAlert` 正文是 `summary` 和「影响」，「详情」在下面一个可以滚动、可以选中复制的只读框里。
  - 网页弹窗把「详情」折叠起来，点开能看全。
  - 系统验证框：`确认「<title>」（确认码 …）：<summary 第一行>；需要机主验证：<高风险种类计数>`。
- **不丢关键信息**：
  - 超过 400 个字符的行在正文里截短，末尾写「（太长，全文见详情）」，全文在详情里，一行太长就分成几行，最多 256 行。
  - 连接变了（保存、同步决定、接管）时，每一项设置逐条写「原来 → 现在」；命令、地址和带密钥的设置就算没变也写出来，因为密钥会交给新的命令或地址。改动前后的完整设置在详情里。
  - 放行密钥（`secret.grant`）时，写明去向（程序、参数、工作目录或地址）、放在哪里，和这个连接其余的每一项设置；完整设置在详情里。
  - 接受远端改动、接管、退回、导入，都按条目和落点说清会改哪些东西。
- **太长时**（审查 N4，`contract::overview`）：`summary` 加效果超过 24 行（按对话框宽度折行后算）时，正文只放一部分，任何一处没放全都写明：
  - 效果先写总数和每一类各多少，例如「共 903 项：可执行内容 3、MCP 连接 300、删除、布局 299」，要机主验证的类别在前。
  - 再列具体的：要机主验证的排在前面，每一类先出一条，再出第二条。最后写「还有 890 项（其中高风险 590 项），全部见「详情」」。
  - `summary` 列前几行，后面写「还有 N 行，全部见「详情」」。这时每行最多 120 个字符。
  - 「详情」开头就是全部要做的事和全部影响，一条不少。终端先打详情再打正文，所以概览、确认码和问题总在屏幕最后。
  - 字段是 `overview: {summary, summary_more, totals, effects: [{kind, text}], effects_more}`，没有就是 `null`。界面照样显示，不自己截。
- **看不见的字符**（审查 N1）：`display_safe` 现在转义全部 `Cf`、`Zl`、`Zp` 类字符，加上不显示的变体选择符、盲文空格、对象替换符、韩文和高棉文填充符等。看得见的空格（不换行空格、全角空格）保留。
- **权限放宽**（审查 N2）：放宽之后其他人（others）能读或能写，也报 `secret_destination`，要机主验证；只放宽给组、而且原来就不是只有属主能读的，仍是 `visibility_expansion`。

写新操作时：`Prepared` 有 `summary` 和 `details` 两个字段，人要看懂的放 `summary`，只为核对的放 `details`；计划里影响结果的内容照旧要进绑定，不要只写在文字里。

### 12.23 在 App 里输入密钥和恢复口令，等人输入时不占锁

**谁会用到**：`secret.set`（密钥的值）、`recovery.create`（第一台电脑上重输一遍新口令；新电脑加入时输入原来的口令）。参数和返回都没有变，值仍然不是参数：`secret.set {id}`、`recovery.create {}`。

**顺序**

1. 预览、本机确认、macOS 验证，和以前一样；绑定和档位不变，输入的内容不进确认。
2. **输入阶段**（新增，`Handler::Typed` 的 `ask`）：先短暂拿一次锁（`recovery.create` 要联网，连轮次锁一起拿，同步正在进行就先等它），核对计划还成立；`recovery.create` 这时会取回一次远端，确认能推送才往下走，免得让人抄下一个用不上的口令。然后放开锁，再请人输入。这期间页面的读操作、同步都不受影响。
3. 拿锁，重新核对计划，再提交。计划变了返回 `plan_changed`，`details.typed = "discarded"`：输入的内容立即清掉，什么都不写。

新口令在输入一致时就用来包好恢复私钥，已有的口令当场用来解开恢复私钥，所以口令本身不会带进提交阶段。

**App 的输入窗口**（`apps/desktop/src-tauri/src/dialog.rs`）：Rust 在主线程弹原生窗口，用 macOS 的安全输入框（显示圆点）。新口令只在这个窗口里显示一次，可以选中复制到密码管理器；两次不一致、没有输入、中间有换行时说明原因再问一次。值直接从原生控件交给核心，不经过 webview，不出现在命令的参数、返回、错误和日志里。

**页面怎么做**：照常 `run("secret.set", { id })`、`run("recovery.create")`，不要自己放输入框。公共的确认弹窗已经写明「确认之后会再弹出一个小窗口」。

| 结果 | 意思 |
|---|---|
| `done` | 已保存，返回和以前一样 |
| `cancelled` | 关掉了确认、系统验证或输入窗口，什么都没有改。关掉输入窗口时错误是 `confirmation_declined`，`details.reason = "input_cancelled"` |
| `stale` | 输入时内容变了，已经提示「刚才输入的没有保存」 |
| `failed`，`blocked` | 恢复口令不对、设备还没被批准等，什么都没有改 |
| `failed`，`push_rejected` | `recovery.create` 时私有仓上有新内容，先同步。建库后还没同步过也是这个 |

- 浏览器、MCP、后台、批处理照旧只得到 `needs_local_confirmation`，没有输入通道。
- 终端照旧关掉回显输入，提示改成中文。
- 限制：系统控件和粘贴板里留下的副本不归 Continuo 管；Continuo 自己的内存副本用完清零。

**用例**：`v2_c2::typing_holds_no_lock_and_is_discarded_when_the_plan_changed`（输入时锁是空的，期间别的写入照常完成，计划变了就丢弃；取消和宿主错误分开，宿主的错误文字不外传）、`v2_c2` 原有的并发推送和中断用例、Tauri `what_is_typed_in_the_app_reaches_neither_the_webview_nor_a_file`、`confirm.test.tsx`。

### 12.24 批量导入：归组建议、布局绑定、去向（`m1-import-layout`）

目标：导入后不用手改文件，挑好的内容就能装到该去的 agent。实现在 `V/import/batch/suggest.rs`、`V/layout/single/bind.rs`、`V/service/batch_ops.rs`；端到端用例在 `tests/v2_import_layout.rs`。

**连接里每一项怎么存**　首次导入和再导入都看 `import.batch_preview` 返回的 `items[].secrets[]`。每项用 `key` 标识，`field` 只说位置，`options` 列出可选去向。认不出是不是密钥的有 `uncertain: true` 和 `notice`。按 `choices[条目.key].secrets[字段.key]` 传选择，值留在宿主里。选中的连接要逐项选完才可提交，修改选择后重新预览，带同一份选择和预览摘要调用 `import.batch_commit`。

| 去向 | 写进知识库的内容 |
| --- | --- |
| `encrypted` 加密同步 | 连接里写 `${secret:名字}`，密钥值加密后同步。导入后还要在本机确认放行，确认框列出放到哪条连接的哪个位置。 |
| `plain` 照旧明文 | 确认这项不含密钥后把设置直接写进库。只有认不出来且允许明文的项能选，确认时再列出会明文进库的位置。 |
| `local_only` 只留本机 | 连接里写密钥引用，清单记名字，值只留在这台电脑上。和加密同步一样，需要私有仓（§12.20）。 |
| `discard` 丢弃 | 导入的连接去掉这一项，值不入库，需要时自己重填。 |

整条的「全部选加密」和整批的「认不出来的字段全部选加密」把范围内所有能加密的认不出来的项改选为加密，跳过不支持加密的位置。整条的「这一条剩下的都不是密钥」只给这条还没选、且允许明文的项选明文，保留已有选择。没有整批选明文。接口另支持单条 `encrypt_all_secrets: true`，给所有未指定去向的项默认选加密，逐项选择优先，仍须符合每项的 `options`。

**哪些要问**

- 请求头、环境变量、有名称的查询参数，认出密钥就只给加密、只留本机或丢弃。常见的普通设置（如 `User-Agent`、`LANG`、`version`）在值也无异常时免问。其余让人选，包括 `MCP_AUTH_ENABLED=true` 这样名字像密钥、值却是开关、短数字或 `none` 的项。
- Codex 的 `bearer_token_env_var`、`env_vars` 和 `env_http_headers` 的值只填变量名。导入时免问的名字以大写英文字母开头，只含大写英文字母、数字和下划线。没有下划线时最长 20 位，含数字则最长 11 位（如 `S3`、`PROXY2`）。另接受 `http_proxy`、`https_proxy`、`no_proxy`、`all_proxy`、`ftp_proxy`。其余名字、命中密钥检查的值以及重复认证配置只挡这条连接，提示写位置，不显示原值。比如 `PAPER_TOKEN` 入库写成 `Authorization = "Bearer ${env:PAPER_TOKEN}"`，写回 Codex 仍是 `bearer_token_env_var = "PAPER_TOKEN"`。
- Claude Code、Hermes 的 `${变量名}` 和库里的 `${env:变量名}` 不限大写，支持小写、改名引用。原生的默认值和拼接内容沿用原有核对流程。引用里命中密钥格式的只挡这条连接。变量名达到 16 位、没有下划线，且同时含小写字母和数字时，导入和收回会提示可能误填了值，不显示原值。同名环境变量转发不受这条长度规则限制。Codex 只能同名转发，`DIR = "${HOME}"` 在 Claude Code 和 Hermes 原样写回，在 Codex 会写成字面值 `${env:HOME}`。导入限制不影响核对库里已有的引用。
- 预览会逐条核对知识库格式。例如请求头 `Authorization` 可写成单独的变量引用或带 `Bearer ` 前缀的引用。该请求头带 `Basic `、`Token ` 前缀的引用无法入库，预览会说明原因，同批其他连接仍可选。
- 启动命令夹着空格、工作目录 `cwd` 和逐个参数都要核对。完整的 `-y`、`--yes`、`--quiet`、`--verbose`、`--help`、`--version`、`--stdio` 免问，后一个参数单独判断。连写的选项只说「第 N 个参数」。网址路径跳过空段、`mcp`、`sse`、`api`、`v1`，其余按段问。没有等号、等号后为空或只剩等号的查询项只说「网址第 N 个查询参数」。这些位置不能放密钥引用，认不出来的只可确认明文。
- `command`、`args`、`env`、`cwd` 里本人主目录下的路径，预览说明换法，入库写成 `${home}/…`，应用时按这台电脑的主目录展开。整个值是单条简单路径才可免问，带空格、拼接选项或夹了别的值仍要问。收回手改（`local.reclaim`）也按这条规则判断。遇到需要人选择的项，先在本机点「不再管理这一处」，再去导入页换个名字导入。

**只挡这一条**　预览把有问题的连接标为 `selectable: false`，`warnings` 写明连接、位置和处理办法，其他连接仍能勾选导入。包括命令、参数、工作目录、网址路径或无名查询项里认出的密钥，网址里的用户名密码或片段，无效的 Bearer 变量名或同一连接同时设置 Bearer 变量和 `Authorization` 请求头，不能同步的绝对路径（如别人的主目录、请求头里的本机路径），以及原值里会被误展开的字面 `${home}`、`${var:…}`、`${secret:…}`、`${env:…}`、`${skill_dir:…}`。可把密钥移到环境变量或请求头，改好路径或引用后再导入。提交时仍校验选择，同一连接里受保护的值不能同时明文进库。

**来源属于哪个人格**　`sources[]` 的 `persona` 可以不传，按这个顺序定：

1. 调用者传的 `persona`；传公共集的 ID（一般是 `common`）就是明确不属于任何人格。
2. 本机布局已给这个根绑定的组合（含 `set_override`）。布局里已经有这个根、但没写组合的，就是没有人格，不再按 profile 的名字猜。
3. 原生 profile 的名字。

`import.batch_preview` 返回 `sources`，和传入的顺序一致：

```json
{"agent": "codex", "root": "~/.codex", "native_profile": "work",
 "persona": "work", "from": "profile", "shared": false, "bound": false}
```

`from` 是 `chosen`、`layout`、`profile` 或 `none`。`shared: true` 表示这家的每个 profile 都读这个根（Codex 默认根），不能归给一个人格，界面不要给它选人格。`bound` 说布局里有没有接上这个根；没有人格的 profile，共用根接上了就算接上。

读不了的根不在 `sources` 里，单独列在 `refused`；共用技能目录的根多带 `shares_skills`、`skills_of`。两样都见 §12.34。

**归组建议**　每条可选内容带 `suggestion`，只是建议，`choices` 说了算：

```json
{"set": "common", "only": ["hermes"], "basis": "one_agent", "reason": "只在 hermes 出现"}
```

| `basis` | 依据 | `set` | `only` |
|---|---|---|---|
| `shared` | 多家 agent 里内容相同 | 公共集 | 空 |
| `persona` | 每处来源都属于同一个人格 | 该人格 | 文字为空；只在一家出现的技能和 MCP 是那一家 |
| `one_agent` | 只在一家出现，看不出人格 | 公共集 | 那一家 |

- 共享位置（清单里 `scope = "shared"`）的内容不算哪个人格的。
- `column` 跟着建议走；有动态命令、疑似密钥、加载方式不一致的仍是 `attention`。
- 两家给自己的说明起了同一个 ID 时，文字自动改成 `<id>-<人格或 agent>`；多家共有的说明叫 `shared-instructions` 或 `<人格>-instructions`。技能和 MCP 的名字是 agent 认的，重名仍要人改。

**`choices[<key>]`** 多一个可选字段 `only: [agent ID]`，不传或空数组就是都给。落进组合文件的 `only`（format-v1 第 3 节）。选得比建议更宽（更多 agent 或别的人格）时，效果里有 `visibility_expansion`。

**布局随归组生成**　勾选的每个根，在同一次提交里绑到它的人格：

- Claude Code 和 Hermes 写 `set`（有 profile 的另写 `native_profile`）；Codex 同一个根只写一条，人格放进 `native_profiles`。
- 新落点的 ID 是 `<agent>-<人格>`，没有人格就用 agent 名，重名再编号。绑定用到、库里还没有的组合会一起建出来（空的）。
- 比较根时先展开本机变量，`${var:desk}/.codex` 和 `~/work/.codex` 是同一个根就不会重复加。
- 已有布局只补缺的人格，记在 `layout.filled`；其他字、注释和顺序不动。补上人格的旧落点，下次应用照旧按布局变化在本机确认。
- 和已有绑定不同就不写，列在 `layout.conflicts`，这时 `import.batch_commit` 返回 `blocked`，`details.conflicts` 相同，不弹确认：

```json
{"kind": "other_set", "target": "claude-code-personal", "agent": "claude-code", "home": "~/.claude-personal",
 "native_profile": null, "bound": "personal", "wanted": "work"}
```

`kind: "shared_root"` 是想把 Codex 默认根归给一个人格。出路是改来源的 `persona`，或到知识库改布局。

`layout.landings` 是导入后本机的全部落点：`[{id, agent, native_profile, persona, status}]`，还没选内容时也有。

**每条内容去哪里**　`reach` 每个已选条目一行：

```json
{"key": "7c1e…", "id": "press", "set": "common", "only": ["hermes"], "targets": ["hermes"]}
```

- `targets` 是空的，就是选了却在这台电脑上哪儿都装不到，只存进知识库；界面要标出来。本机停用或缺变量的落点不算去处。
- 有 `only` 又有去处的，写「只给 X」，不算装不到。
- 确认摘要里逐条写同样的话。

**再导入一批**　知识库用起来以后，这台电脑上新装的技能、新接的 agent 走同一对操作。库里的内容、分组和 `only` 都不动，布局只加缺的落点。实现在 `V/import/batch/held.rs`。

已经在库里的按内容认，不看名字，列在 `existing`，不出现在 `items`：

```json
{"kind": "skill", "id": "fold", "found_as": "fold", "sources": ["…"],
 "compared": "same", "sets": [{"set": "common", "only": ["claude-code"]}]}
```

- `found_as` 和 `id` 不同，是上次导入时改过名。
- `compared`：`same`；`except_secrets` 是连接的设置一样，密钥没有比（上次不带密钥导入的也认得出）；`name_only` 是链接到第三方技能、库里有它的快照，只比了名字。
- Continuo 自己装到 agent 里的技能链接在 `skipped`，原因 `managed`。

名字被别的内容占用的，留在 `items` 里（`attention`，默认不勾），要换名字才能导入，不能覆盖。`differences[<key>]` 给两边的内容：

```json
{"path": "SKILL.md", "library": "…", "found": "…", "omitted": null}
```

- `path` 对文字是空串，对技能是文件，对连接是设置名。一边是 `null` 就是那边没有。
- `omitted` 有值时不给内容：`encrypted`、`third_party`、`deleted`、`secret`、`binary`、`large`（超过 256 KB）、`permission`、`setting`。连接只列哪几项设置不同，从不给值。
- 只给本机的人看；MCP 和后台拿到的是空对象，`digest` 不受影响。

**只接新的 agent**　没有选内容时，预览和提交都传 `connect: true`，这一批只在布局里加落点，确认摘要写「不导入内容，只在…的布局里接上新的 agent 配置」。没有新落点就是 `invalid_params`。不传 `connect`、`choices` 又是空的，和以前一样不算一批。

**接着怎么写进 agent**　新收进来的，原文还在 agent 自己的文件夹里，应用不会盖掉它（技能目录会让这个 agent 的 `local.plan` 整个 `blocked`）。两条路：

- 再接管一次：`local.takeover_preview`、`local.takeover` 在已经接管的电脑上照样能用，每次是单独一批，各有备份。退回时先退最近一次，上一次随即重新成为生效的那一批，可以接着退。
- 自己移走原文，再到「本机应用」里写入。

界面：知识库页头「再导入」、同步页「再导入一次」都进 `import_more`（`ImportMore.tsx`）；第一次用的向导（`import`）不变。本机应用页在接管过的电脑上有「再接管一次」。`local.takeover_preview` 的 `resources`、`links` 也列出已经一致的，界面只显示有变化的；一项变化都没有就说「没有要换的」，不给按钮。

**顺带改的**　导入登记新落点时，仓库只导出一次、落点只解析一次（`approve_roots`）。逐个落点应用时保留共用文件的其他读者，见 §12.19。

### 12.25 第三方技能：指认来源、存快照、更新（`m1-import-layout`）

目标：从别处链接来的技能，来源和快照都进知识库。实现在 `V/service/vendor_ops.rs`、`V/import/batch/{discover,external}.rs`、`V/vendor/{mod,fetch}.rs`；用例在 `tests/v2_vendor_ops.rs`。

**先发现，不读**　agent 技能目录里指到目录外面的链接，`import.batch_preview` 只读链接文字，不看那边有什么：

```json
{"id": "fold", "kind": "skill", "column": {"column": "local"}, "selectable": false,
 "external": {"path": "/…/.skills-vendor/kit/fold", "manifest": "/…/skills.external.json"}}
```

`manifest` 只是按 my-skills 的摆放位置猜的，没有确认它存在；路径里没有 `.skills-vendor` 时是 `null`。

**由人指认**　`import.batch_preview` 和 `import.batch_commit` 多一个 `vendors`，两次要传一样的：

```json
"vendors": [{"id": "fold", "sources": [{"agent": "claude-code", "path": "~/hub/.skills-vendor/kit/fold"}],
             "manifest": "~/hub/skills.external.json", "repo": "https://…", "license": "MIT",
             "branch": "next"}]
```

- 路径必须是这台电脑前的人给的。MCP 和后台调用带非空的 `vendors`，只得到 `needs_local_confirmation`，什么都不读。界面要等人点了「读取来源」才传 `external.path`。
- `sources` 不能有重复项：一个 agent 的几份配置链到同一处，只传一次。
- `manifest`、`repo`、`license` 可以不传。来源地址按这个顺序定：检出的 `remote.origin.url`、人填的 `repo`、清单里的 `repo`。检出和人填的对不上就停下；检出和清单对不上，按检出的存并提醒。许可没人说就是 `UNKNOWN`。
- `branch` 可以不传，是以后看新版本时跟哪个分支，确认后记进锁。只记人填的；检出当时在哪个分支、清单里写了什么，都不会自己记进去。
- 只认普通检出（`.git` 是目录）。worktree 和子模块的历史在别处，按「不在检出里」处理。

返回里 `vendors` 和传入的顺序一致，哪一项有问题只影响那一项：

```json
{"id": "fold", "sources": [{"agent": "claude-code", "path": "/…/fold", "variant": "default"}],
 "variants": [{"variant": "default", "checkout": "/…/kit", "subdir": "fold", "commit": "09fd…", "binaries": []}],
 "repo": "https://…", "repo_from": "checkout", "license": "MIT", "branch": "next", "listed_branch": "main",
 "missing": [], "problem": null, "warnings": []}
```

| 字段 | 值 | 页面怎么办 |
|---|---|---|
| `missing` | `checkout`：文件夹不在 git 检出里 | 让人填克隆下来的文件夹 |
| | `repo`：检出、清单里都没有能用的地址 | 让人填 `repo` 或 `manifest` |
| `problem` | 中文说明：有没提交的改动、内容像密钥、来源对不上等 | 照原样显示，处理后再读一次 |
| `repo_from` | `checkout`、`person`、`manifest` | 后两种没有检出记录可以核对 |
| `branch` | 人填的分支；`null` 是来源的默认分支 | 名字不合格时是 `null`，`problem` 写明怎么填 |
| `listed_branch` | 清单里写的分支，只供参考 | 让人决定要不要照填，不替人填 |

读好的技能在 `items` 里变成一条可选内容，`column` 是 `attention`，`sources[].origin` 是 `vendor`，`pins` 是 `[{variant, repo, commit, subdir, license, branch}]`。之后和别的内容一样用 `choices` 选，名字不能改。库里已有的第三方技能不可选，要换版本用 `vendor.update`。

**存什么**　`vendor/<id>/lock.toml`，加每个变体一份 `vendor/<id>/<variant>/`。多数 agent 用的那份是 `default`，目录不同的 agent 另存一份，变体名就是 agent ID，并写进 `skills.d/<id>.toml` 的 `variants`。带脚本、可执行位或二进制的，照现有规则走高风险确认；确认正文列出来源和许可，提交和每个二进制的摘要在「详情」里。

原来的链接不动。落点上那个位置已经有别人的链接，要接管（`local.takeover`）才会换成知识库里的快照。

**更新**

| 操作 | 权限 | 确认 | 做什么 |
|---|---|---|---|
| `vendor.preview_update` `{id, commit?, branch?}` | read + network | 不需要 | 拉到隔离目录，给出差异，不写知识库 |
| `vendor.update` `{id, commit, branch?, plan?}` | write + network | **每次都要**，高风险时验证机主 | 用预览过的提交替换快照和锁，形成一个提交 |

- 预览返回和 `library.preview` 一样的字段（§12.14），多一个 `source: {repo, license, from_commit, commit, from_branch, branch, binaries}`，两个分支为 `null` 就是来源的默认分支。把 `source.commit` 和 `plan`，以及预览时传过的 `branch`，一起传给 `vendor.update`；少传了 `branch`，计划就对不上，返回 `plan_changed`。
- **跟哪个分支**　锁里有可选的 `branch`（`docs/format-v1.md`）。不传 `branch` 就看锁里记的那个，没记就看来源的默认分支；传了就看传的这个，确认后记进锁；传空串 `""` 是改回默认分支，锁里去掉这个字段。`commit` 仍是唯一依据，`branch` 不决定存哪一版。
- 分支变了一定进确认摘要，例如「以后看新版本，从跟来源的默认分支改成跟「next」分支」。提交没变、只改分支也要确认，只改锁这一个文件。
- 分支名先按格式校验，不合格返回 `invalid_params`，不会交给 git。各变体记的分支不一样又没传 `branch` 时，返回 `invalid_params`，请人填一个。
- 旧版 Continuo 读到带 `branch` 的锁会判整库无效，要先升级所有设备。界面在填分支和确认换分支的地方写了这句。
- 怎么拉、放在哪、先查什么，和「从链接添加」是同一套（§12.50「拉取」「先查再落盘」）：每次用新的隔离目录，用完就删；确认时按预览看过的那个提交再拉一次，要联网。更新可以比新加的大，最多 1 GB。
- 记下的来源地址是 IP、`localhost` 或 `.local` 的，返回 `blocked`，不去拉。拉不到上游返回 `git_failed`；来源给不出那个提交，或者目录没了，返回 `not_found`；新版本不能存（文件太多、链接指到外面、藏着看不见的字符等，和添加时查的一样）返回 `blocked`，写明是哪个文件。看不见的字符只拦新出现的：以前存进来就有、整行没变的不拦。这几种情况快照都没动，照常可用。
- 提交后和 `library.write` 一样跑一轮 C4：纯文字按规则自动生效，其余冻结等 `sync.decide`。
- 命令行：`continuo vendor update ID` 看差异，`continuo vendor update ID --commit OID` 更新；两种都可以加 `--branch NAME`，`--branch ""` 改回默认分支。

**页面**（`library/Source.tsx`）　第三方技能的详情里有「来源和更新」：来源、文件夹、提交、许可来自 `library.read` 的 `pins`，不联网。点「看有没有新版本」才调 `vendor.preview_update`；分支输入框预填锁里记的那个，改了才传。看过差异再点更新，传的是看过的那个 `commit`、`plan` 和分支。版本没变、只换分支时，按钮是「以后跟这个分支」。`git_failed`、`not_found` 都写明「快照没有动，照常可用」。「用在哪」里每个组合都有「给谁用」，改的是组合的 `fields.only`；页面改组合一律原样传回 `fields`，不再自己拼 TOML。

**还没做**　「本机改了第三方快照」时转成自有技能。

### 12.26 布局变量：看、预览、设置

布局里的 `${var:名}` 在每台电脑上可以有自己的值，存在 `local.toml` 的 `[vars]`，不进知识库、不同步。以前只能手改这个文件。

| 操作 | 权限 | 确认 | 做什么 |
|---|---|---|---|
| `layout.vars` `{layout?}` | read + admin | 不需要 | 列出布局的变量、现在的值、谁在用 |
| `layout.preview_vars` `{vars}` | read + admin | 不需要 | 预览改了以后的影响，不写任何东西 |
| `layout.set_vars` `{vars, plan}` | write + admin | 本机确认（和 `layout.select` 同档） | 只改 `local.toml`，保留注释和顺序 |

**`layout.vars`**　不传 `layout` 就是这台电脑正在用的布局。

```json
{"layout": "default", "selected": true, "vars": [
  {"name": "code", "default": "~/Code", "local": null, "value": "/Users/…/Code",
   "targets": ["claude-code", "trip"], "mcp": ["press"]},
  {"name": "trip", "default": null, "local": null, "value": null, "targets": ["trip"], "mcp": []}]}
```

- `default` 是布局里写的默认值，`local` 是这台电脑设的，`value` 是最后得到的值（`~/` 和嵌套的变量已展开）。
- `value` 为 `null` 就是缺值，用到它的落点写不了。换新电脑时要填的就是这些。
- `targets`、`mcp`：用到它的落点和 MCP 连接，隔着别的变量用到的也算。两个都空就是没人用，只是在本机设过。

**`layout.preview_vars`**　`vars` 是 `{"名": "新值"}`，传 `null` 就是去掉本机的值、改回布局的默认值。一次可以改几个。

```json
{"layout": "default", "head": "20a9…", "plan": "b65b…", "unchanged": false,
 "tier": "confirm", "assurance": "presence", "effects": [{"kind": "layout_change", "detail": "…"}],
 "vars": [{"name": "trip", "default": null, "before": {"local": null, "value": null},
           "after": {"local": "~/away", "value": "/Users/…/away"}, "targets": ["trip"], "mcp": []}],
 "targets": [],
 "unresolved": []}
```

- `targets` 的每一行和 `library.preview` 的完全一样（§12.14），可以用同一个组件显示。
- `unresolved` 也一样，多一个 `stops`：`true` 是本来能写、改了以后写不了。它的文件先留着，不会删。
- `unchanged: true` 时，`layout.set_vars` 不用确认，什么都不写。

**`layout.set_vars`**　返回

```json
{"layout": "default", "written": true, "vars": [{"name": "trip", "local": "~/away", "value": "/Users/…/away"}],
 "apply": {"held": [{"item": "trip:always:claude-code-instructions", "new": true}]}, "next": "…"}
```

`apply` 和 `layout.select` 的一样（§12.21）：在同一事务里算一轮，不联网，也不动 agent 的文件。`apply.error` 是值已经存好，只是影响还没算出来，下次 `sync.run` 会列出来。

**存好以后怎么应用**

| 落点 | 用什么 |
|---|---|
| 从没写过（刚补上缺的变量） | `local.plan`，再 `local.apply`，一次确认整个落点 |
| 写过，换了目录 | `sync.decide` 接受 `apply.held` 里这个落点的任一条：新目录写入、旧目录撤除，是一次确认 |
| 目录没变，只有 MCP 连接变了 | 对那一条 `sync.decide`，高风险，验证机主 |

**换新电脑**：`layout.select` 选布局，`layout.vars` 找出 `value` 为 `null` 的，请人填，`layout.preview_vars`、`layout.set_vars`，再逐个落点应用。`layout.list` 的 `needs` 只有落点目录要的变量，不含只有 MCP 连接用到的，所以以 `layout.vars` 为准。

| 错误码 | 什么时候 |
|---|---|
| `invalid_params` | `vars` 为空、名字不合规、值为空或有换行（`details.variable`） |
| `not_found` | 这台电脑还没选布局 |
| `blocked` | 值像密钥（不回显值，请改用 `secret.*`）；这台电脑的知识库停在旧版本，要先处理等待的改动 |
| `plan_changed` | 预览以后 `vars`、`local.toml`、知识库或影响变了 |
| `needs_local_confirmation` | MCP、后台和浏览器不能自批 |

命令行：`continuo layout vars [--layout ID]`；`continuo layout set trip=~/away` 看预览，加 `--plan <摘要>` 才设置；`--unset trip` 去掉。

用例：`tests/layout_vars/mod.rs`。

### 12.27 agent 的版本：一次操作只认一个答案（`m1-version-probe`）

**原来的问题**：接受一条冻结的改动，要问四遍 codex 的版本（授权准备、第一次 prepare、确认之后的第二次 prepare、提交时再算）。没答上来（超过 2 秒、启动失败）和「没装」「认不出」是同一个 `None`，于是：

- 后三遍里只要一遍没答上来，刚确认完就报 `confirmation_stale`，哪怕接受的是另一个 agent 的改动；
- 同步那一轮碰上，codex 的改动会冻结成「判断不了的影响」，空版本还会记进生效清单，下一轮问到了也不会自己恢复；
- 有连接用到密钥的 agent 没答上来时，C3 会把整台电脑上已放行的密钥全部作废，要人逐个重新放行。

**现在**

探测有三种结果（`adapter::host::Answer`）：`Version`；`Unknown`（没装、启动器不可信、答的不是版本）；`Silent`（装着，但超时、启动失败或非零退出）。`Unknown` 里到底是不是没装，另看程序和配置在不在，见 §12.30。

一次 `Service::call` 里每个 agent 只问一次，预览、确认、提交都用这个答案（`Probes`）。写之前、去拿锁之前，把说过版本的几家再问一遍（一开始就没答上来的不再问，这一次什么都不为它写）：

| 再问的结果 | 有确认 | 没有确认 |
|---|---|---|
| 一样 | 继续 | 继续 |
| 版本变了，或变得认不出 | `confirmation_stale`（输入过密钥的是 `plan_changed`），`details.versions = [{agent, before, now}]` | `plan_changed`，同左 |
| 没答上来 | `probe_failed`，`details.agents = {agent: "timeout" \| "failed"}` | 这个 agent 的落点这次不写，其余照常 |

- **找到了程序但不能用**（断掉的链接、别人能改、没有执行权限），就是 `Unknown`，三家都一样：不拿 npm 目录里的旧包顶上，那不一定是现在用的那份。
- **以正在用的程序为准，三家一样**（`m1-probe-limit-2`）。先照 §12.30 找到程序，看它真正在哪：
  - **Claude Code、Codex**：npm 装的是一个链接，指进包 `@anthropic-ai/claude-code` 或 `@openai/codex`，读那个包的 `package.json`，不启动程序，全局目录在哪都行（包括 Homebrew 的 npm）。单个可执行文件就运行 `--version`，条件和 §12.30 一样，临时目录另设成 `CLAUDE_CONFIG_DIR` 或 `CODEX_HOME`。
  - **Hermes**：有程序就运行 `hermes --version`，条件一样，临时目录另设成 `HERMES_HOME`。它多半从源码装，`~/.hermes/hermes-agent` 里的版本文件和程序差一个小版本是常事，所以程序指进这个目录时也问程序，不看那些文件；程序的版本受支持就能写、能接管。
  - 一个程序都找不到，才看主目录下的安装目录（两个 npm 目录里的包，或 `~/.hermes/hermes-agent`）。换过安装方式以后旧包、旧目录可能还在，程序在就不看它们；程序没答上来也不拿它们顶上。以前 Codex 和 Hermes 是先看安装目录，留着的旧包会盖过正在用的程序。
  - 清单范围：Claude Code `>=1.0, <3.0`，Codex `>=0.177.4, <1.0`，Hermes `>=0.22.5, <1.0`。范围里的小版本都能写，见下面「比试过的新」。
- `0.22.5+19732.ga428f53` 这样带构建信息的，按 `0.22.5` 判断，后面是哪次构建不算另一个版本；`-rc.1` 这样的预发布仍然认不出。
- 版本变了就停，即使重算出来的计划一样。绑定的内容没有改。
- 从头就没答上来的 agent：它自己的改动不能接受、不能写入、不能接管（`probe_failed`，接管预览的阻断类型是 `agent_silent`），不会弹确认。别的 agent 照常。它在生效清单里的记录保持原样。
- `sync.run`：它的改动冻结，类别是暂停，原因见下面「先不写入的三种原因」；下一轮就恢复。取回远端之后、拿锁应用之前才问版本。
- 密钥放行：答不上来时算「待配置」，但已放行的记录不动。
- 预览和执行是两次调用时，执行那次没问到就报 `probe_failed`，不报「计划变了」。
- 时限：读和写都是 10 秒。源码装的 Hermes 在忙的电脑上要将近 3 秒，它答完版本还会看有没有更新，断网时可能更慢。时限到了才停掉它：答案那一行已经完整印出来的，照样算数；只印了半行的，算没答上来。
- `local.scan` 的实例带 `no_answer: true`；`adapter.list` 的 `support` 是 `no_answer`。

**页面不等，程序没变就不再问**（`adapter::host::asks`，`m1-probe-limit-2`）

- 同一时间，一个程序只问一次，别的操作等同一个答案。会写的操作例外：它要在自己开始之后问到的，所以等前一次问完，再问一次。
- 问到的版本记在内存里，不落盘。程序没变，只读操作就不再问。「没变」看的是程序文件本身；它启动的是 `~/.hermes/hermes-agent` 里的代码时，还看那里 Git 的当前提交、标签和几个版本文件。只有自己带着全部代码的可执行文件，和这种 Git 装的 Hermes 能记住。别的启动脚本、volta 和 asdf 的转发程序、不是 Git 目录的安装，看不出变没变，每次都问。没答上来的也不记。
- 会写的操作从不用记住的答案，写入之前照旧现问。几个操作同时要写时，等到的那一次是在自己开始之后才问的，就用它，不再各问一遍；等着的那一次用完了时限，也算自己没问到。
- App 和 Web（`ServiceEnv::for_page`）的 `local.scan`、`local.status`、`adapter.list`、`library.list`、`library.read`、`secret.list`、`sync.held` 只用来显示，不等答案，也就不会占着本机锁：还没问到的 agent 先标成正在问，别的照常。拿着锁读的几个，读完放开锁以后才启动程序去问（`Probes::start_asking`）。结果最外层的 `asking` 列出还在问的 agent，`stopped.reason` 是 `asking`，实例带 `asking: true`，`support` 是 `asking`。页面隔 1 秒再读，直到没有 `asking`；刚问到的答案（包括没答上来）10 秒内的下一次读都用它。`sync.status` 本来就不问版本。
- 命令行和 MCP 等到有答案为止，不会看到 `asking`。同步一轮、写入和接管的结果里也没有它。

**锁外问，锁内核对**（`m1-ask-first`）

原来会写的操作拿着本机锁等 agent 回答。有一家一直不答，锁就被占 10 秒以上（两家约 20 秒），这时保存会报 `busy`。现在拿着锁的时候从不等 agent 的程序：

1. **先看要问谁**。预览、第一次 `prepare` 照旧在锁内跑。用到还没问过、又要启动程序才知道版本的 agent，只记下来，这一遍的结果作废。
2. **放开锁，一起问**。记下的几家同时问，总共最多等一家的时限；问完拿锁从头再来。中途取消就停下，正在问的程序也一起停掉，返回 `cancelled`。
3. **写之前再问一遍**。确认和输入都完成以后、去拿写入那把锁之前，说过版本的几家再同时问一遍，按上面的表处理。最后要跑一轮的操作（保存、换布局、处理冲突、退回接管等，`service::ends_in_round`）这时把这台电脑上其他还没问过的 agent 也一起问。第一次就超时或启动失败的不再问，按没答上来处理。
4. **拿到锁，核对还是不是同一个程序**（`Probes::replaced`）。重新找一遍程序，比较找到的位置、链接指向的文件（文件号、大小、修改时间）、Hermes 的几个版本文件和 Git 提交；npm 装的重新读包里的 `package.json`。只读文件，不启动程序。
5. **对不上**：答案作废，放开锁，从第 3 步再来一次。第二次还对不上就停：有确认的整个操作报 `probe_failed`，`details.agents` 是 `replaced`，说「问过 X 的版本以后，它的程序又换了」；没有确认的和同步，这一家的落点这次不写，其余照常。

「写之前一定现问」是这样保证的：

- 写入用的版本，都是这次操作开始以后、人确认以后、最后一次拿锁之前问到的。记住的答案、页面刚显示过的答案、别的操作在这之前问的，都不用（`Want::Fresh`）。
- 问之前先记下程序的样子，拿到锁以后再比。问的时候、等锁的时候被换掉，都会对不上，旧答案不会用来写。
- 拿到写入那把锁以后，重算计划时才第一次用到的 agent（正常不会有）不再放开锁去问，当作没答上来，什么都不为它写，不会拿清单里的旧版本顶上。计划因此和确认过的不一样时，整个操作停下，不写。

看不出来的情况只有代码在别处的程序，见 §9。

`sync.run` 在第②步末尾问版本。问完离上次核对远端超过 3 秒、远端又有新提交时，先再核对一次远端，再拿锁。

退回接管写完、那一轮还没跑就断了的，下一个拿锁的操作先补上那一轮（`takeover_ops::catch_up`）。那一轮要用到还没问过的 agent 时，先放开锁去问，再拿锁补，都在同一次调用里；写入前最后一次拿锁时才发现的也一样，会写的操作和 `sync.run` 都是。问过以后又冒出一家没问过的，这一次不补，记录留着，下一个操作或下一轮同步再补；退回本身已经完成，文件不受影响。

占锁时间（空闲机器上量到的，一家或两家一直不答，时限设成 8 秒）。机器忙的时候本机自己的活会变慢，锁也占得久一些，所以用例不比时间，只核对每个程序被问的时候锁都拿得到：

| 情形 | 以前 | 现在 |
|---|---|---|
| 一家不答，同步的同时保存、读页面 | 占满时限，保存报 `busy` | 锁最长连续占 0.9 秒，保存成功 |
| 两家都不答，同步 | 两个时限 | 总共等一个时限，锁最长 0.3 到 0.6 秒 |
| 问到一半取消 | 等到时限 | 马上结束，问的时候锁空着，什么都没写 |
| 几个操作一起要问 | 一个接一个占着锁等 | 问的时候锁空着，全部成功 |

**离开布局的落点**　布局里已经没有它、移除还在等决定时，agent 的版本又认不出、不受支持或没问到，这些条目也算因为版本停着（`reasons` 里多一条版本的原因，类别是暂停，`apply.stopped` 和 `sync.held` 的 `stopped` 里有它），不算「等你确认」。这时 `sync.decide` 和 `local.plan` 报版本的原因，不弹确认；以前报的是「这个落点现在判断不了」。`local.status` 的 `left[]` 对应那一行带 `stopped`。版本对了再同步一次，变回要人确认的移除。

探测本身还修了两处：启动器已经成功退出，但管道的另一端还被别的进程拿着时，已经读到的版本不再丢掉；启动器正在被写入（Linux 的 `ETXTBSY`，更新时会这样）时，在时限内等它写完。

**先不写入的三种原因**（`adapter::host::Stopped`，`m1-probe-limit`）

已经在用的落点，agent 的版本出了问题就停止写入。这时内容没有问题，所以不说成「判断不了的影响」，也不能「不要这个候选」，只说版本的事：

| `reason` | 什么时候 | 单独操作时的错误 |
|---|---|---|
| `version_unknown` | 找不到程序、程序不能运行、答的不是版本号 | `blocked` |
| `version_unsupported` | 版本不在清单的范围里，带 `version` | `blocked` |
| `no_answer` | 装着，这次没答上来 | `probe_failed` |

三家一样。每一条都带 `agent`、`reason`、`what`（哪个 agent 出了什么事）、`next`（找了哪几处，下一步怎么做），接管预览用的也是这几句：

- `sync.run`：`apply.stopped = [{target, agent, reason, what, next, version?}]`，没有就不出现；它的条目在 `apply.held` 里，`reason` 相同。
- `sync.held`：同样的 `stopped`。
- `local.status`：`targets[].stopped`。
- `local.plan`、`local.apply`、`sync.decide`、`local.reclaim`：报上表的错误，`message` 是 `what`，`details` 是同一份，不弹确认，什么都没写。这一条先于「有条目在等决定」。
- App 对这些条目不给任何按钮，只在上面写一次怎么办；终端把同样的话写到 stderr。

**比试过的新，照常写**（`adapter::host::Newer`，`m1-version-range`）

以前 Codex 只写 0.177.4，Hermes 只写 0.22.x，agent 升一个小版本就停。理由是位置和格式变得快，Codex 就换过技能目录；但 Codex 几乎每周都升，天天停写比这更糟。现在写到下一个大版本以前，更低、跨大版本、认不出的照旧停（终稿 6.2）。

- 清单里的 `tried_version` 是用真程序试过的最新版本：Claude Code 2.1.354、Codex 0.177.4、Hermes 0.22.5。只用来说明，不影响能不能写。
- 版本比它新、又在范围里时，`local.status` 的 `targets[].newer = {agent, version, what}`；没有就不出现。它和 `stopped` 不会同时有，没应用过或已退回接管的落点也没有。
- 「本机应用」把 `what` 显示成一行小字：写入照常；没有读到时可能是它换了位置，请先更新 Continuo；写错了可以在这里退回。不弹框，不用确认，不计入等你处理的数量，也不放进 `sync.run`、`sync.held`。
- 只升级 agent、库里没有改动时，下一轮同步不写任何文件。
- 兜底没有变：配置文件读不懂就停那一处，写完回读核对，写入前版本又变了照旧作废确认。新版本换了读的位置这一种查不出来，所以写在那句话里。
- 用新版本试过以后，把 `tried_version` 改成它，那句话就不再出现。

**回滚和撤回是例外**　`local.rollback` 和 `sync.undo_apply` 不等版本：它们写回的是这台电脑上原来就有的内容，不带进新东西，是人发现写坏了以后的退路。版本出问题的时候往往正是需要退回的时候，这时拦住，人就只能自己改文件。按生效清单里记着的版本（最后一次写它时认得出的）写，确认的档位、绑定和手改的保护都不变，仍要人自己发起；撤回过的内容，版本恢复以后也不会自动写回来。`local.reclaim` 的「换回库里的」会写进库里现在的内容，和应用一样要等版本。

**App 的说法**：因为版本停着的条目不算进「等你确认」的数量，在「等你处理」里单独一块，没有按钮。没应用过或已退回接管的落点，写「改好以后也不会自动写，要你自己应用或者接管」。条目除了版本还有别的原因（带命令、`@` 引用、新连接、固定过等，在同一个 `reasons` 里），写「之后会先问你」，不写「自动写入」。

版本恢复以后，只差版本的条目下一轮同步就写入，不用等两轮。停着的时候，生效清单里留着最后一次认得出的版本。Continuo 升级、支持的范围变了，也按这次问到的版本判断，不受清单里旧记录的影响。

volta、asdf 的提示写的是链到真正的程序（`volta which`、`asdf which` 能看到在哪）。它们的转发程序在这里问不出版本；已经链到转发程序的，提示会直接说出来。

**版本不进确认绑定**

绑定里放的是会写什么：计划、效果、范围。版本不放。

- 看预览和点确认之间版本变了，计划有任何不同（文件内容、路径、效果、能不能写），绑定就不同，会拦住并要求重新看。
- 计划一个字都没变，就照写：写下去的和人看到、确认的完全一样，多拦一次只会让人再点一遍同样的内容。
- 新版本认不出、不受支持，或这时没答上来，不会当成「计划没变」：这个 agent 只读不写，按上面三种原因报。
- 一次调用之内更严：确认之后、拿锁之前再问一遍，版本变了就停，即使计划一样。因为那时适配器是按旧版本翻译的，而人已经不在看了。

**限制**

- 上面说的「再问一遍」只管一次 `Service::call` 之内。App 里「看预览」和「点确认」是两次调用，这之间版本变了怎么办，见上面的口径。
- 有连接用到密钥的 agent 没答上来的那一轮，其他 agent 里用到密钥的连接改动也会先冻结为「待配置」，下一轮恢复。

**用例**：`v2_c4_wiring::version_probe`（可编排的假 codex，指定第几次启动变慢、失败、占住管道或换版本；`stopped` 是三家各三种原因、每个操作说法一致、一轮恢复）、`v2_c3::an_agent_that_does_not_answer_leaves_every_release_on_record`、`version_probe` 和 `asks` 的单测（3 秒、9 秒才答，一直不答，答了一半，源码装的整段输出，并发只问一次，提交变了才再问）、`v2_c4_wiring::version_probe::a_slow_agent_keeps_no_page_waiting`、`v2_c4_wiring::version_probe::ahead`（一家、两家一直不答时占锁多久，问到一半取消，几个操作一起问，问完以后程序被换掉，离开布局的落点）。

### 12.28 App 自己的后台检查（`checking.rs`）

只有 App 有；网页版和 CLI 不自己跑，定时跑用 launchd 模板。规则见 `docs/sync.md`「本机设置和节奏」。没有新操作，也没有改 `sync.run`。

**什么时候跑**

- 节奏都在核心的 `sync::cadence::Cadence` 里，用例用它自己的时钟：打开时一次，每轮结束后 5 分钟再来一次，失败后逐次拉长到最多 60 分钟。同一时间只有一个线程在跑，不会叠起来。
- 每次先读 `sync.status`，`remote_configured` 是 `true` 并且 `disclosure` 是 `null` 才跑。没有库、没连远端、说明没看过，都不跑，也不算失败，5 分钟后再看一次。
- 跑的就是 `sync.run`，身份是 `Caller::background`：没有确认者，不等锁，联网最多 30 秒。`busy`、`syncing` 是让开，不算失败。源冲突（`details.source`）照常 5 分钟再取。
- **保存后**：经 App 成功执行的任何写操作（目录里 `access.write`）之后 30 秒没有新的写操作，就提前跑一轮，还要 `sync.status` 的 `unpushed` 大于 0，否则不跑，也不影响 5 分钟的节奏。让开了就隔 30 秒再试，最多 3 次。正在失败后拉长的间隔里时不提前。退出 App 不等它。在 CLI 或网页版里保存的，等下一个 5 分钟。
- 人在 App 里确认「首次说明」（`sync.acknowledge {kind: "disclosure"}`）成功后立刻跑一轮；`sync.run` 成功后重新计 5 分钟，并清掉之前的失败。

**界面怎么知道**

| 名字 | 说明 |
|---|---|
| 窗口事件 `continuo:checked` | 真的跑过一轮之后发出，不带数据。收到后重新读 `sync.status` 和下面这个命令 |
| Tauri 命令 `last_check` | 最近一轮的结果：`null`（打开后还没跑过）或 `{at, error}`。`at` 是 1970 年起的秒数；`error` 是 `null` 或 `{code, message, details}`，内容和 `sync.run` 的错误一样，已经过滤 |

**还没看过说明时**（`remote_configured` 是 `true`，`disclosure` 不是 `null`）

- 外壳在三页顶上都显示「自动同步还没开始，要先看一下说明」，「看说明」调 `openPage("sync", "disclosure")`，到同步页概览并把焦点放到那段说明。只有 App 显示，网页版本来就不自己跑。
- `useShell().part` 现在是 `{id}`，每次打开都是新对象，人已经在同步页上时再点也有反应。页面里给目标元素写 `data-part="<id>"` 和 `tabIndex={-1}`，外壳会把焦点放过去；没有就放到标题上。
- 同步页的「立即同步」照旧能用。向导里会同步的地方（连上私有仓、`CatchUp`）用 `ReadFirst` 包着：就地显示同一段说明，点了「知道了」才出现按钮，不离开向导。网页版只显示说明，不拦。

后台失败不弹框，也不写进本机状态，关掉 App 就没有了；库里等人处理的事（冲突、冻结、汇总、通知）照旧在 `sync.status` 里。

### 12.29 整批退回以后（`m1-after-revert`）

以前退回以后，检出和生效清单停在接管前的提交，而库里可能已经有新提交：本机应用、接管预览、同步都报 `blocked`；就算检出跟上了，下一轮又会把纯文字和技能写进刚退回的文件，和原文重复。现在：

**暂停自动写入**　退回成功后，这一批的落点由人自己管。

- 记在 `state/takeover/state.json` 的 `given_back`（`target`、`batch_id`、`at`、`instance`），只在本机，不进库。它和退回的日志同一次存盘，早于写第一个文件；这次退回被整个复原时一起拿掉。所以任何一步崩溃，恢复后不是「还在接管、没有暂停」，就是「已退回、已暂停」。
- 按落点编号认，也按 agent、目录和原生配置认：布局给同一个地方换了编号，照样暂停。
- 接管过几次、只退最近一次时，仍归别的生效批次管的落点不暂停。
- 同步照常取回、合并、推送。轮次跳过这些落点：不写、不冻结、不撤除，`sync.run.apply.given_back` 列出它们。纯文字、确认摘要（「知道了」）、撤除、换布局都一样。对它们 `sync.decide`、`sync.undo_apply` 返回 `blocked`。
- 唯一的例外：退回后 agent 仍在用的连接，如果它运行的库内代码变了，照旧冻结，等人决定。跳过它等于放行没批准的代码。连接的定义也一起变了时，人接受以后，新的定义会写进这个落点的配置文件：确认里列明要写哪个文件，要机主验证。
- 改动预览（`library.preview` 等）里，这些落点的 `reasons` 是 `given_back`，`class` 是 `pause`，没有 `files`。
- `local.status`：`takeover.given_back` 列出全部，`targets[]` 对应的行带 `given_back: {batch_id, at}`。

- 布局去掉这样的落点，它就从生效清单里拿掉，不问；还有没退干净的，照 §12.21 列在 `left`。

**怎么恢复**　只有两种，都要本机确认并且成功：

- `local.apply` 这个落点。效果里多一条 `layout_change`，所以 MCP 和后台只会得到 `needs_local_confirmation`；内容已经一样、一个文件都不用写时也算成功。原文还在时，被占着的技能目录、同名连接在确认里写明，先备份再换（§12.40）；手写的文字不动，会提示出现两遍。
- 再接管一次（`local.takeover`），原文先备份再换掉。

取消、失败、预览都不恢复。

**检出跟上最新**　退回本身仍把检出和生效清单带回接管前，核对完再单独跑一轮，跟到库的最新提交，结果在返回值的 `apply`。这一轮失败不算退回失败（`apply.error`），下次同步会再试；写到一半失败的，写过的先退回，这时不接着重跑这一轮，免得一次退回就把两次自动重试都用掉。崩在两者之间时，下一个会改动本机的操作先补上这一轮（`catch_up`）。暂停的落点不算检出的读者：之前由 Continuo 建的、指向检出的链接，在这一轮改指 `out/held` 里同一内容的副本。别的落点真在读旧内容的，照旧挡住检出。

**原来就指向检出的链接**　人自己建的、直接或经别的链接指向知识库检出的链接（整个文件夹或单个文件都算），不能原样放回，否则检出一前进，内容就悄悄变了。退回时改为指向 `out/held` 里接管前那个提交的固定副本：内容、执行位一样，以后不变。预览的 `fixed_links` 和确认摘要逐个列出；副本记在 `fixed_links`，不清理。副本后来被改过，见 §12.38。没有选「挡住」，因为挡住以后检出又会停在旧提交，回到以前的死结。接管前就指向空处的链接原样放回。

**退回没做完时**（`revert_incomplete`）　轮次整个不应用，返回 `blocked`，指向 `local.takeover_revert`。以前只有提示说「两边自动写入都停着」，轮次其实没有读这个状态。取回、合并、推送不受影响。

**界面**　本机应用页的落点标「已退回接管」，详情里有「重新应用到这个 agent」和「重新接管」；接管一栏写明哪些落点暂停。

**用例**：`v2_import_layout` 的 `given_back`（退回后本机和别的设备都有新提交；取消、MCP、被挡住都不恢复，应用或接管成功才恢复；撤回、换编号、去掉落点都不写；指向检出的链接接管退回两次内容不变；库里的笔记先后已经换过再退回，文件保持退回后的先后；进程死在检出退回之后），`v2_c5` 的 `c5_revert`（每一步失败或被杀，暂停记录和文件一致）。

### 12.30 接管时跳过没找到的 agent（`m1-after-revert`，`m1-not-started` 改文案、补几种配置）

以前三家里缺任何一家的落点，接管就停在 `missing_required_resource`，只有 Claude Code 和 Codex 的电脑永远接管不了。现在「一起接」指这台电脑上有的一起接（core-model 8.2）。

**什么算没找到**　三条都满足才算，差一条都不算。界面和确认摘要写「没找到，这次跳过」，不写「没装」：装在别处又没运行过的，Continuo 分不出来。

- 程序不在：下面「在哪里找程序」的三处都没有这个名字，主目录里也没有它的安装目录（Claude Code、Codex 是 `~/.local/lib`、`~/.npm-global/lib` 下 `node_modules` 里的包，Hermes 是 `~/.hermes/hermes-agent`）。有东西就算在，断掉的链接、不能运行的文件也算（`AdapterHost::not_here`）。
- 配置不在：默认目录和布局里它的落点目录，或者不存在，或者里面没有它自己的配置文件（说明文件、MCP 配置、人格文件，Claude Code 还有 `~/.claude.json`），也没有它运行过的痕迹。痕迹只看在不在，不读内容：Codex 的 `auth.json`、`sessions`、`history.jsonl`；Claude Code 的 `settings.json`、`.credentials.json`、`projects`、`local/claude`、`history.jsonl`；Hermes 的 `.env`、`auth.json`、`state.db`、`sessions`。只有技能目录不算，别的工具也会往里放；这时布局里的落点也一起跳过。看不了的目录当作在。
- 布局里它的每个落点，目录都算得出来。用到的变量还没填，就不知道那里有没有。

探测答的 `Unknown` 不当成没找到。

**在哪里找程序**（`v2/programs.rs`，公用；`adapter::host` 也导出 `Programs`）　问版本的 agent 程序从这里找，不查 PATH：

```rust
Programs::of(home).find("codex") // Missing | Refused { path, why } | Found { path }
```

- 依次看 `~/.local/bin`、`/opt/homebrew/bin`、`/usr/local/bin`。第一处有这个名字的说了算，不能运行也不往后找，因为在终端里先起来的也是它。
- 能不能运行，看链接最后指到的文件：属主是本人或 root，组和其他人不可写，有执行权限。一路上每个链接和文件所在的文件夹，别人也不能改；Homebrew 的目录默认允许管理员组写，管理员本来就能变成 root，所以放行。`why` 是给人看的中文原因。
- 运行时环境清空，`PATH` 用 `Programs::path()`：`/usr/bin`、`/bin`，加上上面两个系统目录（别人能写的不加）。npm 装的 Codex 要靠它找到旁边的 `node`。
- 两个系统目录只在 HOME 就是这个账户的主目录时才看（`contract::paths::login_home`，和登录钥匙串同一个判断）。临时 HOME、演练、测试都碰不到真实的程序。用例用 `ServiceEnv::with_programs_in` 换成自己的目录。
- `git` 和 `gh` 是人自己的工具，在同一个文件里用 `programs::find` 找：先看 PATH，再看 `/opt/homebrew/bin`、`/usr/local/bin`、`/usr/bin`；能不能运行用同一个判断，不能用的跳过往后找。

**`local.takeover_preview` 多一项 `skipped`**

```json
{"skipped": [{"agent": "hermes", "targets": ["hermes"], "detail": "没找到 Hermes，这次跳过；它在这台电脑上能用以后，再接管一次"}]}
```

- `targets` 是布局里它的落点；空的就是布局里也没有，装好以后先「再导入」接进布局。
- 布局里有它、写的那个目录现在不在：可能是被挪走了（装在 `~/.hermes` 里的程序也跟着没了），也可能真的没装过，分不出来，所以 `detail` 不写「没装」，写「Hermes 的目录 ~/.hermes 现在不在，这次不接管它。移走了的，放回来以后再接管一次；还没装过的，装好并运行过以后，再接管一次」。`local.status` 的 `unavailable` 里，它的 `error.code` 仍是 `not_found`，`message` 是「目录 ~/.hermes 现在不在，这个落点先停着。移走了的，放回来；还没有的，先运行一次这个 agent，让它建好。然后同步一次就继续」（`local.apply` 也是这句，不提接管：没有人在接管），`details` 有 `missing_directory`（写成 `~/…`）；目录在、里面没有配置的，没有这个字段，仍是「这个目录里没有这个 agent 的配置」。
- `detail` 也写进确认摘要，`skipped:<agent>` 进绑定的范围：看过预览以后它装上了，按 `plan_changed` 重新看，不会悄悄多接或漏接。
- 三家都没找到时没有落点，照旧不能接管。

**不算没找到、照旧整批停下的**　每种只报一条，写明怎么办：

| 情况 | `kind` | 说明里写 |
|---|---|---|
| 装着，布局里没有它的落点 | `missing_required_resource` | 到知识库页「再导入」，接进布局 |
| 装着，落点目录里还没有配置 | `missing_required_resource` | 先运行一次 |
| 另一个文件顶替了说明文件；变量没填；本机停用；其他原因 | `missing_required_resource` | 文件名、变量名，或原因 |
| 版本没问到 | `agent_silent` | 重新预览，再问一次 |
| 有配置，找不到程序 | `adapter_read_only` | 找了哪三处；装在别处的放一个链接；已经卸载的这次先跳过，或者把配置移走 |
| 程序不能运行 | `adapter_read_only` | 哪一个、为什么：断掉的链接、别人能改、没有执行权限等 |
| 答的不是版本号 | `adapter_read_only` | 哪一个；更新或重装 |
| 版本不受支持 | `adapter_read_only` | 这台的版本和支持的范围 |

**后来装上了**　走「再接管一次」。布局里已有落点的直接接管；没有的先再导入。

**限制**

- 装在三处以外、又从没运行过的 agent 会被跳过。它没有任何配置，跳过不会漏掉内容；运行过、留下上面任何一种文件以后，就会照上表停下。
- 卸载后留下配置文件或痕迹的，不算没找到：人可以这次先跳过它（§12.37），或者移走说明里写的那一个，以后就会跳过它。
- 同一家有几个落点、只有一部分能用时，照旧只接能用的那些，没列出其余的。

**用例**：`v2_import_layout` 的 `not_installed`（没找到时接管两家、装上再接一次；布局里有落点但没找到，看过预览又装上；只留下登录或会话文件的不跳过；上表每一种，含 Homebrew 式的链接），`adapter::host` 的 `programs`、`version_probe` 单测。

### 12.31 没有开始管理的落点不自动写（`m1-after-revert`）

以前导入一结束，落点就在生效清单里有了一行，后台同步把它当成已批准的：纯文字直接写进 `CLAUDE.md`、`AGENTS.md`，和原文重复；已有同名技能时每一轮本机应用都失败，之后改一条内容，检出就停在旧提交，接管预览也一直 `blocked`。现在，这台电脑上没有人应用或接管过的落点，和「已退回」（§12.29）同样对待。

**怎么算开始**　`local.apply` 这个落点成功，或 `local.takeover` 成功。

- 记在生效清单的 `started`（落点编号 → `Instance`），和这次写的文件在同一个事务里；崩溃、失败、取消都不会只成一半。恰好没有东西要写，也算开始了。
- 按落点编号认，也按 agent、目录和原生配置认：布局给同一个地方换了编号，照样算开始过。
- 第一次应用的效果多一条 `layout_change`，所以只有文字也要本机确认，MCP 和后台只会得到 `needs_local_confirmation`。不然 agent 自己就能把自动写入打开。
- `local.rollback` 回滚第一次应用时，「已开始」一起取消，回到什么状态见 §12.38。
- 只有应用或接管成功能置上它。轮次只会照抄或去掉，不从文件、归属推断。
- 以前版本的清单没有这一项：有已批准条目的落点算开始过，只登记了位置的不算；认这一次，下一次写清单时记下来，以后只看记录。清单不见了，按都没开始处理；清单被改过、读不出来时，照旧整轮不应用。

**没开始时**

- 同步照常取回、合并、推送，检出照常前进。轮次跳过它：不写、不冻结、不撤除，`sync.run.apply.not_started` 列出它们（`library.*`、`layout.select`、`layout.set_vars` 返回的 `apply` 一样）。`sync.status` 不算失败，也不算积压。
- `local.status`：`targets[]` 对应的行带 `not_started: true`。同时退回过接管的，只报 `given_back`。
- 改动预览里它的 `reasons` 是 `not_started`，`class` 是 `pause`，没有 `files`。`sync.decide` 返回 `blocked`，指向应用或接管。
- 它不挡别的落点。几个落点共用一个文件时，已经开始的照常更新那个文件；新加的落点自己的文件先不写，也不加进共用文件的读者，等人对它应用。
- 新落点要写的地方别的落点也在读，而两边要的内容不一样时，先挡住，见 §12.38。
- 换布局、补变量新增的落点一样。没开始就被布局去掉的，清单里那一行直接拿掉，没有东西要撤。

**接管能认以前的原文**　导入以后笔记可以接着改。接管去重复时，除了现在的正文，也认这条笔记在库的历史里有过的版本，不然旧原文会留在受管块外面，agent 读到新旧两份。

- 逐处找，每一处独占整行的都删；和别的字写在同一行的不动。
- 旧版本只有一行，或不到 40 个字的，可能是人自己写的，不删，写进 `manual_steps`。现在的正文不受这一条限制，和它一模一样的照删。
- 预览的 `resources[].imported_duplicates` 是 `[{note, text?, places}]`：哪条笔记、删掉的原文、几处；加密笔记不给 `text`。`imported_duplicates_removed` 是处数合计。确认摘要写「在 X 里删掉 N 处」，细节里是原文。
- `local.plan`、`local.apply` 遇到这些原文照样提示会出现两遍，并说明接管会不会删它。

**限制**

- 整文件加密过的笔记，加密时的历史版本不认，要自己删旧原文。
- 升级前已经被后台写进去的落点，清单里有批准的条目，认成开始过，会继续自动更新。原文还在时会读到两遍，接管一次就只剩一份。其中多数其实分得出来（应用记录是自动的，又没有对应的应用回执），以后可以在页面提示一次，让人把那几次撤回（§9）。
- 人自己建的、指向知识库检出的链接，没接管之前仍随检出前进而变；开着的落点也在用的内容，其中的新代码等确认（§12.37「直接读着知识库的」）。指向别处的不受影响。

**用例**：`v2_import_layout` 的 `not_started`（只有文字；已有同名技能；两种都改内容、连跑几轮、再接管成功，原来的文件和软链读到的内容不变；单个落点应用、没有东西可写；旧清单；共用 `AGENTS.md`），`v2_library_ops` 的 `codex_landings::decide`（共用的技能还在等决定）。

### 12.32 几个落点读同一处的带密钥连接（`m1-grant-shared`）

Codex 的几个 profile（`codex`、`codex/work`、`codex/personal`）共用一个 `~/.codex/config.toml`。里面有带密钥的连接时，以前整台电脑一处都放行不了：归属记录里读者有三个，放行只认一个，一处不成立又会放弃整批。

**谁读得到**只有一份算法（`secrets/grants/keep.rs` 的 `Readers::of`）：配置范围里包含这个文件的每个落点，加上归属记录里的读者。放行、确认框、`secret.list`、保留和收回都用它。

**一处**：同一个文件里的同一条连接算一处，不管几个落点读它。

| 规则 | 说明 |
|---|---|
| 放行、收回都按一处算 | 放行其中一个落点，就是放行这一处；只确认一次，几个落点的状态一起变。回滚这次放行也一样，而且只动它涉及的那几处，别处的放行不受影响 |
| 读者 | 用这条连接的落点、归属记录里的读者，加上配置里包含这个文件的其他落点（停用的、正在离开的、已退回接管的、没有这条连接的也算）。布局里有、但本机还没应用过的落点不算，轮次和别的落点的应用都不会因为它收回密钥 |
| 确认内容 | 几个落点都有这条连接时，摘要多一行「这几个落点都有这个连接，也都读 …，放行后都能用：…」；只读这个文件、没有这条连接的另起一行「这几个落点没有这个连接，但也读 …，同样读得到密钥：…」。读者名单进确认绑定（`scope` 里的 `reader:<落点>`），也记进放行记录 |
| 读者变多 | 新落点应用或再次接管时（加回来的也要先应用，§12.31；同一个地方在布局里换了编号的，是接受时），先把密钥收回，写回密钥名，重新放行一次以后大家才能用。新落点自己没有这条连接也一样：它读同一个文件。应用前就说明要对哪个落点的哪条连接重新放行：`local.plan` 和接管预览的 `manual_steps`，`sync.decide` 的确认摘要和返回的 `manual_steps`；确认的效果里多一条「收回放行过的密钥，文件里换回密钥的名字」 |
| 读者变少 | 不用重新放行，记录跟着缩小；以后再加回来按「变多」处理 |
| 改组合后也要这条连接 | 已经在读这个文件的落点又加上这条连接，是密钥多了一个用处：接受时先收回，大家重新放行一次 |
| 收不回来 | 换回名字以后，文件里别的地方还有这个密钥，或者文件的写法不让人只改这一项：不写，返回 `blocked`，说明手工改哪里（`value_remains`、`duplicate_key`、`unusual_format`）。新落点在那以前加不进来 |
| 撤除时要手工删 | 连接本身没能拿掉，密钥就还在文件里，`manual_steps` 写明 |
| 权限被放宽 | 文件别的账户也能读，里面又有放行过的密钥：只有这一个文件不写，`manual_steps` 写明路径和怎么改，其他文件照常接管、应用。直接决定这个文件里某一条的 `sync.decide` 返回 `blocked`，`reason: native_mode` |
| 回滚和撤销应用 | 只恢复别的内容。现在文件里没有的密钥，不会因为恢复以前的内容又回来：`local.rollback_preview` 和 `local.rollback` 返回的 `manual_steps` 写明要重新放行哪条（`local.rollback` 没有就不返回这个字段） |
| 停用再启用 | 停用的落点仍读这个文件，不用重新放行 |
| 要的内容不一样 | 地址、命令、变量名等任一项不同，只挡这一处 |
| 判断不了 | 只挡这一处（落点整个判断不了时，挡它的每一处），其他照常放行。写进文件的密钥仍逐个核对：密文摘要、收件人名单、程序内容、只写那一项、写后能识别出每个密钥 |

**密钥还在不在文件里**（`secrets/grants/found.rs`、`spots.rs`、`known.rs`）

收回、撤除、新读者进来、状态和提示都只问这一条规则，不管文件被谁、怎么改过。文件读不到，或者它所在的目录整个不在，就是「说不准」；目录在、文件没了，才算没有。读得到时：

1. 在文件原文里找全这个密钥出现的每一处，不分是连接、别的设置还是注释。先还原转义再找：`\uXXXX`、YAML 的 `\xXX` 和 `''`、续行（整条注释掉的，跳过每行前面的 `#`）、地址里的 `%XX`。文件读不懂时照样找。
2. 一处都没有，才算没有。
3. 有，就逐处看。放行以前就在那里、现在还在同一个设置里的，是人自己的，不挡；新读者的确认框和 `manual_steps`、收回的确认框和 `notice` 都写明它在第几行。能证明这一点的副本已经清掉时，写明分不清、在第几行，不改文件。另一条连接放行的那一处归那一条管，单独收回；这个密钥是那一条的密钥的一部分时，先收回那一条。其余任何一处，包括注释、改了名字的连接、另抄的一份，都当作放行过的密钥。
4. 要找的值有三个来源，都要找：
   - 放行时写进去过的，从本机写过的副本来（放行前后的文件）。
   - 这个密钥在知识库里有过的，现在的和历史上的都算，不看副本齐不齐。换过新值、还没重新放行时，人把新值手写进了文件，它就是这条连接现在用的密钥，同样归放行管。只有一个版本、副本也齐的不解密；设备名单变过、只是重新加密的也要解开比一次，看密文分不出换没换值。这台设备加进来以前的旧版本本来就解不开，跳过。
   - 放行写进过这个文件的其他密钥，不管当时是哪条连接、哪个落点。生效清单的 `released_secrets` 按实际文件记着它们的编号，不记值和摘要；文件按真实路径认，目录改了名就按目录的编号（inode）认，换到新目录的落点把记录也带过去；旧名字又被建出来时，记录认原来那个目录，不认新建的。知识库里已经没有的、解不开的，按「说不准」算。编号默认一直留着，只在两种情况下去掉：Continuo 这次自己把旧密钥从这个文件里写掉（写之前有、写完读回来没有，目录编号也对得上）；或者人用 `secret.revoke` 确认过。文件不在了、暂时挪开、换成干净的一份、人手工删掉，都不去掉，因为原来那份可能再放回来。文件里剩下的是人自己原来就写着的同样内容时也留着，收回一次才去掉。退回接管（或撤回一次写入）把文件放回了原来的样子、里面又没有 Continuo 管的连接时，放回来的内容里要是有同样的密钥，可能是人自己原来写的，但 Continuo 不替人下结论：照样算放行过的，不让新落点来读；`secret.list` 写明是哪一行、可能是人自己的，由人用 `secret.revoke` 确认。确认框问的就是这件事，确认以后只去掉记录，不改文件，以后不再提醒；不是自己的，先删掉那几行里的再收回。同一个文件里还有别处的一份时，先删掉那一份，再确认剩下的。确认框写明是哪个文件：原来那个目录找得到（落点读的目录，或者原处旁边改了名的）就查它，里面还有放行过的密钥就不能了结，先删掉再收回；找不到就写明只找了这两处、别处没有找，自己挪走的先去那里删掉，再由人确认；确认了就算了结。退回一次写入、退回接管都保留两边的记录，只去掉这次真正写掉的。以前的版本没有这份记录，放行过的文件都按「说不准」算，人看一次就了结。
   - 这台电脑上存好、还没发布的新值（`secret.set` 以后、`secret.publish` 以前），规则和知识库里的值一样。它太短或太常见、到处都找得到时，照样挡，但写明是新值的原因，换一个就好；这时别的设置里同样的内容不当成密钥去换；重建过本机的密钥记录（§12.36），它就没有了，也就认不出来。
5. 知识库里有过几个版本、或者存了新值还没发布，现在又解不开：找到的照常处理，没找到的按「说不准」算，不说没有。副本不全、知识库也解不开，又有放行记录，同样是「说不准」。

有一处还在，或者说不准：

- 新读者先不让进，应用、接受、接管、换布局都一样，返回 `external_change` 或 `blocked`，`message` 写明哪个文件的哪条连接、第几行，怎么改回去、收回或删掉；`details` 有 `entry`、`lines`，能用 `secret.revoke` 收回时 `next` 是它。只挡这一个新读者，已有的落点照常更新。
- 连接本身没动、只是别处另有一份（例如注释里）时，状态还是 `granted`，但收不干净：新读者同样先不让进，`secret.revoke` 返回 `value_remains`，写明是第几行。
- 放行的依据跟着密钥留着：连接移出了布局或组合，只要文件里可能还有密钥，生效清单里的 `released` 就不删，密钥没了才删。`secret.list` 和 `local.status.left` 也一直提示到那时候。

几种要知道的情况：

- 注释里的不算人自己的，放行以前就在也一样：注释没有名字，认不出是不是同一处。
- 手写的新值：只换了密钥、这一条别的都没动时，可以直接 `secret.grant` 重新放行，不用先改回去，确认框写明第几行是手写的、放行以后用知识库里现在的值。连这一条的别的内容也改了，照旧返回 `native_changed`，写明把别的改动改回去，密钥不用改。手写的是还没发布的新值时，状态写「第 N 行有这个密钥存好、还没发布的新值」，先发布再重新放行；没发布就放行，写进去的是知识库里现在的值，确认框写明。旧值不动、新值另写了一处的，也可以直接重新放行，另写的那一处还在，新读者照样先不让进。
- 连接里已经换回密钥的名字、值抄在别的设置里：可以直接重新放行，确认框写明第几行另有一份、放行不动它。
- 连接从文件里拿掉、另抄的一份还在：拿掉以前的确认里写明第几行另有一份；拿掉以后，状态写这一条已经拿掉、第几行还有，删掉那一份或者收回放行都可以。
- 哪一处是人自己的，看第一次放行以前的副本。放行以后才写进去的，再放行一次也不会变成人自己的。
- 收回干净以后（Continuo 写过的文件里，这个密钥只剩人自己那一处，或者一处都没有），人又自己写进别的设置里的，算人自己的。
- 副本不在了，就不知道哪一处是人自己原来的：连接以外的每一处都先挡住，`message` 写明分不清，也不会替人去改那一处。
- 只丢了较早的一份副本，知识库也解不开时，那一份里写过的旧密钥不知道是什么。在文件里找不到已知的几个，也按「说不准」算，不写「已经没有」。
- 没有落点在用的那一处（落点移出了、换了目录、`unmanage` 了），提示写明可以直接收回，带着 `target` 和 `entry` 的值；和 Continuo 写进去的一样时，也写明可以连整条一起移除（`local.apply`）。同一个落点新旧两处都有时，先收旧的那一处。
- 查不了（说不准）时的出路是 `secret.revoke`：人自己确认删干净以后，只取消记录。
- 只写了变量名（`${NAME}`）的不算密钥。
- 人把密钥拆成两段分开写，找不出来（§9）。

**接口变化**

- `secret.list` 的 `uses[].with`、`uses[].manual_steps`、`status: lapsed`，和新操作 `secret.revoke`，见 §12.15。
- `local.status` 的 `targets[]` 多一个 `manual_steps`：字符串数组，写明这个落点的哪个文件要先手工改（「同一张表里有重复的名字」「这一段的写法认不出来」），以及哪条连接的密钥还在文件里、怎么处理（和 `secret.list` 的同一句）。可以直接显示，没有就是空数组。`local.plan` 的 `manual_steps` 和 `left[].manual_steps` 里也有。
- `secret.grant` 加可选参数 `entry`（连接的 ID），成功时多返回 `entry` 和 `targets`：放行的是哪条连接，放行后都能用它的落点。只读这个文件、没有这条连接的落点不在 `targets` 里，看 `secret.list` 的 `with`。
- 同一个落点里几条连接用同一个密钥（例如同一个令牌给测试和线上两个服务用）：一条一条放行，每条各自确认、各自记录，没有一次全放。`secret.list` 的 `uses` 每条连接一行，放行时把那一行的 `entry` 带上。没带又有多条时返回 `blocked`、`reason: ambiguous_route`，`details.entries` 列出是哪几条；只有一条时可以不带。同一条连接把一个密钥用在几个地方（例如两个请求头），算一次放行，确认摘要里都列出来。
- 一条连接几处用同一个密钥（例如两个请求头）：一起确认、一起放行。确认摘要里每一处都列出来，写密钥的和只写环境变量名的分开写。以后多一处、少一处或者换了位置，都要重新放行。只认请求头、环境变量和地址里的整个参数值；有一处在程序参数、地址的其他部分或别的字段里，整条连接都不放行。
- `secret.grant` 返回 `blocked` 时，`details.reason` 除了原有的，还有：

| `reason` | 其他字段 |
|---|---|
| `readers_differ` | `targets` 是共用这一处的落点；`differs` 是字符串数组，每项一个设置，例如「命令：codex 是 …，codex/work 是 …」，可以直接显示 |
| `program_not_mapped` | `command` 是 `programs.toml` 里没有的命令名，`target` 是缺它的落点。每个落点各写一张表，例如 `[programs."codex/work"]` |
| `native_changed`、`no_route` | 带 `for`、`entry`、`why`、`next`，见 §12.43 |
| 其他原有原因 | 共用的一处多一个 `targets`；是某个落点判断不了造成的，`target` 写明是哪个 |
| `secret_too_common` | `path`、`entry`。密钥和这份文件里别的文字分不清：太短（不到 8 个字符）又正好和别处的文字一样，或者就是连接里别的文字的一部分（例如 `Authorization`、变量名）。短本身不拒绝，分得清就能放行。`message` 可以直接显示：换一个密钥再放行 |

**放行记录**（`grants.json`，本机状态）：改成按「一处」记，每处有读者名单和已放行的密钥位置，都只有摘要。旧格式的记录不知道读者是谁，按没放行处理，升级后要重新放行一次；文件里已有的值不动，显示成 `lapsed`。布局文件的改动只算和这个落点有关的部分，所以减掉一个 profile 不影响其他落点。换到另一个布局或改连接本身，仍要重新放行，和以前一样。

组合（`sets/`）只算和这个落点的这条连接有关的部分：

- 要重新放行的：共用组合或这个落点自己的组合里，这条连接列没列、只给哪些 agent（`only`）变了；换成由另一个组合列它，或者两个组合都列了它；换了共用组合。中间改走又改回来的也算，没有进程在看的时候改的也算。
- 不影响的：笔记、技能、别的连接进出组合，改标题，以及这个落点不用的组合。
- 拿不准的算有关：连接里写了 `${skill_dir:…}` 的，组合里的技能也算（这种连接现在还放行不了）；读不懂的组合整个算。
- 别的落点新得到这条连接、别的连接也用这个密钥、连接换了地址，都各自单独放行，不沿用。
- 会多失效一次的：另一台电脑很久没同步，在旧版本上写了东西再推上来，而那个旧版本早于最近一次关于这条连接的改动。合并的提交和它旧的那一边说法不同，也算改过，所以哪怕它只加了一篇笔记，这条连接的放行也会失效一次。它在 `again` 里，`because` 是 `library`，可以和别的一起重新放行。同一台电脑以后再推，不会反复。

以前的版本把放行绑在整个 `sets/` 上，加一条普通笔记也会让所有放行失效。那样写下的记录不转换，和更早的旧格式一样按没放行处理：升级后显示成 `lapsed`，`alone` 里的原因是 `no_record`，每处单独放行一次。文件里已有的值不动，同步和别的操作照常。

每处另记上次放行依据的几样东西各自的摘要（`was`）：设备名单、本机身份和远端、布局、程序、连接、agent 版本、有关的提交、密文。放行失效以后它还在，只用来说出哪里变了、能不能和别的一起重新放行（`secret.grant_again`，§12.15），不算放行。落点退回以后，只要它还在布局里，这几样也留着，再接管时认得出以前放行过。没有一个是密钥值的摘要：短的值能从摘要猜出来。以前写的记录没有它，密钥还在文件里的第一次要单独放行。

这份记录丢了或者坏了，以前放行过的都显示成 `lapsed`，可以重新放行，也可以收回：从这次操作起重新记，坏的那份另存为同一目录下的 `grants.damaged-<摘要前 12 位>.json`（仅本人可读），确认框写明。那个位置不是普通文件（例如被换成了目录）时不动它：收回照常，放行返回 `blocked`、`reason: grant_ledger`，写明先把它移走。

撤回「接受换地址」以后，连接钉在以前的地址上，这时放行不了：返回的 `manual_steps` 第一步是先让这条连接恢复跟随（`sync.unpin`），再重新放行。

**其他操作**：接管、应用、换布局、撤除、回滚、退回接管都按读者名单处理，共用的连接只写一次、删一次。查的时候发现再次接管会把已放行的密钥全部换回密钥名，和几个读者无关；现在和 `local.apply` 一样保留。

**用例**：`v2_sync_wiring` 的 `grant_shared`：七个落点、一条 HTTP 和一条本地命令的连接，都带密钥，导入、接管和放行走真实服务。没有这条连接的新读者、失效以后的显示和收回、回滚一次放行，在 `grant_shared::taken_back`；随机手改（改名、挪位置、复制、注释、转义、换引号、写进地址、删一份改一份、写坏文件、删掉副本，混着来）在 `grant_shared::by_hand`：每一步都只看文件原文判断，还有密钥时没放行过的新读者进不来、状态不是 `pending`、没有地方说「已经没有」，没有了新读者就能进来；知识库里换过值、人抢先手写新值的（TOML、JSON、YAML 各一遍，原地改、改完再改名、旧值不动另写一处，副本在和不在），以及换过值又解不开的，在 `grant_shared::new_value`；太短、太常见的密钥和一个包含另一个的，在 `grant_shared::alike`；手改过的连接（改地址、改程序、改名字、注释里另有一份，各走一遍应用、接管、换布局、接受、收回）、不再管理和留在原处的、记录丢了、写到一半进程被杀，在 `grant_shared::edited`；一起重新放行（换名单、换新值、同一个文件两处、确认时又变了、一处写不了、别人中间改了文件、写到一半断电、每种原因、每种要单独放行的），在 `grant_shared::again`。

### 12.33 写配置只改那一项

放行、放行后再次写入、回滚、收回，以前会把整个 `~/.claude.json` 重新排版、按字母重排键。现在所有写入都走 `transforms::structured::apply`，JSON 也只替换那一项的字节；agent 自己重排过文件、内容没变时，不写。TOML 和 YAML 本来就只改那一项，补了一处：TOML 文件里混用两种换行时，每行保留自己的换行。YAML 的键名加了引号或用了转义，也认得出是同一个，原地改。没改的一种情况：键名写成 `? 名字`，改它的值时找不到原来的位置，仍会重写 `mcp_servers` 这一张表，内容不丢；删除时照旧拒绝（§12.21）。

YAML 写之前和写之后都重新解析：同一张表里有两个同样的名字（不管怎么写，也不管是不是要改的那一条），就不写，返回 `blocked`、`reason: duplicate_key`，说明打开哪个文件、只留下哪一条；写完以后目标那一条不是新内容（例如表名本身写成 `? mcp_servers`），也不写，`reason: unusual_format`，说明把哪一段改成普通写法。放行、收回、撤除、应用和接管都走这个检查，一个文件不行不影响别的文件。收回以后还要在要写的内容里找一遍密钥，找得到就不写（`value_remains`）；写入器写完再读回来核对字节。

**用例**：`v2_b5_structured` 的 `writing_a_connection_leaves_every_other_byte_alone`、`a_yaml_name_is_found_however_it_is_spelled`、`a_yaml_table_with_one_name_twice_is_not_written`，`v2_sync_wiring` 的 `a_release_and_its_rollback_change_nothing_but_the_connection`。

### 12.34 两个配置根共用一个技能目录（`m1-shared-skills`）

`~/.claude-personal/skills -> ~/.claude/skills` 这样的链接，现在当成同一个目录处理（core-model 6.4）。写到链接后面的内容，一律走真实目录那条路径，「不顺着链接写」的检查没有放松。没有新操作、新参数。

**只认这一种**，差一条都不认：

- 链接就是技能目录本身，属于当前用户，直接指向同一家 agent 另一个配置根的技能目录。
- 那个目录是真目录，属于当前用户，别的用户不能写，上层也没有别的链接。
- 两个根都在家目录第一层，是清单认得的配置根（默认根和 `detect.siblings`，也就是 `local.scan` 会列的那些）。放在别处的根不认。

链接的链接、指到根以外、指到技能目录下级，都拒绝。写法绕经别的链接的（`../hop/../.claude/skills`，而 `hop` 是链接）、经过不存在的目录的，也不认，两种的 `reason` 分开说：认不认和写入前的核对用同一个判断（`DirLink::of`），写入会拒绝的一开始就不认。技能目录里面的单个链接、指令和 MCP 配置文件的链接，规则没变。Codex 的 `~/.agents/skills` 和 profile 也没变。

**`local.scan`** 的实例多三个字段，没有就不出现：

```json
{"agent": "claude-code", "home": "/Users/me/.claude-personal",
 "skills_home": "/Users/me/.claude", "skills_with": ["/Users/me/.claude"],
 "refused": {"path": "~/.claude-odd/skills", "reason": "它指向的目录不存在"}}
```

- `skills_with`：还有哪些根读同一个技能目录，两边都有这一项。
- `skills_home`：技能目录真正在哪个根里，只有带链接的那个有。
- `refused`：这个根现在导入不了，和上面两项不会同时出现。

**一个来源不认，只挡它自己**　`import.batch_preview` 遇到 `out_of_scope` 不再整批失败（不只是链接，超出允许范围的都这样）：

```json
{"sources": [{"agent": "claude-code", "root": "~/.claude", "shares_skills": ["~/.claude-personal"], "...": "..."},
             {"agent": "claude-code", "root": "~/.claude-personal", "shares_skills": ["~/.claude"], "skills_of": "~/.claude", "...": "..."}],
 "refused": [{"source": 2, "agent": "claude-code", "root": "~/.claude-odd", "native_profile": null,
              "path": "~/.claude-odd/skills", "reason": "它指向的目录不存在"}]}
```

- `source` 是它在请求里排第几个，从 0 数。`sources` 只有读了的，顺序不变，所以要先去掉 `refused` 再按位置对应。
- `refused` 进预览摘要；确认框里每个写一行。全部都不认时，整个操作报第一个的 `out_of_scope`。
- 指到旧 `~/.continuo` 的 `legacy_path_refused` 不算在内，照旧整批拒绝。
- 只勾带链接的那个根、布局里又没有真实目录那个根时，可以导入，确认框里说明要把那个也加进来才会写。

**归属和读者**　真实目录里的每个技能只登记一次，路径是真实路径，读它的落点都在 `readers` 里。一个落点离开布局、退回接管或回滚，另一个还在读的就留着，只从读者里去掉自己。只给一个人格的技能会被另一个根读到，走现有的「可见范围会扩大」确认。

**预览和确认**　变更集多一个 `links`，只在真的往链接后面写时才有。每条记着链接的路径和文字、真实目录的路径、设备号和文件号。它是预览摘要和确认绑定的一部分，回执和写入日志里也有。`local.plan` 的 `manual_steps` 和各个确认框会说「…是指向…的链接：技能写在…里，两边都会读到，链接本身不动」。

**核对**　写入器拿到锁以后、写第一个文件之前，再看一遍每条链接和目录：

| 情况 | 结果 |
|---|---|
| 确认后、写入前，链接改了、换成了目录，或真实目录换成了另一个 | `plan_changed`，什么都不写。接管和整批退回有自己的核对，先报 `blocked` 或 `confirmation_stale`，也什么都不写 |
| 写到一半中断，恢复时链接已经指向别处，或真实目录换了 | 恢复停住（`blocked`），列出路径，不碰里面的文件。改回来再恢复就能完成 |
| 要回滚的那次写入经过一条链接，现在它不指向那里了 | `blocked`，`reason` 说先改回原来的样子 |
| 整批退回时链接已经不在，或指到别处 | 照常退回：文件都在真实目录里，用不到链接 |
| 要回滚的那次写入经过一个目录，现在它是一个链接 | `out_of_scope`，正文和 `details` 的 `path`、`reason` 写明是哪个目录：「把原来的目录放回来，再恢复一次」 |
| 整批退回时，一个落点自己的技能目录已经换成链接，不管那个目录原来是谁建的、链接指到哪里 | 看不到的都列进 `external_conflicts`：链接、它后面的每个技能（副本装的是每个文件）、接管以后才装的技能。放进 `keep` 就能退：它们不读不写，归属记录留着，其余照常还原；不会算成「已经是接管前的样子」。留着的记录在 `local.status.left` 里列出，不挡别的落点（§12.21） |
| 整批退回时，一个技能目录已经换成别的内容 | 只列这个目录，放进 `keep` 就整个留着，接管前的文件不会补进去。里面和接管前逐项一样的，算已经还原 |

**之后链接变了**　落点认的是批准时的那个技能目录。变了就停下这个落点，不跟过去，也不动原来那边：

- `local.plan`、`local.apply` 报错，`local.status` 把它放进 `unavailable`，`error.details` 带 `path` 和 `reason`（中文，可以直接显示）。链接不认了是 `out_of_scope`；认，但不是批准时那个目录，是 `blocked`。
- `sync.run` 和知识库提交后的那一轮跳过整个落点，别的落点照常。它不再算那个目录的写者和读者，所以别的落点更新时不用等它。这期间来的改动在 `sync.held` 里是 `pause`，`effects` 写着原因，不能接受，也不会列成「移除」。
- 恢复原样，下一轮就继续。这期间共用的技能要是改过，会再问一次「可见范围会扩大」。共用的技能以真实目录那个落点批准的版本为准，因为目录里就是那一份（`Ledger::share_skills`）。
- 要换成现在这样，把它移出布局，再加回来，再应用一次。共用变独立、独立变共用，都这样走：

  | 变化 | 移出时 | 加回并应用以后 |
  |---|---|---|
  | 原来共用，链接变成真目录或没有了 | `CLAUDE.md` 等照常清掉。只属于它的技能从真实目录里删掉，和另一个落点共用的留着，只去掉它这个读者。这一步用不到链接，所以链接变了也不挡 | 技能装进它自己的目录 |
  | 原来共用，链接指到别处 | 同上，链接指到的地方不看也不动 | 还是不认，`local.apply` 报 `out_of_scope` 和原因；删掉链接或改对以后就能应用 |
  | 原来独立，自己的目录换成了指向另一个根的链接 | `CLAUDE.md` 等照常清掉。原来装的技能现在看不到，不碰，记录留着，在 `local.status.left` 里是 `blocked`，可以选「不再管理这一处」（§12.21） | 成为真实目录的读者。留着的记录不挡任何一步；原来的目录换回来以后，又看得到、能清理，再加回来时同样的内容直接认领 |

- 从没应用过的落点，和整批退回以后还没恢复的落点，本来就要人点一次才写，技能目录换了也不停，直接应用或接管就行。它在原来那个目录里还有记录的，看得到的随这次应用一起移除，看不到的留着，进 `local.status.left`。
- 真实目录自己被换成了链接，也一样停；这时共用它的几个落点都停。被挪走的目录里可能还有指向知识库检出的链接，而且没人会去改它。检出要是会让它读到没批准的内容，就先不前进，别的落点改读 `out/held` 里的副本。

**布局里只有带链接的那个根**　不写，`blocked`，`details` 带 `target`、`path`、`shares` 和 `reason`：「它和 ~/.claude 共用技能目录，把那个也加进布局；停用了的话先启用」。已经两个都在布局里时，先把真实目录那个移出会被拒绝，`details.reason` 在这句后面加上「要把那个移出布局，先移出这个」。

**改接口的地方**

- `Instance` 多 `skills_home`、`skills_with`，由宿主在 `detect` 之后填。适配器用 `Instance::skills_root()` 得到技能要写在哪个根，清单里技能的路径模板也按它展开。
- `Changeset` 多 `links: Vec<DirLink>`，空的不写出来，以前的回执和日志照样能读。自己拼 `Changeset` 的地方，用 `AdapterHost::links(实例, &changes)` 填。
- `AdapterHost::own_skills(&instance, guard)` 判断一个实例的技能目录认不认。
- `AdapterHost::left_skills(&批准时的实例)`：它批准时用的技能目录现在不是那一个了，就返回那个目录，否则是 `None`。不往里读。
- `AdapterHost::links` 用在要写入的落点上，链接变了报 `plan_changed`。离开的落点用 `links_left`：链接还在就一样绑定和核对，已经指到别处就不带，因为要清理的都在真实目录里。同步里接受移除和整批退回用的是它。
- 服务层只有两处判断：`targets::skills_place`（能不能写，不能就带 `path` 和 `reason` 报错）和 `targets::unplaced`（从错误里取出给人看的那一句）。别的「技能目录现在写不了」也从这两处走，报错带上这两个字段，就会只停那一个落点，进 `local.status.unavailable` 和 `sync.held` 的 `pause`。
- 批准过的落点，技能目录换了就停下来说明原因，不跟着写。整批退回以后又单独应用过的一样；退回后还没应用的不管，人从现在的样子重新开始。
- `Landing::moved_to` 把 `skills_home` 算进去：技能目录换了就是换了地方，原来那个地方照 §12.21 留在生效清单的 `left` 里。同一个根先后用过两个技能目录，记成两处，各管各的路径。
- `takeover::verify::read_among` 读到链接后面的路径时报 `out_of_scope`，不再当成「不在」。`local.status` 查旧工具写回时跳过读不到的那一个文件，已有的报警留着。

**要知道的**

- 备份目录（例如 `~/.claude-old`）里如果也有这样的链接，它也算读者，第一次会多问一次「可见范围会扩大」。
- 先只导入带链接的那个根，技能会归到它那个人格；以后再加 `~/.claude`，不会自动变成共用。

**用例**：`v2_sync_wiring` 的 `takeover_skills::shared`（仿 Mini 目录走完扫描、导入、接管、修改、换布局、整批退回，逐字节比对；一个来源不认；确认期间换了目录；只有带链接的根；之后改了链接；共用变独立的三种和独立变共用，都走到加回后应用成功，再整批退回；带 `keep` 的整批退回。`shared::behind`：Continuo 建的目录换成链接后整批退回，软链装和副本装，指到共用目录和指到根以外，放回来以后改技能、删掉、重新应用；「不再管理」以后放回来，再重新接管；后来才装的技能；人自己建的链接挡在中间；`keep` 的技能目录不多出旧文件；回滚的报错。每一步都把不带参数的读操作调一遍，没有一个因为这个落点整个报错）、`v2_writer` 的 `writer_links`（写入前核对和中断恢复）、`adapter::host::shared` 的单测（认和不认的每一种）；页面在 `wizards.test.tsx` 和 `machine.app.test.tsx`。

### 12.35 确认期间本机的密钥映射或程序变了

以前 `programs.toml` 只在进入操作时读一次。人看着确认框的时候给密钥配上变量名，确认后仍按旧映射把密钥写进 agent 的配置。现在改成拿到锁以后再读，没有新操作、新参数，确认档位不变。

**什么时候读**

- `with_grant_host` 只登记怎么读（`grants::with_host_from`），用到时才读。每次拿到事务锁（`ServiceEnv::lock`）和每一轮开始时（`effective_ops::engine`，前面可能刚等过网络）都把读过的丢掉。同一把锁里只读一次。agent 版本用这次操作已经问到的答案。写入前在拿锁之前再问一遍，拿到锁以后只核对程序文件还是不是同一个，不启动程序（§12.27）。
- 进入操作时仍先检查一遍 `programs.toml` 的格式，坏了就在弹确认之前报 `invalid_format_v1`。

**放行绑定什么**：密钥引用变量名还是写值、变量名、程序的路径和内容、agent 版本，加上 `programs.toml` 和 `local.toml` 整个文件的摘要。所以改了文件里别的落点也要重新确认，这是有意从严。

| 什么时候变 | 结果 |
|---|---|
| 确认期间 | `confirmation_stale`，什么都不写；重新发起，确认框里是现在的情况。变了以后根本不能放行的（例如另一个读者的程序不一样了）也是这个码，原因在重新发起时说 |
| 第二次核对以后、写入之前 | `plan_changed`，什么都不写。这一步核对两个本机文件、知识库和程序内容；agent 版本刚在同一把锁里问过，不再问 |
| 平时 `programs.toml` 坏了或读不到 | 操作报错，已有的放行保留；修好以后照旧有效。agent 没答出版本时也一样保留（`probe_failed`） |

错误只说「放行所依据的内容变了」，不带变量名、变量值、密钥和文件内容。

**其他会写密钥、脚本或 MCP 连接的操作**，逐个查过本机输入是在哪里读的：

| 操作 | 本机输入 | 以前 | 现在 |
|---|---|---|---|
| `secret.grant`、`local.rollback` | 密钥映射、可信程序、agent 版本 | 进入时读一次 | 每次拿锁后重读 |
| `sync.run / resolve / decide / undo_apply` | 同上，用来判断已有的放行还算不算数 | 进入时读一次 | 每次拿锁后、每轮开始前重读 |
| `library.write / delete / rename_id`、`vendor.add`、`vendor.update` 提交后的那一轮 | 同上 | 进入时读一次 | 同上 |
| `layout.select`、`layout.set_vars` 提交后的那一轮 | 同上 | 提交时才读 | 不变 |
| `local.apply`、`local.reclaim`、`local.takeover`、`local.takeover_revert` | `local.toml` 的变量、布局和 `[[targets]]`、agent 版本、现有文件 | 每次 `prepare` 都重读，进绑定 | 不变（agent 版本按 §12.27），补了用例 |
| `import.commit`、`import.batch_commit` | 源文件、`local.toml` | 每次 `prepare` 都重读，进绑定 | 不变 |
| `secret.set / publish / forget`、`library.encrypt`、`device.*`、`recovery.*` | 不写 agent 的配置，不用映射 | 无 | 无 |
| `repo.join` | 自己的两次核对，不写 agent 的配置 | 无 | 无 |

**用例**：`v2_sync_wiring` 的 `grant_inputs`（变量名、程序、版本、`local.toml` 在确认期间变化）；`v2_c3` 的 `what_changes_right_before_the_write_stops_the_release` 和 `the_host_is_read_again_under_every_lock`。

### 12.36 头部读不了的技能只挡它自己（`m1-skill-head`）

`SKILL.md` 开头写成 `description: Use when: folding`（冒号后有空格、没加引号）不是合法的 YAML。Claude Code 能容忍，知识库的格式不允许（format-v1 §5）。以前库里有一个这样的技能，整个布局就算不出来：`local.plan` 报错，同步页把它列成删除。

**怎么算读不了**　`SKILL.md` 不是以两行 `---` 括起头部、头部不是合法 YAML、缺 `name` 或 `description`。原因由服务给出一句话，点名文件和行号，不引用原文（加密的技能也有头部）。

**导入**　`import.batch_preview` 的条目多两个字段：

| 字段 | 含义 |
|---|---|
| `unreadable` | 为什么读不了，如「SKILL.md 第 3 行读不了：…」；读得了时是 `null` |
| `quote` | 给说明加上引号就能读。`{line, before, after}`：第几行、改前、改后。加了也没用的是 `null`，这时 `selectable: false` |

- 其他条目照常导入。
- 选中带 `quote` 的条目时，确认框里逐个写明「说明会加上引号，只改知识库那份」，要在 `choices.<key>` 里带 `quote_description: true`，不带就拒绝整次预览或提交，点名是哪个技能。别的条目带了它也拒绝。
- 加引号只改存进知识库的那份，只动说明那一行，agent 里的原文件不动。原文以后再导入，认得是同一份；接管时也认得，不算冲突。
- `before`、`after` 是人写的内容，MCP 和后台只拿到 `line`。
- 只处理写在一行里、没有加过引号的说明。说明分几行写的，各家怎么读不一致，要自己改。这一行里有「 #」的，分不清后面是说明还是注释，也要自己改，原因里会这样说。看着像含有密钥的行也不给这个选项。第三方技能要和来源一致，只点名哪一行。
- 文件开头有 BOM 的，说明是 BOM，不说「要用两行 ---」。行号按 `\n` 数，和编辑器一致；YAML 另外算换行的 U+0085、U+2028、U+2029 不数。

**库里已经有这样的条目**　可能来自别的电脑，或手工提交。

- 这个技能单独停着，同一个落点的其他条目照常更新。这台电脑装过旧版本的，旧版本留着；没装过的，不写。agent 里原来那份不动，不撤除。
- 每轮同步把它记成等待：`class` 是 `pause`，`reasons` 是 `[{"reason": "unreadable"}]`，`candidate` 非空，`effects[0].detail` 写明技能和行号。不能接受，`sync.decide` 返回同一句原因。改好以后下一轮照常判断。
- `local.plan`、`local.apply`、`local.takeover_preview`、`local.takeover` 不因此报错，`manual_steps` 里说明。
- 用 `${skill_dir:<id>}` 引用它的连接，已经绑定的旧副本照用；还没绑定过的，一起等。别的技能 `requires` 它的，照常安装。
- `local.status` 的 `targets[]` 多 `unreadable: [{id, why}]`（§12.44 又加了几个字段），没有时不写。活跃工作树还停在旧版本时，从等着的条目里取，一样会列出来。
- `library.list`、`library.read` 的技能行多 `unreadable`；`library.compose_preview` 多 `unreadable: [{id, why}]`。
- 这台电脑有落点在用的技能，`library.write`、`library.preview` 拒绝会让它头部变成这样的编辑，`details.targets[]` 带 `skill` 和 `line`。

**限制**

- 头部读不了的技能不能改名：`library.rename_id` 会拒绝，说明是哪一行。先改好那一行，再改名。
- 笔记的头部写错见 §12.44。
- 知识库页只说明原因，没有一键加引号，要自己改那一行。

**用例**：`v2_import_layout` 的 `bad_head`（导入时漏掉一个或加上引号；装过旧版本的留着；没装过的不碰 agent 自己的那份；编辑被拒），`v2_c4_wiring` 的 `a_connection_keeps_the_copy_of_a_skill_that_became_unreadable`，`library::head` 单测。

### 12.37 接管时由人选择跳过用不了的 agent（`m1-skill-head`）

卸载了但配置还在的、找不到程序的、版本认不出的，以前会一直挡住整批接管，只能把配置目录移走。现在默认仍然整批停下并说明原因，但人可以逐个 agent 选「这次先跳过它」。

**哪些能跳过**　问题出在程序上的。这时阻断项带 `may_skip: "<agent>"`：

| `kind` | 情况 |
|---|---|
| `adapter_read_only` | 有配置、找不到程序；程序不能运行；答的不是版本号；版本不受支持 |
| `agent_silent` | 这次没有问到版本。先提示重新预览，也可以跳过 |
| `missing_required_resource` | 程序不在了，只剩默认目录里的配置，布局写的目录里没有它的配置，或者布局里没有它的落点 |

程序能用、只是没运行过、没接进布局、缺变量或在本机停用的，没有 `may_skip`，照旧要先处理。

**怎么选**　`local.takeover_preview` 和 `local.takeover` 多一个参数 `skip: ["codex"]`，两次要一样。

- 选中的 agent 在这台电脑上的落点全部不参加。预览的 `skipped` 里有它，带 `chosen: true`；`detail` 写明是谁、为什么、以后怎么办，也写进确认框。
- 选择和原因都进绑定的范围。只带 `plan` 不带 `skip`，或者原因变了，按 `blocked` 或 `plan_changed` 重新看。
- 只对现在真的挡着的 agent 有效。它又能用了，这个选择不起作用，照常一起接管，那是另一份计划。
- MCP 和后台带 `skip`，一律返回 `needs_local_confirmation`。
- 几个都跳过、没有落点可接的，照旧不能接管。

**跳过以后**

- 它的文件一个字不动。别的 agent 要改的地方它也在读时，返回 `planner_conflict`，不能跳过。`path` 是要写的那个文件，`detail` 写明它读的是哪个文件、指到哪里、和哪个 agent 共用。
- 从没应用或接管过的落点，按「还没有写进这个 agent」处理（§12.31）：后台不写，以后能用了再接管一次。
- 以前接管过、这次跳过的，已经写进去的内容和记录都留着，不变回「还没有写进」。它直接读着知识库文件夹里的内容、而接管会把那份换成新版本时，返回 `planner_conflict`，要先在同步页处理。

**它实际读到哪里**　由 `adapter::onlookers` 算，预览、`local.plan` 和每轮同步用同一份。

- 从它声明会读的每个位置出发（说明文件、会盖过它的文件、人格、技能目录、MCP 配置），逐段沿软链走到真正的文件或目录。多层软链、整个技能目录、单个技能、技能里的单个文件都算，途中经过的每个链接也算；链接指向的文件还不存在时，按它将来的位置算。
- 比的是磁盘上的同一个文件（设备号和 inode），所以硬链接、大小写不同的写法也认得出。
- 只看文件属性、链接和目录列表，不打开任何文件，不进 0.7 的目录。一个 agent 最多看 50000 项，超过了按「说不准」处理：不能跳过，`detail` 写明把哪个目录移出去或清掉里面的依赖包。
- 程序已经删掉、只剩配置的，同样检查，默认目录和布局里写的目录都看。
- 要写的文件本身有硬链接时，不管和谁共用，接管预览和 `local.plan` 都先拒绝，不再等到写入时才报错。

**以后才变成链接的**　这台电脑上这些都算「只在旁边读」：没开始、已退回、停用或停着的落点，和布局里没有的 agent。同步要写的地方被其中一个读到时：

- 相关条目多一个 `visibility_expansion` 效果，写明是谁、经哪个文件读到，等人确认，不自动写。技能的链接不变、只是背后内容换新的，也算。
- 确认过一次（`sync.decide`、`local.apply` 或接管），生效清单的 `told` 记下「谁、经哪个文件、读到哪里」，以后同样的不再问。链接换了指向、撤掉以后又出现，重新问。
- 它的链接直接指进知识库文件夹的（照抄 Continuo 给别人建的技能链接，或说明文件链到 `notes/` 里的文字），见下面「直接读着知识库的」。
- 因为别的原因在等的条目（比如来了脚本），等待列表里同样写明还有谁会读到，说过的也再写；确认框里只要本来就有要确认的事，也一起写上。只剩「说过的人会读到」时不为它单独再问。
- Continuo 自己建的链接不往后跟：指到知识库的，由上面「留下的链接」那一节保证内容不变。算不算自己的，看两样：路径在归属记录里（技能目录被人挪走、原处留了链接的，按 agent 叫它的那个路径找），而且链接现在的内容和记录一致；记录里已经没有内容的（选过「不再管理」），要这个路径最近一次写入的回执当时把它记成了 Continuo 的。退回接管时放回去的是人自己的；退回以后人把链接指回知识库，哪怕和 Continuo 以前建的一字不差，也是人的：不改它，按「留下的链接」留住检出，写明是哪一条。被人改指别处的就是人自己的链接，照上面的规则问。
- 整批退回也会改变它读到的内容：`local.takeover_revert_preview` 的 `summary` 和确认框逐个写明，并进绑定；预览以后才出现这样的链接，返回 `plan_changed`。
- 没有东西要写、也没有条目在等时不检查。同一个 agent 的两个落点本来就共用的位置（Codex 的 `~/.agents/skills`）不算。
- **正在写的 agent 自己链过去的**（Hermes 照常在写，它的技能目录里另有一条人建的链接，指到 Claude Code 的技能）：只点名，不因此多问，也不记进 `told`。普通文字照常直接写。来脚本、换 MCP 地址这类本来就要确认的，`sync.held` 的条目、`sync.decide` 和 `local.apply` 的确认框、`library.preview` 里要确认的落点，都写明它也读得到。接管的确认框同样写，但它现在经过的那条链接这次就会换成自己的，不写。它以后停用、退回了，就按上面「只在旁边读」的规则问。

**直接读着知识库的**　链接指进知识库文件夹时，中间放不下副本，文件夹里是什么它就读到什么。所以它和从那里加载代码的连接一样（§12.17「没决定之前，知识库目录不换」），不管 Continuo 现在写不写它：

- 开着的落点在用的技能和文字，里面有它会读到、又没人确认过的代码时，知识库文件夹停在原来的提交，等决定了再动。别的内容照常更新，落点改读 `out/held` 里的版本。
- 算代码的：技能里除 Markdown 以外的文件、带执行权限的文件（多了、换了、删了、改了权限都算）；`SKILL.md` 开头 `name`、`description` 以外的设置、动态命令、`@路径` 引用。大于 4 MB 或不是文字的，按代码算。
- 只改文字的照常前进。它只在旁边读、又没说过的，照上面的规则问一次，那时它已经读到，条目写「它已经读到新内容，不等这里确认」；文件夹因为别的原因还不能前进的，写「那个文件夹一更新，它就读到新内容」。它在内容到了以后才建链接的，也写「已经读到」。
- 等着的条目和确认框写明是谁、经哪个文件、指到哪里，「那里的代码确认以后才会变，它读到的到时也一起变」。装成副本的落点（Hermes）接受时也写。文件夹还要等别的条目时，接受了的落点先用上，它不跟着变，确认框写「那个文件夹这次不变，它读到的还是现在这一份」。
- 几个落点都有这份内容时，有一个接受过那一版就算决定过，确认框已经写明它也读得到。
- 选了不要的，它也读不到。文件夹从此停在那一版，它连后来的文字更新也收不到，别的落点不受影响；`local.status.held_back` 说明怎么恢复。
- 落点被旧工具写回、先停着的（§12.38），照样算：它还没决定或选了不要的代码，不会因为它停着就让直接读着的 agent 读到。停掉旧工具以前，文件夹有新代码时先停在旧版。这时 `local.status.held_back.next` 先写停掉旧工具、删掉它写的内容，再同步一次；其他情况的说法不变。
- 撤回时文件夹退回接受以前的提交，它跟着退。撤回的只是文字，或者是第一次装的、没有以前的版本可退时，文件夹不动，写的也是「这次不变」。
- 接受或撤回要换文件夹、却会让它读到没确认的代码时（连接和那份技能要用同一个新提交；撤回的那一条后面又接受过别的），返回 `blocked`，什么都不改，`details.holding` 点名是哪一条、谁经哪个文件读着。先决定或先撤回那一条，或者把那条链接移开，再来一次。
- 在这台电脑上导入新技能也一样停。导入的来源目录这时还是 agent 自己的，所以直接接受会被拒（`blocked`），再接管又要先把等着的决定完。被拒时 `details.next` 和 `details.holding` 写明走得通的两条路，带具体路径：把来源目录移开再接受；或者先移开那条链接，同步一次，再接管一次。
- 看不完、说不准它读不读的（见上，超过 50000 项），按会读到算，写「说不准」。
- 它的链接从来不改。链接移开或改指别处以后，下一轮同步就照常前进。

**限制**

- 只认文件系统上的共用。跳过的 agent 在自己的说明文件里用 `@路径` 引用别人的文件，不在内。
- 直接读着知识库的：没有落点在用的内容没有条目可以决定，不会停，也不会提示。比如它的整个技能目录链到 `skills/`，库里来了一个没装给任何人的技能，它马上读到，脚本也在内。人自己在知识库文件夹里改的文件，它也马上读到。

**用例**：`v2_import_layout` 的 `looking_on`（同一个文件、同一份技能、只剩配置、后来才变成链接、单独应用；`straight`：直接读着知识库的，脚本和动态命令等确认、在这台电脑导入的也等、只改文字的照常、不要、撤回、装成副本、两个落点只收一个、和连接用同一份代码；`moved`：目录挪走或链接改指别人以后，该问的问、不该问的不问，只停那一处，链接换几种写法也一样；`open`：正在写的 agent 自己链过去的，只点名不多问），`adapter::onlookers` 单测，`not_installed`（`the_person_may_go_on_without_…`、`which_blockers_may_be_passed_over`、`what_an_agent_got_earlier_stays_…`）。

### 12.38 每个落点的状态，和共用一个位置的落点（`m1-not-started`）

「现在能不能写这个落点」只有一个答案：`effective::standing::Standing::of`。状态的每次变化都在 `effective/standing.rs`（退回在 `takeover::store::give_back`），别处只调用。

**五种状态**

| 状态 | 是什么 | 记在哪里 |
|---|---|---|
| 没开始 | 这台电脑上没有人应用或接管过它 | 生效清单的 `started` 里没有它 |
| 已开始 | 人应用或接管成功过，以后按应用规则自动更新 | `started` 有它 |
| 已退回 | 整批退回时还给了人，之后没有再应用 | 接管状态的 `given_back` 有它，并且生效清单的 `resumed` 没说这次退回已经结束 |
| 被旧工具写回 | 接管过的文件里又出现了旧工具的标记（§12.16「旧工具写回的报警」） | 接管状态的 `paused_targets`；标记没了就回到已开始 |
| 记录不见 | 接管过的痕迹还在（清单、回执、备份任一处），`state/takeover/state.json` 却没有了 | 不记，每次现查；全机一起停 |

「等决定」（`held`）和「保持不变」（`pins`）是条目的状态，只有已开始的落点才有。要写的位置上有 agent 自己的内容时，那一条也在这两个状态里：先等决定，人选了不要就是保持不变（§12.40）。文件归谁（`Ownership`）从写入回执算出来，不参与判断能不能写。

**每种操作以后**　空格是不变，也不写它的文件。

| 操作 | 没开始 | 已开始 | 已退回 |
|---|---|---|---|
| `local.apply` 成功 | → 已开始 | 已开始 | → 已开始，`resumed` 记下结束了哪一次退回 |
| `local.takeover` 成功 | → 已开始 | 已开始 | → 已开始，同上 |
| `local.takeover_revert` 成功（这一批里的） | → 已退回 | → 已退回；前一次接管还有效的仍是已开始，放回去的那几处等决定（§12.40） | |
| `local.takeover_revert` 后面还有没退的接管 | 拒绝 | 拒绝，先退后来那次 | 拒绝 |
| `local.rollback` 退掉让它开始的那次应用 | 拒绝 | → 应用以前的状态：没开始或已退回；等决定、保持不变的一起清掉 | 拒绝 |
| 其他回滚、`sync.undo_apply` | 拒绝 | 已开始，全部条目都撤回了也是；被撤回的条目变成保持不变 | 拒绝 |
| `sync.decide`、`sync.unpin` | 拒绝 | 已开始，只动条目 | 拒绝 |
| `sync.run`、`library.*`、`import.*`、`layout.select`、`layout.set_vars` | 跳过 | 已开始，按规则写或等决定 | 跳过 |
| `secret.grant` | 只记下，不写 | 写进文件 | 只记下，不写 |
| `secret.revoke` | 取消记下的 | 从文件里拿掉 | 取消记下的 |
| 布局去掉它 | 清单里拿掉 | 移除等人决定；接受以后清单和 `started` 里都拿掉，以后再加回来是没开始 | 清单里拿掉，退回记录留着 |
| 布局给同一个地方换编号 | 没开始 | 已开始；新编号下一条都没批准过时，可以逐条接受，也可以直接应用，确认整个落点 | 已退回 |
| `local.reclaim`，处理落点离开时留下的内容（§12.21） | 不变，可以做 | 不变 | 不变，可以做 |

- 已开始、没开始、已退回的变化都和文件在同一次写入事务里，失败、中断、回滚都一起回去。唯一的例外是退回：`given_back` 早于写第一个文件存盘（§12.29）。
- 记录不见时一个落点都不写，同步照常取回、推送，`sync.run.apply.takeover_lost` 和 `local.status.takeover.lost` 为真。两条出路：从备份放回这个文件；或者重新接管，不在这一批里的落点按已退回处理。
- 接管写的那条应用记录不能单独撤回：接管还动过记录里没有的内容（去掉的原文、换掉的目录），只撤条目会两边都没有。`sync.undo_apply` 返回 `blocked`、`details.reason = "takeover_record"`，`sync.held.records` 的那一行带 `batch`，要用 `local.takeover_revert` 整批退回。
- 被旧工具写回的，操作以后的变化和已开始的一样，只是除了 `local.apply`、`local.reclaim`、接管、整批退回，别的都拒绝或跳过它。
- 拒绝写入时 `details.reason` 是 `given_back`、`not_started`、`written_back` 或 `takeover_lost`。
- 回滚看的是那次应用涉及的每个落点，不看有没有文件要改：有一个不是已开始，就拒绝，`local.receipts` 也不列它。`local.receipts`、`local.rollback_preview` 的 `targets` 是那次应用写的落点。
- 不改文件、只改记录的回滚也是决定，后面的同步按记录写。它带一条 `layout_change`，要在本机确认；让落点回到没开始或已退回的也一样。
- 几个落点共用文件时，`local.rollback {"target": "codex"}` 退的是最近一次写过这个文件的应用，可能是 `codex/work` 的。这时摘要和影响都写明退的是哪个落点，并且要在本机确认。
- `sync.undo_apply` 带 `revert_repository` 时，还原的提交马上在本机走一轮，结果在 `apply`（失败时是 `apply.error`），不用先同步才能看状态。

**写入前再问一次**　`Writer::apply` 自己也查：要改的区域没有一个已开始的读者，就拒绝。只记账的写入同样要查：给没开始、已退回的落点登记它没有的内容或归属，或者让它变成已开始，都拒绝。拿掉记录、导入时登记一个空落点，不算。只有 `TxLock::by_hand` 的写入不查，它只给 `local.apply`、`local.takeover`、`local.takeover_revert`。所以以后新加的操作忘了问，也写不进去。例外有两个：

- 指向检出的链接改指同一内容的固定副本，agent 读到的不变。
- 落点离开时留下的内容（生效清单的 `left`，§12.21）。落点已经不在了，或者又加回来、还没应用，留下的那些仍可以拿走，只有 `local.apply` 和 `local.reclaim` 会这样做，都要确认。落点不在布局里时，回滚可以把拿走的放回去，还是算留下的内容，不算开始；这种回滚按布局变化要本机确认，纯文字也一样。

**以前的版本留下的坏记录**　以前后台能回滚一次没改文件的应用，把已退回落点的旧内容又记回清单，之后每次同步都整轮失败。现在同步跳过它：没开始、已退回的落点，只有还在原处、和记录一样的链接会改指固定副本，别的一律不写。升级以后第一轮就恢复，不用人做什么。

**几个落点共用一个位置**　Codex 的几个配置共用一个 `AGENTS.md` 和一个技能目录，那里只放得下一份内容。

- `local.plan`、`local.apply` 要改这样的位置时，拿其他已开始的落点批准的内容，和写完以后的内容直接比（`service/beside.rs`）。不一样、包括少了一条，就 `blocked`，什么都不写。不看它在哪张单子上。
- `sync.status.disagreeing` 列出已经对不上的落点（以前的版本留下的）。这时别的文件照常更新，对不上的那一处不动，`sync.run` 不再整轮失败。没有就不出现这一项。

两处用同样的元素，`local.apply` 的放在 `details.beside`：

```json
{"target": "codex", "path": "~/.codex/AGENTS.md", "items": ["codex:always:extra"], "why": "waiting", "next": "…"}
```

| `why` | 意思 | 怎么走通 |
|---|---|---|
| `waiting` | 它有改动在等决定 | `sync.decide` 接受 |
| `kept` | 人选过保持不变 | `sync.unpin`，`sync.run`，在 `sync.held` 里就接受。`next` 带着能照抄的命令 |
| `behind` | 它还没跟上知识库 | `sync.run`，在 `sync.held` 里就接受 |
| `layout` | 布局本来就给两边不同的内容 | 布局里改成一样，或停用一个，再 `sync.run` |

**放行密钥**　没开始、已退回的落点也能放行，只记下来，应用或接管时一起写（§12.43）。应用不等放行，没放行的连接先待配置，其他内容照常写。

**固定副本被改过**　退回时留的固定副本（§12.29）是人的，改了不会进知识库。

- `local.status.takeover.edited_copies`：`[{link, copy, files}]`，没有就是空的。`.DS_Store` 不算改动，缺了文件会补齐。
- 再次整批退回时，预览的 `edited_copies` 列出同样的内容，没选之前 `ready: false`。选择用参数 `copies: {"<链接路径>": "edited" | "original"}`：留着现在的，或换回原来的（另建一份，改过的那份留在原处）。选择进绑定和确认摘要，只影响这一个链接，其他文件照常退。`local.takeover_revert` 没有选就返回 `blocked`，同样带 `edited_copies`。

**用例**：`v2_import_layout` 的 `standing`（目录里每个会写的操作，由每种调用者对没开始和已退回的落点各试一遍，新加的操作没写进 `tries` 就失败；写入器自己拒绝；记录不见；回滚回到已退回；清掉旧决定）、`beside`（每种 `why` 照提示走到底；已经卡住的库）、`walk`（固定种子的随机操作序列，三个落点、其中两个共用文件；每一步之后，在当时的样子上再试跑一轮没人看着的同步，必须能走完，然后复原；失败时打印走过的每一步，`CONTINUO_WALK=种子` 可以换别的种子）、`given_back::an_edited_copy…`、`repeats`、`written_back`（旧工具写回：停着、清掉以后自己恢复；人自己应用时写明工具；改坏的一处还原；共用文件的一起停；笔记、技能、连接里本来就有旧标记的不停），`v2_sync_wiring::a_secret_is_released_after_the_landing_is_applied`。

### 12.39 写到一半被打断以后（`m1-not-started`）

应用、回滚、同步写入、接管、整批退回都经过同一个写入器，写第一个文件以前日志已经落盘。被打断以后分两种：

- **写过的文件没有别的程序改过**：下一次改动或 `sync.run` 自己收尾，不用人管。全写完了就补上记录，没写完就恢复成写入以前。还没写到的文件被别人改了，原样留着，不影响收尾（§12.16）；收尾途中又断一次也记得它，不会因此来问人。接管和整批退回也这样：中断的接管整个撤掉，这一批没有要退回的；中断的退回恢复成还接管着的样子，再退回时那个文件列在 `external_conflicts`，由人选。当场失败时，错误的 `details` 是 `rolled_back: true` 加 `kept`。
- **写过的（或分不出写没写过的）文件又被改了，或者写到一半的目录被挪走、换掉**：自动的那一步什么都不动，等人决定。所有会改动文件的操作返回 `journal_pending`，`details.next` 指出用哪个操作。停下的是接管或退回时，`details.status` 是「接管未完成」或「退回未完成」。

一次写入的回执已经落盘、只差删掉日志时，后来的改动是普通的手改，不算第二种。

接管和整批退回也一样：切换的回执写着已完成，就按已完成收尾，不再看文件。接管补记这一批并标成在用，整批照样能退回，旧工具写回来照样报警；退回就算退完。回执以后有人改过文件，按普通的手改处理。

接管或退回没做成、正在自己复原时又被打断，同样自己收尾：

- 切换的回执写着已退回，就按已退回收尾。接管没做成的，这一批标成已退回、旧入口恢复；退回没做成的，接管照旧在用，可以再退。
- 还没有这份回执，但文件都已经写回去了（写入回执里有一份 `reverts` 指着那次写入），只把剩下的检出和记录补完，不再撤第二遍，也不说「有外部改动」。这时真有文件被改过，只列那一个。
- 批次已经标成「退回未完成」、上一次的切换记录还留着，再退一次会先收掉它：有回执照回执写的结果，没有才看那次写入还算不算数。收到一半又断，下次接着收。

收尾只读这一次自己的那份切换回执（按编号认，编号不同的切换记录不碰）。别的旧回执坏了不挡；自己的坏了就停下，什么都不动，报错写出文件名，放回完好的那一份就能接着收。

| 停下来的是 | 在哪里看 | 用什么收 |
|---|---|---|
| 接管或整批退回，备份已经建好 | `local.status.takeover.revert_incomplete`，`local.takeover_revert_preview` | `local.takeover_revert`，改过的文件放进 `keep` 或 `restore` |
| 其他写入 | `local.status` 返回 `journal_pending`，`details.interrupted`；`local.recover_preview` | `local.recover` |

**只读的两个预览**　不恢复、不改任何文件，按「如果已经恢复」的样子算。

- `local.takeover_revert_preview`：上次已经写回去的在 `already_restored`，还没写的在 `restore_paths`，被改过的在 `external_conflicts`，确认以后要先恢复的在 `taken_back`。每个改过的文件都放进 `keep`（留现在的）或 `restore`（换回接管前的）才 `ready`。上次选了 `restore`、写到一半又停了的文件，会再问一次。确认以后才真正收掉那次中断，再重新算一遍计划、和确认过的绑定核对，然后写剩下的。
- `local.recover_preview`（RA）：

```json
{"method": "local.apply", "complete": false, "moved": [], "plan": "<sha256>", "effects": [], "summary": ["…"],
 "files": [{"path": "<家目录>/.claude/CLAUDE.md", "state": "written"}]}
```

| `state` | 意思 | 确认以后 |
|---|---|---|
| `written` | 已经写了 | 恢复成写入以前 |
| `changed` | 被别的程序改过，或者它所在的目录不在原处 | 按现在的样子留着，以后是普通的手改 |
| `not_written` | 还没写到 | 不动 |

  `complete` 为真时文件都写好了，只补记录。没有中断时只有 `{"files": []}`；中断的是接管或退回时另有 `batch`、`paths`（之后被改过、要选留着还是换回的文件）、`restorable`（其中能换回的）、`edited_copies` 和 `next`。

**`local.recover`**（WA，每次都要在本机确认）　参数 `plan` 可选，是预览给的摘要；看过以后文件又变了，返回 `plan_changed`。恢复的内容里有脚本、连接这类高风险内容时要机主验证。返回 `{method, finished, restored, kept}`。没有中断返回 `not_found`；中断的是接管或退回时返回 `blocked`，带同样的几项。MCP、后台、批处理只得到 `needs_local_confirmation`。CLI 是 `continuo recover [--plan SHA256]`；中断的是接管或退回时，它打印几条可以直接照抄执行的命令（先看、留着改过的、换回改过的），参数已经填好，bash 和 zsh 都能用；路径里有改变显示方向的、看不见的字符时，写成 `\u202e` 这样的编号，看到的就是实际执行的。

已经退完的批次再退一次，`details.reason` 是 `reverted`；没做成、已经恢复原样的接管是 `rolled_back`。

`interrupted` 是 `{method, changed}`：是哪一步中断的，`changed` 是被改过的文件数。写入还停在半路时在 `local.status` 报错的 `details` 里，因为这时列出来的落点说不准；文件都收好了、只差接管的记录时，状态照常列出，`interrupted` 在里面。没有中断就没有这一项。

`sync.status` 也带同一个 `interrupted`，而且从不因为中断报错，概览看它就够了。`method` 是 `local.takeover` 或 `local.takeover_revert` 时，是接管或整批退回没做完。`changed` 是 0 时不用人管，下一次同步自己收好；大于 0 时要人到本机应用页看过再决定（上表的两个操作）。

记录本身坏了也一样照常返回，其他字段不受影响，另有 `damaged: {message, file, next}` 写明是哪个文件、怎么办。看这四个文件，都在 `~/.config/continuo/state/` 下面：

| `file` | 坏了以后 |
|---|---|
| `takeover/state.json` | 从备份放回；没有备份就移到别的文件夹，再重新接管一次（移走以后和「记录不见」一样，§12.38） |
| `writer/journal.json`、`writer/switch.json`、`writer/places.json` | 从备份放回，再同步一次；没有备份就先留着，不要删 |

记录读不了的时候，会写的操作和 `local.status` 照旧报错，不写新内容；`switch.json` 坏了时，那次写到一半的文件可能已经先退回原样。

**用例**：`v2_writer` 的 `writer_keeping`（子进程在每个写入步骤真的退出，每次再配上几种外部改动）；`v2_c5` 的 `a_revert_stopped_after_any_write_goes_on`、`a_takeover_stopped_after_any_write_can_be_given_back`（每写完一个文件断一次，有外部改动和没有的各一遍，改的是写过的和还没写到的都有，改过的文件轮流留着和换回）、`a_takeover_stopped_before_its_batch_is_on_record_is_in_force`、`a_revert_stopped_before_it_is_on_record_is_through`（文件写完到批次记下之间，每个写入点断一次，回执以后再各加一遍手改）、`a_failed_takeover_stopped_while_going_back_is_undone`、`a_failed_revert_stopped_while_going_back_leaves_the_takeover_in_force`（没做成、复原的最后一段每个写入点断一次，有手改和没有的各一遍）、`a_batch_marked_with_a_closed_attempt_is_given_back`、`only_a_damaged_receipt_of_its_own_stops_the_recovery`、`the_journal_of_another_switch_is_left_alone`、`a_changed_file_goes_back_when_the_person_says_so`（换回的那次自己也在每次写入后断一遍）；`v2_service` 的 `an_interrupted_write_…` 两条（谁能确认、摘要过期、目录被挪走）；`v2_c4::exit_11_…` 的 c 段。界面用例用 `CONTINUO_TEST_HALFWAY=<第几次写入>:<文件>` 让 CLI 固定停在那一次写入之后，等文件被删掉再继续；这个变量只在带 `test-halfway` 特性的构建里有，发布构建编译不了这个特性。

### 12.40 落点上已有 agent 自己的内容（`m1-own-copy`）

知识库里的一条要写到某个位置，而那里已经有内容，这台电脑又没有写过它的记录：**只停这一条**，同一落点的其他条目、别的落点照常更新，人确认以后才换。以前这种情况让整台电脑的同步停下来。

「位置」有四种：技能目录（那里放着一个文件或指向别处的链接也算）、单个文件（包括复制安装的技能里的一个文件）、受管区段、配置文件里的一条连接。归谁只看写入回执，不看内容：

- 内容一模一样也要确认，不会不声不响算成 Continuo 的。
- 文件里有 Continuo 的标记、但没有记录的（旧工具抄过去的、换过电脑的、从备份放回来的），一样处理。
- 退回接管放回去的那份也是 agent 自己的，这时 `returned` 为真。
- 那一处照现在这样写不进去、或者换掉以后没法原样放回来的，也只停这一条（`stuck`，见下面）。

**在哪里看**　`sync.held` 里这一条多一个理由，级别是 `confirm`：

```json
{"reason": "own", "path": "<家目录>/.claude/skills/crane", "locator": "…", "returned": true}
```

`locator` 只在位置是文件里的一段或一条连接时有，`returned`、`stuck` 为假时省略。`effects` 里多一条 `takeover`，`detail` 写明路径和原因。几条要写进同一个位置（例如同一段里的几篇笔记）时，`with` 把它们列在一起，接受一条就是接受这几条。

`local.status.targets[].own`（没有就不出现）：

```json
{"path": "…", "locator": "…", "items": ["claude-code:skill:crane"], "returned": false, "state": "waiting", "why": "…", "next": "…"}
```

| `state` | 意思 | 怎么走通 |
|---|---|---|
| `waiting` | 在 `sync.held` 里等决定 | `sync.decide` |
| `declined` | 人选了留着 agent 那份 | 不用做什么；想换时先 `sync.unpin`，同步一次，再 `sync.decide` 接受。直接 `local.apply` 会被拒，说的也是这个做法 |
| `found` | 上次同步以后才出现，还没有列进等决定 | `sync.run`，或者 `local.apply` |

**三种选择**

| 人做什么 | 结果 |
|---|---|
| 接受（`sync.decide` 的 `accept`，或者 `local.apply` 整个落点） | 本机确认，先备份，换成知识库那份。`sync.undo_apply`、`local.rollback` 放回原来那份：文件里没有别的变化时逐字节一样 |
| 不要（`revoke`） | 留着 agent 那份，以后不再问。知识库的这一条又有新内容时再问一次 |
| 自己删掉 agent 那份 | 位置空出来了：还在等决定的，下一轮照普通新增处理；已经选过不要的，`sync.unpin` 以后写入 |

MCP、后台、批处理不能替人接受，只得到 `needs_local_confirmation`。

撤回时，那次接受没有改写过的节点（内容本来就一样的文件、留用的目录、后来才更新过的）和改写过的一起回到接受之前的样子；这一处重新算 agent 自己的。没有改写就没有备份，放回去的是那次回执留下的副本，没有副本时用后来某次写入的备份或现在的内容，**先和回执里记的摘要核对**：接受以后手改过、又用 `restore` 扔掉的，那次手改也在备份里，它不是接受以前的内容，不会放回去。都对不上时拒绝撤回，不动文件。

**要先处理才能换的（`stuck: true`）**　接受、`local.plan`、`local.apply` 都返回 `blocked`，正文写明是哪个 agent 的哪个文件、为什么、怎么办，`details.path` 是真正挡着的那个（可能在目录里面）。还有别的条目也在等决定时，`local.apply` 先说这一处。处理好再同步一次，就照普通情况继续；也可以选「不要」。页面不给「接受」按钮。

| 那里是什么 | 出路 |
|---|---|
| 说明文件或配置文件是链接（好的、断的都算） | 不顺着链接写。说明里写明指到哪里。换成普通文件再同步；或者重新接管，链接换成 Continuo 的文件，指到的那个文件不动，退回接管就换回链接；或者选「不要」，一直用链接 |
| 要放文件的地方是目录，要放技能目录的地方是文件（只有复制安装；软链安装可以换） | 移走或改名 |
| 命名管道等特殊文件 | 移走 |
| 复制安装的技能要放子目录的地方是一条链接 | 不顺着链接写。移走，或者换成普通目录 |
| 技能里有超过 8 MB 的文件，或者一个目录里文件太多 | 移走：没法先备份 |
| 技能里的文件还有别的名字（硬链接） | 换成一份单独的文件，或者移走：换掉以后没法照原样放回来 |
| 不是 UTF-8、标记不成对或重复、配置文件读不懂（JSON 坏了、键重复） | 改好 |
| 没有读权限 | 让它能读，或者移走 |
| 带 setuid、setgid、sticky 位，或者目录不让属主读写 | 先改权限：换掉以后没法原样放回来 |
| 名字和知识库里的只差大小写（只在不分大小写的文件系统上） | 先改名：换掉以后没法用原来的写法放回来。和接管一样（§12.18） |

**接管**　没有记录的标记段会换掉，`summary` 里写明。已有的技能目录和知识库里的不一样时，照旧挡住整次接管（§12.18），提示里写两条出路：要留着它，先导入；要用知识库的，先单独应用这个落点。

**接管过几次，要从最后一次开始退**　后一次接管备份的是前一次写的内容，跳着退会把后来那次也撤掉，记录却还说它有效。所以退较早的一次返回 `blocked`，`details.later` 是要先退的那一次，预览也一样。退掉后来那次，前一次还有效，落点仍是已开始；放回去的那一处按上面的规则等决定，其他内容和其他 agent 照常。

**工作区没跟上最新提交时**　`local.plan`、`local.apply`、`local.takeover_preview`、`local.takeover` 的报错指出真正挡着的那一处，不再只说工作区不一致：`details` 是 `{reason: "behind", commit, cause, next}`。`cause` 是上一轮停下时的报错（`code`、`message`、`details`）；找不到原因时没有它，提示先同步一次。

**用例**：`v2_import_layout` 的 `own_copy`（四种来历各配三种选择：别的设备新加了同名技能、内容一样的、读不了改好以后的、退回第二次接管以后的；应用整个落点；没有记录的标记；同名连接；复制安装的技能里的一个文件；三次接管依次退回；退回以后又改了那个目录；停下来的一轮由每个入口说清楚；`back`：软链和复制安装 × 目录、文件、区段、连接 × 内容相同和不同，接受以后按记录撤回和按落点回滚，都一字不差；`stuck`：上面表里每一种都只停这一条，照说的处理好以后走到底），`walk`（随机步骤里加了：agent 在三个 skills 目录里写、删自己的同名技能，布局里加上、去掉它，接管几次挑一次退。没经过人同意，agent 那份一个字都不能变）。

### 12.41 发布时断线：下一轮同步自己了结（`m1-settle-publish`）

加密、发布或移除密钥、批准或撤销设备、申请加入、建恢复口令和批量导入，都是先记下待发布的事（`state/secrets/device.json` 的 `pending`），再提交、推送、收尾。推送没有得到回答、远端又问不到时，这条记录会留下来。以前只有「申请加入」的记录有人处理，别的一直停着，`sync.repair` 也解不开。

**`sync.run` 的第一步先核对它**，在判断本机历史之前，持数据锁，用的是这一轮的联网时限。人已经确认过这一个提交，所以不再问，后台和 MCP 发起的同步也能了结。

| 远端的情况 | 处理 | `settled.publication` |
|---|---|---|
| 已经有那个提交，后面有没有别人的新提交都一样 | 只做收尾：记下名单、清草稿、删已加密的明文原件，不再推 | `published` |
| 还停在操作之前的提交 | 把**同一个提交**再推一次。推送写明要替换的旧值，前一次迟到也不会多出一份 | `published`；远端明确拒收或检查没通过才退回，`not_published` |
| 被别的设备推进了，没有那个提交 | 本机退回到操作之前，草稿和明文原件都还在；接着按平常的规则合并对方的改动 | `not_published` |
| 被强推回更早的提交，或者换成了空仓 | 同样退回到操作之前，保存马上能用。远端历史不对这件事由这一轮后面的步骤照常报 `push_rejected` | `not_published`，在 `details.settled` 里 |
| 上面三种里要退回的，但旧版已经让人在它上面存过东西 | 不自动退回，等人决定（`stop: "built_on"`）。远端没动过的不用等，照常推上去 | 没有 `settled` |
| 本机见过它在远端，现在远端又正好退回到操作之前 | 不自动重推，等人决定（`stop: "taken_back"`） | 没有 `settled` |
| 本机见过它在远端，现在远端没有它，也不在操作之前：退到了更早、换成了空的，或者退回以后又有别的提交 | 不收尾，也不自动退回，等人决定（`stop: "replaced"`）。明文原件、草稿和名单的记录都不动。私有仓放回去以后再同步，会接着收尾 | 没有 `settled` |
| 换成了另一个私有仓 | 不把为旧仓确认的提交推过去；新仓里已经有就收尾，没有就退回。能解开密钥的名单要重新核对 | 同上 |
| 问不到，或推了又没有回答 | 不下结论，记录留着，这一轮报错，下一轮再核对。能取回、只是推送没有回答的，`details.reason` 是 `push_permission`，文案说明是推送权限的问题 | 没有 `settled` |

- **算推上去，只看远端现在有没有那个提交**，以前见过不算。会用掉东西的收尾（删只在本机有的明文原件、清草稿、记名单）只有 `Vault::complete` 一处，每一次收尾之前都先向远端再问一遍，那时它确实在里面才做；问不到就什么都不动，记录留着，`details.reason` 是 `publication_unfinished`（推上去了，收尾前没问到），下一轮接着收尾。问完到动手之间远端又变了的，堵不住，怎么找回来见 §9。推送刚得到回答的那一次也一样，所以比以前多问一次远端。已经保存进知识库的明文，加密以后从工作区里去掉，走的是平常的切换，那份原文在历史里还有，不在此列。
- 本机记录写了、提交还没做就被杀，说明什么都没发出去，直接清掉记录。了结到一半被杀，下一轮从头核对，结果一样。
- 换成空仓，断掉的操作照样退回、保存能用，但同步停在 `blocked`：`details.reason` 是 `remote_empty`，`next` 是 `repo.remote`。本机记着原来的收件人名单，空仓里没有东西可以核对，所以不推。换回原来的仓就恢复；换成它的完整副本，核对一次名单（`device.confirm_recipient`）也恢复。再批准一次空仓没有用；在空仓里重新开始还没有做（§6）。
- 期间名单变过，就先停在 `device.confirm_recipient`。为旧名单加密的提交已经退回，不会推出去，也不会合进新历史。
- 返回值多一个 `settled`：`{operation, title, publication, commit?, error?}`。`published` 带 `error` 是推上去了、收尾没做完（例如明文原件改过，所以没删）。了结的是加密时，和当场做完一样带 `tightened`、`not_tightened`：这次收紧成只有本人能读的原生文件，和没能收紧的（§12.14）。这一轮后面的步骤失败时，它在 `details.settled` 里。
- 操作当时的行为也改了一处：推送没有回答、远端还停在原处时，以前立刻退回并报「下次同步会核对」，迟到的推送却可能随后到达。现在记录留着，由下一轮了结。回答丢了但当场查到已经推上，操作直接算成功。

**了结之前**，`main` 上有一个不知道下落的提交，所以会在它上面再加提交或挪动 `main` 的操作都先停：保存条目、`local.reclaim`、`sync.repair`、`sync.rebuild`、批量导入和其他发布。它们返回 `blocked`，`details.reason = "publication_unsettled"`，`operation` 是断掉的操作，`next` 是 `sync.run`。原因是这个提交可能要退回，建在它上面的内容会跟着没有；带旧名单密文的提交也不能混进普通推送。联网后同步一次就解开，同一轮里普通文字照常推送。`sync.status` 的 `repair` 这时是 `null`。只是「申请加入」断了的，`main` 没有动，保存照常。这时 `secret.list` 的 `published` 按操作之前算，没收尾的密钥只在 `drafts` 里。

只要远端回答了，不管它的历史接不接得上，都能判断这一个提交到没到，所以记录一定清得掉，或者写明要人决定什么。「见过它在远端」用的是可信基线（`state/git/remote.json`，本机最后一次看到的远端提交），不另存一份。远端收下以后、本机看到之前就被退回的，和从没到过分不出来，会按「还停在操作之前」再推一次。

**要人决定的**　`sync.status` 多一个 `publication`：没有断掉的操作时是 `null`，否则是 `{operation, title, stop}`，`stop` 是 `null`、`built_on`、`taken_back` 或 `replaced`。`stop` 不是 `null` 时，`repair` 是 `{action: "give_up"}`；被挡住的操作 `next` 是 `sync.repair`，`details` 带 `action` 和 `stop`。`sync.repair` 加三个动作，都要本机确认，加锁以后按当时的情况重算一遍：

| `action` | 做什么 | 档位 |
|---|---|---|
| `give_up` | 放弃断掉的操作，回到做它之前。还没核对出来的随时可以放弃，不联网也行。上面叠的提交留下：把后来改过的文件搬到操作之前的版本上，存成一个新提交；只有碰到密文的改动搬不过去，确认里逐个列出。换下来的历史放进 `refs/continuo/quarantine/<提交>`。返回 `{given_up, commit, kept, certain}` | 到场确认；`taken_back` 和 `replaced` 时要验证机主，因为等于接受远端丢过它。放弃移除设备时，确认里写明那台设备仍然受信任 |
| `publish_again` | 只在 `taken_back` 时能用：把确认过的同一个提交再推一次。返回 `{settled}`。这时远端又变了（例如别人先推了），就不推，说明远端已经变了，`stop` 是 `replaced` | 验证机主 |
| `rebuild_record` | 记录文件读不出来时重建，见下面 | 验证机主 |

- 推上去过、现在又连不上私有仓的，不放弃也不再推：返回 `blocked`，`details.reason = "publication_unasked"`，先联网同步一次再决定。
- 已经推上去的不能放弃：返回 `blocked`，`details.reason = "publication_arrived"`，`undo` 写明要另外做哪个相反的操作，`next` 是 `sync.run`。
- 放弃时没有问到远端（`certain: false`），记录会留一个底。下一轮发现它其实到了，当成别的设备推来的改动收下，`settled` 是 `{publication: "published", given_up: true, commit, undo}`；名单变了的照常先核对。没到就清掉，不会再推。这期间保存和其他操作都不受影响。
- 放弃到一半被杀，下一轮同步接着做完，不联网也能做完。

**记录文件坏了**　`state/secrets/device.json` 读不出来时，用到它的操作都返回 `blocked`，`details` 是 `{reason: "record_damaged", file, next: "sync.repair", action: "rebuild_record"}`，`sync.status` 的 `repair` 也是它。重建时先把坏的那份另存成同一目录的 `device.json.damaged-<摘要前 12 位>`，再写新的：

- 没推送的加密改动没人说得清是哪次操作的，从 `main` 上退回，其他没推送的内容留下；换下来的历史同样隔离。
- 退回的加密里，可能有一份其实已经推上去了，记录坏了分不出来。这时明文原件还在工作区，远端的密文又取了回来，同步会停在这份没审过的明文上，不会把它推出去。人核对以后把原文挪到知识库文件夹外面，再同步一次就好；确认和 App 都写了这一步。
- 名单里写着由这台电脑批准的设备，逐个列出指纹请人认可，所以要验证机主；钥匙和申请只在本机真有对应私钥时才接上。
- 没发布的密钥草稿没有了，要重新填。已经把那个新值手写进 agent 文件的，重建以后没有地方知道它是密钥：`secret.list` 不再提醒，收回放行找不到它，有新的落点来读那个文件也不挡。重新填回同一个值就又认得；不要了就自己从文件里删掉。重建前的确认写明这一点。
- 名单要重新核对一次（`device.confirm_recipient`），之后同步、保存、加密都恢复。

**App**　「同步」页的「需要修复」里：有断掉的操作时显示它是哪一个、为什么停着和「放弃这次操作」，`taken_back` 时多一个「再推一次」；记录坏了时显示「重建这份记录」。

**用例**：`v2_net_lock` 的 `unsettled`。加密、发布密钥、信任设备、移除设备，各走推送前断、推上去但回应丢了、恢复后远端被别人改过、进程被杀四种；另有记录写了还没提交、期间换了名单、期间换了私有仓。了结都由后台同步完成，它没有办法请人确认。见过以后远端又没有了的（退到更早、退回后被别人推了别的），四种操作各走一遍，断言原件和草稿都在、名单没有提前记、记录还在、照提示能走到重做成功；推送刚得到回答远端就没了或问不到，也不删原件。`unsettled/ways_out.rs` 是上面要人决定的各种情况，每一条都照提示做到底，最后断言能保存、能再同步：远端退回更早、换成空仓、旧版断过线又在上面存过东西再升级、放弃（离线、联网、其实已经到了、做到一半）、被退回后放弃或再推一次、记录坏了。

### 12.42 一处读不了或写不了，只停那一个落点（`m1-one-landing`）

agent 的目录随时可能换成软链、换成文件、没有权限、不能写，或者整个不在了（外接盘没插上）。以前这种情况会让整台电脑的同步写入都失败。现在只停用到那个位置的落点，别的照常更新；修好以后，下一轮自动跟上。没有新操作、新参数，确认规则没变。

**停哪些**

- 一个落点里有一处不行，这个落点整个等着，不会写一半：它的指令、技能、连接都停在原来的版本。
- 几个落点共用这个位置的（例如两个 Codex 配置根共用 `~/.agents/skills`），一起停。
- 只在那一轮判断，不记下来。修好以后不用点什么，下一次同步就继续。

**哪些情况**，`reason` 是中文，可以直接显示：

| 情况 | `reason` |
|---|---|
| 配置根、技能目录或上层换成了软链 | 它是一个链接，不顺着它读写；换回原来的目录就能继续 |
| 目录的位置上是一个文件 | 这里应该是一个目录，现在是一个文件；换回原来的目录就能继续 |
| 目录没有读权限（配置根、`skills`、或里面装过内容的目录） | 没有权限读这个目录；改回权限就能继续 |
| 配置根、`skills`、或装着已写内容的目录整个不在 | 这个目录现在不在，里面的内容看不到（可能是外接盘没插上，或者被挪走了），记录都留着；把它放回来就自动继续，真的不用这个 agent 了，就把这个落点移出布局，再接受移除 |
| 要写的目录不能写 | 这个目录现在不能写；改成可以写就能继续 |
| 文件或目录上了锁（访达的「已锁定」） | 它被锁定了，改不了；解除锁定就能继续 |
| 要写的文件在别处还有一个硬链接 | 这个文件在别处还有一个硬链接，只改这里，那边会停在旧内容，所以 Continuo 不改；把它另存一份，再放回原处，就能继续 |
| 事先看不出来，写的时候系统才拒绝 | 写到这里时失败了（系统给的原因）；处理好就能继续 |

除了最后一种，都在写之前查出来，这个落点什么都不写。最后一种是写到一半：这一次写过的全部退回，再不带这个落点重新写一遍，所以别的落点最后还是新内容。带共用技能目录链接的落点仍按 §12.34，`reason` 是那边的。

「不能写」「上了锁」「有硬链接」只在这个落点有内容要更新时才算，没有新内容就不提。

**目录整个不在**：看不到不等于被删了，所以不问撤除，也不在原处重建。

- 要 Continuo 在里面写过内容才算。目录还在、里面的某一项没了，是人删的，照手改处理（§12.21）；Continuo 自己建的技能目录没了也是。
- 目录放回来，下一次同步就继续。放回来的内容和挪走以前不一样，照平时的手改处理。
- 真的不用了：把这个落点移出布局，再接受移除。目录不在时也能接受，别的落点照常更新；里面的内容留着记录，进 `local.status.left`，哪天放回来了，用 `local.apply` 拿掉，不要了就 `unmanage`。换配置根时旧的那个不在，也是这样。
- `~/.hermes` 整个不在时，装在里面的 Hermes 程序也没了。这时换到另一个配置根，要先让 Continuo 找得到程序（`~/.local/bin/hermes`），不然新的那边认不出版本，也停着。
- 不在的目录里有指向知识库目录的技能链接时，知识库目录先不前进：不然它放回来的那一刻，会读到这台电脑还没确认过的版本。目录换成了链接、那边还有这些技能链接的，也一样。别的落点不受影响，它们读的是另存的那份新内容。这时：
  - `last_error` 里那一行的 `reason` 写明「这里有指向知识库的技能链接，所以知识库也先停在这台电脑确认过的版本，放回来就一起继续」（目录不是不在、而是换成了别的东西时，写「处理好就一起继续」），这一行另有 `library: true`，别的行没有这一项。
  - `local.status` 和 `layout.list` 的 `held_back` 多一个 `unreachable`，和 `last_error.landings` 一样的行：`[{target, agent, path, reason, library}]`，没有就不出现。只列知识库在等的那几处：同时还有别的落点不在、但里面没有指向知识库的链接的，不影响知识库前进，只在 `last_error` 里。`links` 里已经写明了那个位置怎么处理的，这里不再列一遍。`next` 写明哪个落点、哪个位置，处理好再同步一次就继续；没有别的要决定时，不提 `sync.held` 和 `sync.decide`，因为那些条目现在接受不了。
  - 需要知识库在最新版本的操作返回 `blocked`，`message` 写着同样的位置，`details` 也有 `unreachable`。被以前装的链接挡着时（`details.links`，§12.21），`message` 逐个写出是哪个链接、怎么处理；几种情况同时有，就都写。

**接管**（`m1-hardlink-preview`）整批一起写，有一处写不了就整批停在预览，不用先确认再失败：

- `local.takeover_preview` 是 `ready: false`，没有 `plan`，所以也没有东西可以确认。每一处一条 `blockers`：`kind` 是 `hand_edit`，`path` 是那个文件或目录，`detail` 是「位置：原因」，原因是上表「不能写」「上了锁」「有硬链接」那三行里的话。只有一个落点读它时带 `target`。
- 这次内容没有变化的文件有硬链接，也停下：写入器对一批里的每个文件都要核对，不读有硬链接的。和接管无关的文件不查。
- 有技能对不上、同时又有硬链接的，同一个文件只有一条。
- 带着这样的预览去接管，返回 `blocked`，`message` 是中文，写着每一处是哪里、为什么，`details.blockers` 照旧。
- 预览以后才多出硬链接的：写之前复核出来的，返回 `blocked`，同上，什么都没写。复核以后才多出来、写入时被拒的，返回 `io_error`，整批已经恢复，`message` 里带位置和原因，`details` 除了原来的几项，多 `{target, path, reason}`。

**整批退回**用同一个判断，但不会因为一个文件就整批走不了：预览列出来，人可以先解开，也可以对它选「留现在的」，其余照常退完。字段见 §12.16。

**在哪里看**

- `sync.run` 的 `apply.unreachable`：`[{target, agent, path, reason}]`，`path` 写成 `~/…`。没有就不出现。这时 `apply.error` 是空的。
- `sync.status` 的 `last_error`：上一轮的结果，后台同步出的错也在这里。下一轮都写成了就变回 `null`。
  - 写入停在中间、退不干净时（`journal_pending`），不管是哪个操作留下的，都写在这里，`details` 和那次的报错一样：停在哪些文件，知道原因的带 `cause`。收好以后变回 `null`。

  ```json
  {"at": 1798065908, "code": "blocked",
   "message": "这些落点这次没有更新，别的照常：hermes（~/.hermes/skills：没有权限读这个目录；改回权限就能继续）",
   "landings": [{"target": "hermes", "agent": "hermes", "path": "~/.hermes/skills", "reason": "没有权限读这个目录；改回权限就能继续"}]}
  ```

  `landings` 有内容时，只是这几个落点没更新。一个落点的一个位置只有一行，两处不同的位置各一行。`landings` 是空数组时，是整轮出错，`code`、`message`、`details` 就是那个错误。`at` 是从什么时候开始这样的，同样的问题一直在，时间不变。
- `sync.held`：等着的条目是 `pause`，`effects` 里写着是哪里、为什么。共用同一位置、自己没问题的落点写「和 X 共用同一个位置，它现在停着：…」。不能接受，`sync.decide` 返回 `blocked`，`details.reason` 是同一句。和它读同一处代码、要一起决定的条目也不能单独接受：`details.item`、`details.holding` 点名的是它，`holding` 的原因就是这一句（§12.17）。
  - 这样的条目带 `unreachable`：`{target, agent, path, reason}`，和 `last_error.landings` 里的一行相同。因为共用位置而等着的，`target` 是出问题的那个落点。带这一项的不用人决定，修好位置，下一次同步就继续；没有这一项的 `pause` 条目照旧。
- `local.status`：读不了的落点在 `unavailable` 里，别的落点照常列出。
- `local.plan`、`local.apply`：对停着的落点返回 `blocked`，`details` 是 `{target, path, reason}`，什么都不写；对别的落点照常。事先看不出来、写到一半才失败的，错误码还是 `io_error`，写过的已经退回（`rolled_back: true`），`details` 同样带这三项。
- `local.scan` 的 `unreachable`：`[{agent, path, reason}]`，这次看不了的位置，别的 agent 照常列出。用 `roots` 指定的位置没有 `agent`。没有就不出现。不认的软链仍在实例的 `refused` 里（§12.34）。

**落点已经移出，或换了配置根**，原来的位置又读不了：别的落点不受影响。接受移出时，读得到的照常拿掉，读不到的留着记录，进 `local.status.left`，能读以后再清理。整个配置根都读不了时不能接受，`blocked` 的 `details` 写着是哪个目录、怎么处理；整个不在的可以接受。

**人点了确认的写入**（`local.apply`、`sync.decide`、`sync.undo_apply`、`local.rollback`）不会自己减掉一部分再写：要么全写，要么全退回。

**改接口的地方**

- `adapter/host/reach.rs` 是唯一判断「哪里不行、为什么」的地方：`root_obstacle`（配置根）、`root_away`（配置根不在）、`not_there`（一个文件或它的目录不在，§12.17 用）、`obstacles`（读）、`unwritable`（写之前）、`placed`（把写入器的错误换成是哪个落点、哪个位置）。
- 写入器在一个节点上失败时，`details.node` 是那个节点（`writer::refused_node`）。
- `HostView::open_each`：几个落点一起读时，打不开的根只影响它自己下面的路径。
- `sync::Hooks::unreachable`、`Report.unreachable`、`effective::status::{Unreachable, LastError}`。`last_error` 只描述上一轮，不算资料库有变化，不会让下一轮多查一遍。

**用例**：`v2_c4_wiring` 的 `retire::alone`（每种情况各走一遍：来了新内容，别的落点更新，它不动；共用的一起停；修好后下一轮跟上；库里删掉的内容修好后也清掉；移出和换根时原来的位置读不了或者不在；放回来的内容不一样；扫描）、`v2_library_ops` 的 `codex_landings::halfway`（写到一半失败）、`v2_c5` 的 `c5_skills::a_file_with_another_name_stops_the_preview`（指令、连接、换掉的和移走的技能各一次，内容没有变化的一次；另存一份再放回去就能接管）和 `another_name_that_comes_later_stops_the_takeover_and_is_named`（复核时、写入时）、`v2_sealed` 的 `encrypting_an_entry_closes_the_files_that_hold_it::except_one_with_another_name_elsewhere`、`adapter::host::reach` 的单测。

### 12.43 还没写的落点先放行；链接过来的也算读者（`m1-grant-first`）

**先放行，后写**　没开始、已退回的落点上，`secret.grant` 不再拒绝，只把放行记下来，不碰 agent 的文件。`local.apply` 或 `local.takeover` 打开这个落点时，在同一次写入事务里把密钥、放行记录和其他内容一起写。

- 返回 `status: "已记下"`；这条连接还有别的密钥没放行时是「待配置」，全部放行以后才算。`secret.list` 里是 `recorded`。
- 按一处记（§12.32）：同一个文件里要同样内容的没开始的落点，一次确认都算。先应用其中一个，只写给它；记录留给其余的。
- 应用和接管的确认里，逐条写明「这次一起写进放行过的密钥」：哪个密钥、哪条连接、去向、写到哪个文件的哪一处、谁都读得到。绑定里有这些内容。
- 放行以后，连接的内容、去向、程序、agent 版本、布局里和它有关的部分、要写的位置或者读者变了，记下的不算数：这次写密钥的名字，`manual_steps` 写明是哪条、为什么，写完以后重新放行。
- 用掉就没有了：以后回滚这次应用，或者整批退回，再写要重新放行。
- `secret.revoke` 对还没写的落点只取消记录，不改文件。
- 没有被管理的落点有自己的同名连接，或者对不上，只影响它自己，不挡别的落点放行，也不清掉它们的放行。

**链接过来的也算读者**　别的 agent 自己的配置文件可能是指到这个文件的链接，密钥写进去它就读得到。Continuo 现在不写的（没开始、已退回、停着的落点，和布局里没有的）和正在写的都算；只有本来就读这个文件的落点不算，它们已经在「都读」那份名单里。判断和 §12.37 用同一份（`adapter::onlookers`）。

- 放行、应用和接管的确认里逐个写明，一个一行：「它也读 …，同样读得到密钥：Codex（Continuo 现在不写它；它读的 … 经链接指到这里）」，正在写的那家写「Continuo 也在写它」。名单进绑定，也记进放行记录。确认框开着时才出现的，返回 `confirmation_stale`，不写。
- 放行以后才出现的，原来的放行不算数。已经写进文件的密钥不会自动拿掉，因为拿掉会让正在用的连接断开；`secret.list` 变成 `lapsed`，`newcomers` 写明是谁。重新放行就是同意它读；不同意，去掉那个链接，放行就恢复，也可以收回。还没写的，应用时只写名字。
- 判断时要走一遍这些 agent 的目录，只在有带密钥的连接时做。

**为什么放行不了**　`secret.grant` 返回 `blocked` 时，下面三种 `message` 可以直接显示，`details` 里 `for` 是落点，`entry` 是连接，`next` 是下一步：

| `reason` | `why` | 意思 | 下一步 |
|---|---|---|---|
| `native_changed` | `own` | `path` 里已经有一条同名的，不是 Continuo 写的 | 接管 |
| | `not_applied` | 还没有对这个落点应用过这条连接 | 应用 |
| | `edited` | Continuo 写的那一条被手改过 | `local.reclaim_preview` 选留哪一份 |
| `native_mode` | `hard_link` | `path` 在别处还有一个硬链接 | 另存一份再放回原处 |
| | `link` | `path` 或上面的文件夹是链接。它读的是那边的文件，那里有密钥它就读得到 | 换成真的文件或文件夹 |
| | `mode`、`owner` | 权限像程序，或者是别的账户的文件 | 改权限，或者换成自己的 |
| | `not_a_file` | `path` 是文件夹或别的东西，不是文件 | 移走 |
| `no_route` | `not_here` | 落点不在这台电脑现在用的布局里，或者停用了 | 不用放行 |
| | 没有 | 落点没有用到这个密钥 | 不用放行 |

`native_mode` 的 `details.says` 是其中说原因和做法的那一句，和 `secret.list` 的 `why` 一样。

**写的地方有链接**　配置目录或配置文件是链接、配置文件有硬链接时，`local.plan`、`local.apply` 停下，`message` 是中文，写明是哪一个、怎么办；`details` 有 `path`，配置目录是链接或配置文件有硬链接时还有 `reason`（§12.42）。

**收回时没说是哪条连接**　还没写的落点也一样：`ambiguous_route` 的 `entries` 列出记下过的连接。

**笔记的头部写错**　见 §12.44。报错写明是哪篇笔记第几行：`details` 有 `reason: "note_head"`、`note`、`line`，`message` 可以直接显示。编号看着像密钥的不点名。

**界面**　「还没有做改动」这类提示，在页面重新读到的内容变了以后自动收起（`common/settled.ts`）。影响列表里看起来一样的两条合成一条。

**限制**

- 只认文件系统上的共用，和 §12.37 一样。它把整个文件复制走，或者以别的方式读，看不出来。

**用例**：`v2_sync_wiring` 的 `grant_shared::ahead`（接管、逐个应用、内容或读者变了、取消、没被管理的不挡别人）、`grant_shared::beside`（放行时写明、后来才出现、确认期间出现、记下以后出现；三种 agent 正在写时各用五种链接指过来），`grant_shared::in_the_way`（链接、硬链接、权限挡住时说的话，收回时列出连接），`v2_import_layout` 的 `looking_on::giving_back_says_who_reads_along`，界面 `sync/page.test.tsx`、`common/errors.test.tsx`。

### 12.44 头部读不了的笔记只挡它自己（`m1-bad-note`）

在网页上或者直接用 Git 把 `notes/<id>.md` 的开头写坏（最常见的是 `title: Habits: paper` 没加引号），以前所有电脑整轮同步都停下，在那边改好也没用。现在只有这一篇停着，用旧版，别的照常收、合并、应用、推送。

**哪些算读不了**　`---` 之间不合写法，或者没有结束。看着有开头、程序却认不出来的也算，不当成「没写开头的正文」：`---` 前面有看不见的标记（BOM），或者 `---` 那一行用单独的回车（CR）换行。两种都说第 1 行，写明把文件另存成什么样。没写开头的笔记，前面有 BOM 或者里面有单独的回车，照旧当正文。

**收下**　取回来的历史里，笔记的头部读不了不再拒绝。别的检查一样不少，都先做完：密钥、本机路径、文件大小和模式、软链、路径白名单、引用完整性、删除标记、收件人名单。读不懂头部的笔记照样整篇扫描。

- 改好以后就没事了，历史里的那一次不挡，新电脑加入也不挡。
- 原来整份加密的笔记（父提交里有 `notes/<id>.md.age`），换成明文而且头部读不了，仍然拒绝：`scan_rejected`，`details.reason` 是 `note_unsealed`，带 `line`、`refused`、`back`（§12.45）。
- 取回来的和这台电脑没推的改动照常自动合并。

**这台电脑不产生**　`library.write`、手工提交、合并时自己写的内容，头部读不了一律拒绝，`reason` 是 `note_head`。两边都改过同一篇、私有仓那一版读不了时，`sync.resolve` 不能选 `remote`，在请人确认之前就拒绝，`message` 写明第几行和两条出路：选这台电脑的，或者合并成一篇写对的。

**写进 agent**

- 常驻的：说明文件里这一篇用这台电脑批准过的旧版，位置不变，前后的内容照常更新。反复同步不会重写。按需的：它的文件也留旧版。只列编号的（`manual`）不受影响。
- 没有旧版的，这一篇不写，其他照常。组合里把它从常驻换成按需（或反过来）时又读不了，旧版留在原来的位置。
- 第一次应用、接管、退回以后重新应用，和已经开始的落点换了目录、或者在原来的目录换了编号：缺一篇常驻笔记就整个落点先不写，`local.apply` 和 `sync.decide` 都返回 `blocked`（接管预览里是 `blockers`），两边的文件都不动。有旧版的也一样。因为这时整份说明文件是新写的，少一篇就是把原来的文字换掉一段。
- 手改了同一个说明文件里别的笔记，收回以后照常算数：比对时，读不了的那一篇按这台电脑的旧版算。
- 每轮同步把它记成等待，和 §12.36 一样：`class: "pause"`，`reasons: [{"reason": "unreadable"}]`，不能接受。
- 之后被删除，是普通的删除，要确认；改名在写坏期间拒绝，要先改好。在网页上连改名带写坏的，旧编号按删除确认，新编号等着，旧文字在确认之前不动。

**接口多的字段**

- `sync.held` 里读不了的条目、`local.status` 的 `targets[].unreadable[]`（技能也有）：
  - `broken`：读不了的这一版，`{commit, at, outside}`。`at` 是提交时间，从 1970 年起的秒数；`outside` 是 `true` 表示不是用 Continuo 提交的（按提交作者认，只用来说明，不用来判断安全）。
  - `kept`：正在用的旧版，同样三个字段；没有旧版时是 `null`；历史重建过、找不到那个提交时只有 `commit`。
- `local.status` 的 `unreadable[]`、`library.compose_preview` 的 `unreadable[]` 多 `kind`：`skill` 或 `note`。
- `library.list`、`library.read` 的笔记行也有 `unreadable`，这时没有解析出来的 `fields`，`content` 照给，可以直接改好。

**界面**　「同步」页的卡片和「本机应用」的落点里写明：哪篇、第几行、哪天存进知识库的、是不是用 Continuo 存的、这台电脑在用哪天的旧版。提交号在「详细」里。

**限制**

- 提交里没有写是哪台电脑，只分得出「用 Continuo 存的」和「没有经过 Continuo」。
- 整份加密的笔记被换成明文，这一版不全拦，见 §6。
- 历史里别的格式错误仍然会停下整轮同步。组合、删除标记写坏，直接删文件没留删除标记，最新一版改好以后可以确认跳过；连接和布局写坏不能跳过，见 §12.45。

**用例**：`v2_sync_wiring` 的 `bad_note`（只停这一篇和改好以后；历史里改好的不挡；坏头部加上密钥、本机路径、超大、软链仍拒绝；自己写不进去；删除和改名；两边都改过；按需的；BOM 和单独的回车；换目录、换编号；手改并收回另一篇），`v2_import_layout` 的 `bad_head::a_note_nobody_can_read_waits_at_every_agent_that_uses_it`，`v2_sealed` 的 `an_encrypted_note_does_not_come_back_as_plain_text_nobody_can_read`，界面 `sync/page.test.tsx`、`machine/machine.app.test.tsx`。

### 12.45 历史里写坏过、后来改好的，确认后跳过（`m1-history-slip`）

取回来的每次提交都要查。以前某一次把组合之类的文件写坏了，后来改好也没用：坏的那次一直在待查的范围里，所有电脑每次同步都停。现在最新的一版改好以后，每台电脑在本机确认一次，就能跳过那几处接着同步。笔记的头部写坏不走这里（§12.44）。

**能跳过的只有下面这些**，写成一个枚举（`format_v1::Fault`）。没有列进去的、以后新加的检查，默认都不能跳过。

| `kind` | 是什么 |
|---|---|
| `set` | `sets/<id>.toml` 写坏，或者用到的条目不在库里（包括公用组合文件不在） |
| `skill` | `skills.d/<id>.toml` 里用到的技能不在。它的写法、程序的审核记录写坏，不能跳过 |
| `marker` | `deleted/<类>/<id>.toml` 写坏，或者它说删掉的内容还在 |
| `digest` | 删除标记里的摘要和删掉的内容对不上 |
| `removed` | 笔记、技能、连接、组合、布局被直接删掉，没有留下删除标记，或者删除标记被拿掉。原来加密的、`secrets/`、`adapters/` 不算 |

- 碰到上面这些只是记下，接着查完：同一次提交里别的错误照样拦，不会被一个错字挡在后面。
- **连接和布局不在里面**，不管错在哪里。连接里可能写着密钥，布局里可能写着某台电脑上的路径，读懂了才查得出来，逐行找总有漏的写法。历史里有一次写坏，改好以后也照样停下，按下面「不能跳过的」走。布局用到的组合被直接删掉，也算布局写坏。
- 组合、技能清单、删除标记里不带密钥也不带路径。读不懂的时候，全文照样过密钥和本机路径的扫描，扫出来就不能跳过。
- 只对取回来的提交有效。这台电脑自己的提交、推送前的检查照旧严格。

**最新的一版还坏着**　没有可确认的，整轮停下。`scan_rejected`，`details`：`reason: "history_slip"`、`now: true`、`slips: [{path, kind, why, commit, at, outside}]`。`message` 写明哪个文件、哪天、是不是用 Continuo 存的、怎么办：在网页上改对，或者退回那次改动；直接删掉的先退回去，再到 Continuo 里删。`path` 在 `removed` 时是条目（`notes/desk`）；名字像密钥的不给。同一处错误连着几次提交都在，只列第一次。

**最新的一版是对的**　`now: false`，多 `next: "sync.repair"`、`action: "skip_history"`。

- `sync.repair` 加动作 `skip_history`。档位和别的修复一样，每次都要本机确认；网页、MCP、后台只拿到 `needs_local_confirmation`。确认框列出每一处，提交号在详细里。
- 确认绑定库编号、可信起点、私有仓现在的提交和列出来的全部地方。确认期间有人推送或改写了历史，返回 `confirmation_stale`，重新看。
- 记在这台电脑的 `state/git/remote.json`（`skipped`：当时的最新提交，加每一处的提交、文件、种类），不进仓库，别的电脑各自确认。只对包含当时那个最新提交的历史有效：确认以后历史被强推改写，作废重问；在它后面继续提交的，只问新出现的。
- 收下以后那个提交成为可信起点，平常不再查到。从头查的（`review_main` 等）用同一份记录；记录丢了就再问一次。
- 新电脑加入时，写在原有的「核对首次检出」那次确认里。确认之前不记成可信。

**不能跳过的**　写坏的连接和布局、密钥、本机路径、软链、子模块、没审过的程序、不认识的位置、过大的文件、密文和清单、收件人名单、技能的审核记录、第三方技能的锁和快照、adapter、库编号，以及从加密变成明文的笔记。`details`：`reason: "history_refused"`（后一种仍是 `note_unsealed`）、`refused: [{path, rule, commit, at, outside}]`（最多 20 处）、`back: {commit, at, outside}` 或 `null`。`message` 写明人能做什么：

- 是密钥的，先去对方网站作废、换新的。写坏的连接，提醒里面写过密钥的话先作废。
- Continuo 不能跳过，也不改写历史。要接着用，由人自己在 Git 里把 `main` 退回到 `back` 那次提交，再重做后来的改动。`back` 是第一父链上、出问题以前、这台电脑查得过的最后一次提交，退回去以后能接着同步。
- 从第一次提交起就有问题的，`back` 是 `null`，直说这一版没有办法接着用这个仓库。

**限制**

- 所有电脑都要更新到这一版。旧版本碰到历史里的错误仍然每次都停。
- 「退回到某次」要人自己强推，会丢掉后来的提交，得重做。Continuo 不代做。
- 在网页上只删掉技能的一部分文件（例如 `SKILL.md`），剩下的不成一个技能，不能跳过。

**用例**：`v2_sync_wiring` 的 `history_slip`（每一种确认后跳过，两台电脑各一次；最新一版还坏；十几类安全检查放在写坏的同一次提交里逐条仍拦、退回去能接着用；连接和布局写坏，十种藏密钥和路径的写法都不能跳过，新电脑也加入不了；确认期间和确认以后历史变了；记录丢失；新电脑加入；没有可退回的），界面 `sync/page.test.tsx`。

### 12.46 写入前备份的清理（`m1-backup-retention`）

写入器每次写入都在 `state/writer/` 留两种副本：`backup-*` 是写之前的内容，回滚用；`baseline-*` 是写之后的内容，和手改比对用。以前从来不删。没有新操作，也没有新参数。

**规则**（`sync.md`「写入、失败和撤回」，实现在 `service/retention.rs`）：写入满 30 天，并且之后又应用过 50 次，两个都满足才清。**含加密条目的副本，和放行过密钥的文件的副本，满 30 天就清**，不看次数，也不因为还能回滚就留着。

- 「一次」指写过 agent 文件的一次写入。只改了生效清单或库的写入，按回执个数算满 50。
- 「满 30 天」是电脑现在的时间减去回执文件的修改时间。拷贝或恢复过状态目录，只会留得更久。
- 电脑时间往回调：只会晚清。回执的时间比现在还晚时不清，等时间追上再满 30 天。
- 电脑时间往前跳（比如错设成明年）：会提前到期，没有另外防护。普通内容还要满 50 次，不受影响；含加密条目和放行过密钥的会马上清掉。丢的只是逐字节退回那几次写入，agent 的文件不动，「到期也留下」的那些照样留着。时间错着往回时写的，调准以后也会提前到期。

**到期也留下**

| 留下 | 含加密条目，或文件放行过密钥时 | 为什么 |
|---|---|---|
| `local.receipts` 还会列出的那些写入的备份 | 满 30 天照样清 | 回滚要用。因为手改暂时退不了的也留，改回来还能退；文件之后又被 Continuo 写过的不留，只收紧了权限的那种不算（§12.14） |
| 上面那些写入之后，生效清单和放行记录（`grants.json`）第一次变化前的版本 | 含加密文字的生效清单满 30 天照样清；放行记录只有摘要，留着 | 回滚时要从它看出那次写入改了什么 |
| 没退回过的接管批次：那次写入的全部副本，加上接管之后才开始管的文件第一次改动前的备份 | 也留 | `local.takeover_revert` 要用，清了就整批退不回去。只有整批退回成功才算不再需要，所以这部分占用一直都在，里面的加密内容也一直都在。失败后已经完整退回的接管不算 |
| 每个文件最新的 `baseline-*` | 也留 | 手改比对的基线，内容和现在的文件一样 |

**旧副本清掉以后，文件里的密钥怎么认**　放行过密钥的副本没有例外，满 30 天都清。改过名字的连接、在知识库里换过的值、人手写进去的新值，这时照样认得出来：要找的值从知识库来，现在的和以前的都找（§12.32）。会差在两处：

- 分不清那一行是不是人原来就有的，所以不自动去掉，提示里写明第几行，由人改。
- 这个落点已经不用这条连接，或者本机解不开知识库里的密钥：不当成没有，提示「本机查不了」，由人打开文件确认。新来的落点在那以前不能读这个文件。

**哪些算含加密条目**

条目在本机有的任何提交里加密过就算，和「谁能看到」同一个判断（§12.20）。加密之前写的副本也算进去。一个副本就是一个文件，里面只要有一处就整个算。

- agent 的文件：看回执里每个片段来自哪些条目。选过「不再管理」的那一处，原文还在文件里，之后的副本照样算，直到那一处被别的内容盖掉或文件没了。
- 生效清单只要引用加密条目就算，应用记录里的也算。所以清单里有加密文字的那段时间，**其他落点的手动写入也只有 30 天能逐字节回滚**，因为回滚要用清单的旧版本。
- `out/held/` 的副本，和第一次加密时从库里移走的明文原件：看路径属于哪个条目。
- 查不出哪些条目加密过（Git 读不了）时，这一次不按加密清，下次再查。显示那边正好相反，查不出来就全都不给看。
- Continuo 写进去之前文件里就有的原文，没有来源记录，不算。

**哪些算放行过密钥**

看回执，不看内容。同时写了放行记录（`grants.json`）和 agent 文件里一条连接的那次写入，就是放行。从那次写完起，这个文件之后的副本都算，整个文件一起，到下面两种为止：

- 收回放行，或者退回那次放行，那次写入之后的副本不再算。这两种写之前都找过一遍，没有剩下的密钥。文件里别的设置有同样内容、放行以前就在的，是人自己的，不算。
- 文件没了。

别的情况都接着算：连接换了地址或命令、从库里移除、不再归 Continuo 管，或者被人改过名字又恢复了一条。这时候值可能被人抄到了文件的别处，从记录上看不出来，所以宁可少留，不把密钥留过 30 天。代价是这个文件满 30 天的写入不能逐字节退回，`sync.undo_apply` 和手改比对不受影响。

- 放行之前的那份备份里没有密钥，不算。
- 一条连接要两个密钥、只确认了一个时，还没写进文件，不算。
- 放行时只写了环境变量名（`programs.toml` 的 `variables`）也算，从回执上分不出来。
- 人自己写在文件里的密钥没有来源记录，不算。

`sync.undo_apply` 不用这些备份，它从库的历史重新渲染，期限看应用记录。只有一种例外：那一轮换掉了 agent 自己的内容（§12.40），要放回去就得有那次的备份；清掉以后撤回会被拒绝，文件不动。

**不会动的**

- 回执和轮次记录：它们是所有权记录，只有路径和摘要，没有内容。放弃管理的记录、接管之后每个文件的变化过程、哪次写入归哪条应用记录，都从它们算出来，删了就会判断错。写入日志本身在写完时就已经清掉。
- 不认识的文件：只删回执里登记过、并且内容和登记的摘要一致的普通文件。换成软链、硬链接或改过内容的都留着，也不会顺着软链走。
- `state/takeover/` 里的永久备份。

**没有回执的副本**：写到一半失败、已经复原的写入，或写日志之前就被杀掉的，会留下没有回执的副本和临时文件。没有任何操作会用到它们，满 30 天就清，不管有没有加密内容。

**什么时候做**：操作结束以后，不影响它的结果。

- 会写的操作之后，成功失败都查。`sync.run` 也在内，包括后台那轮、没有新内容的和连不上远端的。
- App 打开后的第一次操作之后，读操作也算。CLI、Web 和 MCP 的读操作不触发。
- 没有满 30 天的副本时，只列目录、看文件的时间，不拿锁，也不读内容。
- 要清的时候才拿数据锁，拿不到就跳过，下次再来。上次写入或接管还没收尾时也跳过。
- 一次最多清 100 个，剩下的下次接着清。每个文件都是先确认没用了才删，中途被杀不需要恢复。

**清掉以后**：那次写入不再出现在 `local.receipts` 里，不传 `receipt` 的回滚也不会选它。即使后来的写入都退回了、文件又变回它写的样子，也一样。agent 的文件不动。

直接点名，或者不点名而能退的都到期了，`local.rollback` 和它的预览都返回 `not_found`，`details` 是 `{reason: "backup_expired", receipt, next}`，`receipt` 是到期的那次。`message` 写明「备份已经到期，不能逐字节退回」和还能怎么做：重新应用这个落点（`local.apply`）；那次写的文件放行过密钥时，还可以收回放行（`secret.revoke`）。

**备份里的明文**

- 备份里有原生文件的原文，可能含账号信息和用户自己写的密钥，只有本人可读（文件 0600，目录 0700）。
- 含加密条目的，和放行后写进原生文件的密钥值，最多留 30 天，到期后下一次触发时清。电脑一直没开、也没有任何操作时清不了。例外都在上面「到期也留下」的表里：没退回过的接管批次、每个文件最新的那一份、认密钥要用的那一份。`state/takeover/` 里的永久备份也不清：先放行、后来又做过一次接管的，那里面有密钥。
- 其他内容没有固定的最长时间：用得少的电脑要攒够 50 次；最后一次写某个文件的 `local.apply` 一直能回滚，备份就一直留；没退回的接管批次一直留。

**用例**：`v2_writer` 的 `writer_retain`（期限、只删登记过且没变的、没有回执的残留、上限、中途被杀、写入没收尾时不动），`v2_sealed` 的 `sealed_retention`（加密的差一天不清、满了就清，旁边的明文落点不受影响、照常回滚；接管批次一直留到退回；后来才加密的条目，和查不出历史的时候），`v2_c4_wiring` 的 `local_ops::retention`（两个条件各差一点都不清；还能回滚的和手改比对照常；清掉后列表、默认回滚、点名回滚都一致；轮次改过清单以后仍能回滚；接管之后又改过几次仍能逐字节退回，退回之后才清；触发时机和拿不到锁），`v2_sync_wiring` 的 `grant_shared::edited::an_old_release_is_known_after_the_copies_were_cleared`（连接改了名字，旧副本清掉以后照样认得出里面的密钥，新落点进不来），和 `grant_shared::expired`（放行过的文件差一天不清、满了就清，别的文件照常逐字节退回；到期的那次点名和预览都说清楚；收回以后的写入不再算；改过名字又恢复、连接移除以后照样算）。

### 12.47 本机记录写之前先查大小（`m1-state-limits`）

有几份本机记录只读到一个上限。以前写的时候不查：超过上限也写得进去，下一次就读不回来，之后什么都做不了。生效账本拆分后，对索引、应用记录和正文分别检查大小。

现在写之前先算大小，超过就返回 `too_large`，一个字节都不写。`message` 说是哪一份、会有多大、上限多少，`details` 是 `{path, size, most, next}`，`next` 是能做什么，CLI 和 App 都照样显示。

| 文件 | 上限 | 说明 |
|---|---|---|
| `effective.json` 生效账本 | 32 MB | 预览时就拒绝，不会先确认再失败；同步、应用、接管、放行都一样 |
| `grants.json` 放行记录，密钥身份的几份文件 | 50 MB | 只有摘要，正常到不了 |
| `state/effective/status.json` 同步记录 | 4 MB | |
| `state/takeover/state.json` | 16 MB | |
| `state/takeover/<批次>/backup.json` | 64 MB | 写第一个原生文件之前就查，并留出写完以后补回执编号的位置 |
| `state/import/pending.toml` 导入的进度 | 16 MB | 以前是 64 KB，大约 430 个文件的导入断在半路就接不上了 |
| `local.toml`、`state/repo.toml` 等小文件 | 64 KB | |
| `state/texts/` 里的一份正文（§12.48） | 64 MB | 一批里有一份太大，整批都不写 |

写入日志、回执和它们的备份、切换记录没有读取上限，不用查。

**账本已经超过上限**　只可能是以前的版本写的。它的摘要和回执对得上，就照常读，所以查看、回滚都还能用；再写时只许变小，不许变大。摘要对不上的，仍然是「不是这台电脑上次写的」。

**满了怎么办**　没有能让人马上腾出地方的办法，`next` 照实说：不在最近 50 次里的记录满 30 天以后，下一轮同步会清掉，原来被拒绝的内容那时自动写进去；在那之前这台电脑不写新内容，已经写好的照常用。到「本机应用」手动应用走不通：被拒的那一轮没有让知识库目录前进，手动应用要求它先在最新提交上。最近 50 条普通记录仍然占地方时，单靠等待不能解除限制。

**退回不查**　`changes.reverts` 有值的写入不查大小：退回去的是本来就有的内容，查了会停在写到一半的地方。

**改接口的地方**　上限和要说的话都在 `contract/limits.rs`。写入器对它写的每个文件查一次，`Ledger::change` 在算计划时先查一次；其余各份在自己的保存函数里查。新加一份有读取上限的记录，要在这里加一条。

**用例**：`v2_c4` 的 `c4_limits`（超过上限的一个字节都不写、同步被拒后满 30 天自动写进去、已经太大的照常读、能变小、变小以后还能退回去、不是本机写的仍然拒绝），`v2_sync_wiring::a_large_import_that_stopped_is_given_up`，`contract::limits` 和 `service::state` 的单测（其余各份）。

### 12.48 正文仓（`m1-ledger-split`）

生效账本格式 2 用写入回执校验 `effective.json`。账本索引保存落点、应用编号、时间、种类、提交、涉及的条目和文件、撤回关系及内容摘要。保留已开始的落点、冻结、固定版本和按实际文件记录的 `released_secrets`。放行痕迹不随备份过期，只有 Continuo 自己写掉并核对后或用户通过 `secret.revoke` 确认后才移除。没有旧格式转换。

- `state/texts/` 按 SHA-256 保存说明正文、技能文件清单、落点、前后版本和写入器备份、基线的文件原文。目录 0700，文件 0600。加密条目和放行过密钥的文件另加 12 个随机字符，分开存。向人展示的文件备份路径指向原文。写入日志仍自带写前和写后的全文。
- `state/applies/<编号>.json` 保存不可变的应用记录。列表读索引，撤回时单独核对那一份记录及所需的版本和正文。含加密条目的记录满 30 天不再允许撤回，索引中仍列出时标记 `expired`，点名撤回返回 `not_found` 和 `details.reason = record_expired`。已固定或冻结的当前版本另有引用。
- 预览只计算名称。写入先持久化正文，再持久化应用记录，最后把账本和原生文件交给写入器。清理按相反次序进行。持锁核对回执、当前账本和仍保留的备份与基线，包括其中引用的旧账本。事务未结束时不删正文。中断后可以留下多余文件。
- 每次读都核对摘要，不跟链接。落点记录可读时，缺失或损坏的笔记正文和技能清单从当初批准的提交取回。当前留底可用回执核对过的文件补回。重新写入或恢复时，只有和原摘要一致的内容才能补回，异常文件先移到 `state/texts/.damaged-*/` 单独保留。
- 一个落点无法还原时，保留原有引用，停下这个落点。`local.status.unavailable` 标出落点和原因，`error.details.reapply` 为真时，可用 `local.plan` 预览改动文件，`local.apply` 经本机机主确认后先备份再按知识库当前内容重新应用。其他独立落点照常同步和退回，退回不能改变读不出的引用。落点引用不明时暂停清理留用副本和推进检出。缺失的历史应用只影响需要它的撤回。
- 重建会换掉手改内容时，确认框会提醒并列出完整备份路径。写完后，`local.apply.backups` 按原文件路径给出同一份备份。重建写入的回执用 `rebuilt` 记下落点。退回这次写入只还原文件，保留重建后的可用记录。
- 损坏的落点已移出布局时，`error.details.abandon` 为真。用 `continuo plan --target ID --action abandon` 预览，`continuo apply --target ID --action abandon --plan SHA256` 提交。对应 `local.plan` 和 `local.apply` 的 `action` 都是 `abandon`。本机机主确认后，Continuo 放弃这个落点的管理记录，保留原处的文件、链接、共享文件的其他读者和放行过的密钥编号。即使 agent 目录已经没了也能放弃。
- 放弃过的落点重新回到布局时，`local.status.targets[].abandoned` 给出原因。普通 `local.plan` 和 `local.apply` 返回 `blocked`（`reason: abandoned`），`sync.run` 在 `apply.unreachable` 列出它，其他落点照常更新。在本机点「重新接管」预览并确认，接管成功才恢复写入。
- `local.receipts` 按条检查回滚依赖。所需的落点、应用记录或备份损坏时，该行的 `unavailable` 给出原因，回滚区仍可预览并退回其他写入。
- 清理逐份核对，读不出的备份清单按引用不明处理，普通原文先留，清单自身仍按原保留期限清理。清理出错或清单损坏会写进 `sync.status.cleanup`。旧落点记录只要提到后来加密的笔记或技能，连同标题、简介整份都按敏感内容处理。账本的 `private_texts` 只为含加密内容的落点另存它引用的私有原文名。某个落点读不出时保留它可能用到的原文，其他已不用的加密内容和放行过密钥的备份照常满 30 天清理。`sync.status.cleanup` 有提示时列出损坏原因和修复办法。
- 落点记录损坏，仍可在本机确认 `secret.revoke`。用放行记录和文件当前内容核对这次要收回的密钥。其他写入仍受落点暂停限制。
- 写入器的 `directory.json` 缓存按路径、变更集、轮次和批次定位回执。缺失、损坏或与回执目录不符时重读原件。没有锁的预览不重写缓存。写入前仍按回执原件核对。

用例见 `effective::texts`、`effective::store`、`v2_ledger_split`、`v2_writer`、`sealed_retention` 和 `grant_shared::expired`。

### 12.50 贴链接添加第三方技能（`m1-skill-links`）

还没装在任何 agent 里的技能，贴一个地址就能进知识库。拉取、核对、快照、锁和确认都是 §12.25 那一套，存下来的东西也一样，以后用 `vendor.update` 更新。

| 操作 | 权限 | 确认 | 做什么 |
|---|---|---|---|
| `vendor.preview_add` `{link, branch?, commit?, skills?, set?, only?}` | read + network + admin | 不需要 | 不带 `skills`：拉到隔离目录，列出里面的技能。带 `skills`：给出添加它们的差异和影响。都不写知识库 |
| `vendor.add` `{link, commit, skills, branch?, set?, only?, plan?}` | write + network | **每次都要**，有脚本、二进制等高风险内容时验证机主 | 一次提交存下每个技能的快照和锁，选了组合就同时放进去 |

**地址**　`https://主机/作者/仓库`、带 `.git` 的、`/tree/<分支、标签或完整提交>/<文件夹>`、`/blob/<…>/SKILL.md`、GitLab 的 `/-/tree/`、`git@主机:作者/仓库.git`，还有浏览器不显示 `https://` 时的 `github.com/…`。问号和井号后面的不要。分支名里可以有 `/`：先问来源有哪些分支和标签，取最长的那个。别的写法一律 `invalid_params`：本机路径、`file://`、`ext::`、`http://`、`ssh://`、带用户名或令牌的。主机要是一个名字：IP 不管怎么写（IPv6、十进制、八进制、十六进制）、`localhost`、`*.localhost`、`*.local` 都拒绝，一次也不去问。名字解析到哪里不查：公司自己的 GitLab 就在内网。

**先看**（不带 `skills`）

```json
{"source": {"repo": "https://github.com/art/paper-kit.git", "host": "github.com", "name": "art/paper-kit",
            "branch": null, "tag": null, "commit": "09fd…", "date": "2026-12-20", "folder": "."},
 "skills": [{"path": "skills/fold", "id": "fold", "name": "fold", "description": "…",
             "files": [{"path": "SKILL.md", "size": 120, "kind": "text"}], "size": 120,
             "programs": 1, "binaries": 0, "license": "MIT",
             "needs": [{"what": "environment", "text": "Needs macOS"}],
             "left_out": [".gitignore"], "pointers": [],
             "problem": null, "stored_as": null, "taken": null}],
 "more": 0}
```

| 字段 | 说明 |
|---|---|
| `files` | 存进知识库以后会有的文件。技能里的链接已经换成它指的东西，`size` 也按换过以后算；不能添加的技能列的是来源里原来的样子 |
| `files[].kind` | `text`、`program`（有执行位，或者扩展名是脚本，链接看两头的名字）、`binary`（不是文字）；`link` 只在不能添加的技能里出现 |
| `needs[].what` | `software`（头部的 `dependencies`、`requires`）、`environment`（`compatibility`）、`tools`（`allowed-tools`）、`file`（技能里的 `requirements.txt` 这类清单） |
| `license` | 头部写的，其次技能文件夹里的、仓库根的许可文件；认不出是 `SEE LICENSE IN <文件>`，没有是 `UNKNOWN` |
| `left_out` | `.gitignore`、`.gitattributes`：git 自己的设置，不存，不影响以后更新 |
| `pointers` | 只有 Git LFS 指针、没有真内容的文件。照指针原样存 |
| `problem` | 中文，这个技能为什么不能添加，点名是哪个文件。别的技能照常能加 |
| `stored_as` | 同一个来源、同一个文件夹已经在知识库里，叫这个名字。换新版本用 `vendor.update` |
| `taken` | 建议的编号 `id` 用不了：`used` 有同名技能，`deleted` 删除过同名技能。请人换一个 |
| `more` | 一个仓库最多列 200 个，还有几个没列 |

一个文件夹里有 `SKILL.md`，就不再找它下面的（例子、测试用的）。仓库根上的除外：整个仓库是一个技能时，下面的也列出来让人选。`node_modules` 不看。

**再看影响、添加**　`link` 传回 `source.repo`（只认仓库，不能再带 `/tree/`），`branch` 传回 `source.branch`（`null` 时传空串或不传），`commit` 传回 `source.commit`。`skills` 是 `[{path, id?}]`，不传 `id` 用建议的编号。`set` 是放进哪个组合，不传就只存进知识库；`only` 是给哪些 agent，写进组合的 `only`，不传就是用这个组合的所有 agent。预览返回和 `library.preview` 一样的字段（§12.14），多 `source` 和 `skills`。把同样的参数加上 `plan` 传给 `vendor.add`；返回和 `library.write` 一样，多一个 `ids`。

- 看过的不留在这台电脑上：确认时按 `commit` 再拉一次，提交号一样，内容就一样。这时来源拉不到是 `git_failed`，来源给不出这一版（作者强推后网站不再给单个提交）是 `not_found`，都什么也没存。拉的时候不占写锁，别的操作照常做。
- 锁里记不记 `branch` 看地址：`/tree/<分支>` 记，以后更新跟它；仓库地址、标签、提交不记，以后跟默认分支。
- 提交后和 `library.write` 一样跑一轮 C4。技能第一次放进 agent 的目录要新建链接，所以不管有没有程序都冻结，等人到同步页确认；以后更新时，纯文字的按规则自动生效，有程序的照样冻结。
- 只有这台电脑前的人能给地址：MCP 和后台调用这两个操作只得到 `needs_local_confirmation`，什么都不拉。网页能看，添加时同样是 `needs_local_confirmation`。

**拉取**　只许 `https` 和 `ssh` 两种协议；`file` 只在用例里有（特性 `test-mirror`，发布构建带上它就编不过）。

- 带出去的只有登录：git 的凭据程序、ssh 密钥。这个人给所有网站、给这个网站设的请求头和 cookie 都不带，也不跟随跳转。设置是按这一个完整地址给的，压得过这台电脑上任何一条 `http.*`。
- `git@` 用这个人自己的 ssh 命令（`GIT_SSH_COMMAND`、`core.sshCommand`、`GIT_SSH`），前面加上 `ForwardAgent=no`、`ForwardX11=no`、`ClearAllForwardings=yes`、`PermitLocalCommand=no`、`BatchMode=yes`。ssh 取先写的那个，所以他自己写的开不回来。命令不是以一个普通程序名开头的（带引号、先设变量），改用 `ssh`。
- 不弹登录窗（`GIT_TERMINAL_PROMPT=0`、`GCM_INTERACTIVE=never`、`GH_PROMPT_DISABLED=1`）。有密码的 ssh 密钥要先放进 ssh-agent。
- 只取那一个提交，不拉别的历史、子模块和标签。来源不给单个提交就说给不出来，不退回去拉全部历史。
- 问分支最多 1 分钟，拉取最多 5 分钟，下载最多 1 GB，随时能取消。

**隔离目录**　每次看、每次确认都新建 `~/.config/continuo/cache/vendor/look-*`，成功、失败、取消、超时、磁盘满都随这次调用删掉。用着的目录里有一个加了锁的 `mark`；没有锁的是被杀掉的程序留下的，下次看的时候一起删。所以留下的锁文件挡不住同一个仓库，两个人同时看同一个仓库也互不相干。

**先查再落盘**　文件名、大小、链接指到哪，都从 git 的清单里查，不先写出来。能存的技能才把自己的文件夹写到磁盘上，别的文件夹不写。同一份内容被几个路径或链接用到，每个都算一次大小。一次看的技能加起来也不能超过 200 MB、10000 个文件，超出的写明单独贴它的地址。写出来时不读这台电脑的 git 配置，`.git/info/attributes` 关掉换行转换、编码、关键字和过滤器，所以拿到的就是来源存的字节。

**拒绝**　`problem` 里会说清楚的：链接指到技能外面、绕圈、指空；子模块；`.git`、`.gitmodules` 这类 git 自己的文件；文件名里有控制字符、看不见的字符、只差大小写；像密钥的内容或某台电脑上的位置；提示里藏着零宽、改变方向、标签类字符；超过 200 MB 或 10000 个文件；`SKILL.md` 自己是链接，或者超过 8 MB、看不全。链接先换成它指的东西再查，两头的名字哪个像提示、像程序都算。仓库里的文件多到列不完的，返回 `too_large`，请人贴里面某个文件夹的地址。

人能自己处理的错误，`details` 是 `{"reason": "link", "next": "…"}`：`message` 是出了什么事，`next` 是怎么办，都是中文，页面照原样显示。错误码：`invalid_params` 地址不对，`not_found` 没有这个分支、文件夹或技能，`already_exists` 编号或来源已有，`blocked` 技能有问题，`too_large` 加起来太大、来源太大或列不完，`git_failed` 拉不到，`io` 磁盘满了。

- 命令行：`continuo vendor add 地址` 看有哪些技能，加 `--skill 文件夹[=编号]` 看影响；`continuo vendor add 仓库 --commit OID --skill 文件夹[=编号]… [--set 组合] [--only agent]…` 添加。
- **用例**：`v2_links`（用本机裸仓当来源），`vendor::{fetch,look}`、`service::link_ops` 的单测；命令行的 `v2_source` 用一个假的 `ssh` 看带出去了什么。

### 12.51 命令型连接选择本机程序（`m1-grant-programs`）

本节更新 §12.7、§12.15、§12.32 的命令放行规则。查找程序不运行它。页面不用引导人编辑本机文件。

**列表**　`secret.list` 的 `uses[]`、`first[]`、`again[]` 和 `alone[]` 每行可带 `program`。网址型、还不能判断的和旧版返回可为 null 或没有。命令型的例子如下。

```json
{
  "program": {
    "command": "npx",
    "args": ["-y", "@scope/x"],
    "warnings": ["npx 会下载并运行代码", "第 1 个参数 -y：这段代码不归 Continuo 管，它以后变了不会再问你", "第 2 个参数 @scope/x：这段代码不归 Continuo 管，它以后变了不会再问你"],
    "candidates": ["/opt/homebrew/bin/npx", "/usr/local/bin/npx"],
    "selected": null,
    "needs_choice": true,
    "fixed": false,
    "error": null,
    "error_in": null
  }
}
```

- `command`、`args` 是命令和按顺序分开的参数。`warnings` 逐行展示，确认框由后端列明程序路径、参数、这些提醒和密钥去向。`error` 为非空文字时放行不了，显示原因。也保留用处的 `why` 和原有状态、操作限制。
- `program.error_in` 无错误时为 null，旧版可缺省。有错误时为 `"program"` 或 `"arguments"`。前者表示所选程序无法使用，如文件已删、不可执行或没有读取权限。只要 `fixed` 为 false 就可换成别的程序，单条、批量和重新放行照常传新 `program_path`，后端按新路径重新核对。后者表示参数或连接设置有问题，换程序无效，按 `error` 提示改连接。固定路径仍需在知识库里修改。
- 参数指向库内已有文件时绑定内容。以 `./`、`../` 开头或含 `..` 路径段时必须能找到库内文件。其他参数按原样传给程序，逐项提醒外部代码变化不会再问。库里以后出现同名文件，去向改变，需要重新放行。
- 参数按名称和值一起检查。只有开关没有值、布尔词（`true/false`、`on/off`、`yes/no`）、不超过 8 位的整数、以 `/`、`~`、`./`、`../` 或 `${home}` 开头的路径、纯变量引用，以及 `Bearer`、`Basic`、`Token` 加变量引用（前缀不分大小写）可免于名称检查。已有密钥格式一旦命中，仍按密钥处理。JSON 参数逐层看键名，命令串检查内部的赋值、选项和请求头，命中时整项隐藏。显示时还会隐藏至少 20 位、含字母和数字的片段（路径、网址、包名、镜像名除外），这项遮盖不影响导入和放行，也不改读回用于核对的参数。
- 参数里直接写密钥（如 `-e` 后的敏感赋值或 `--header` 后的认证头）会挡住这一条。列表、预览和确认只显示名称和「（不显示）」，命中密钥格式的整项隐藏。可改用环境变量，命令型连接的环境变量支持在密钥引用前保留 `Bearer `、`Basic ` 或 `Token `。不支持的环境变量写法在导入预览的 `grant_warning` 和放行列表的 `why` 里给出同一原因。
- `fixed` 为 true 时连接已指定程序路径，只展示 `selected`。否则 `candidates` 是去重的绝对路径，先列本机已有选择，再查 /opt/homebrew/bin、/usr/local/bin、/usr/bin、~/.local/bin、~/.cargo/bin、~/.bun/bin 和当前 PATH。已有有效选择或只有一项时 `selected` 是预选路径。没有预选时 `needs_choice` 为 true，多项让人选，零项让人填绝对路径。能选或填的首次放行也列入 `first`，可与网址型一起勾选。
- **单条和单独重新放行**　`secret.grant` 参数 `{id, target, entry?, program_path?}`。**批量首次和批量重新放行**　`secret.grant_again` 参数 `{items?: [{target, entry, program_path?}]}`。选中或填入的程序按绝对路径原样传回 `program_path`，包括链接本身。已有预选可省略，固定路径和网址型不用传。共用一份配置的同一处只选一次，同一落点同一命令应选同一路径。程序内容变化沿用 `alone` 的 `program` 原因，走单独重新放行。
- 确认前重新核对程序和去向。命令只写名字时，本机选定的路径与这一处放行在同一事务写入，权限 0600，不同步。链接按最终可执行文件内容绑定。放行仍要机主验证，MCP、网页、后台不能确认。不能放行时可直接显示错误的 `message`。
- **导入**　`import.batch_preview.items[]` 增加可选的 `grant_warning` 字符串。非空时默认不勾，显示「接管以后会用不了」和原因（也列入 `warnings`，不用重复展示）。仍按原有 `selectable` 决定能否手动选。能在放行时选或填写路径的不属于这一类。网址型连接和 `mcp-remote`（含带版本号的写法）都要求固定主机和 HTTPS，仅字面回环地址 `127.0.0.1` 和 `[::1]` 可用 HTTP。其余程序的网址参数仍按普通参数提醒。
