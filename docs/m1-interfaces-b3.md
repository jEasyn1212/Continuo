# M1 接口交接说明 · B3（适配器宿主与共享资源规划）

> 本文件是 `docs/m1-interfaces.md` 的 B3 补充章节（待集成人合并进主文档）。
> 代码真源在 `crates/continuo-core/src/v2/adapter/{manifest/,transforms/,host/,planner/}`。
> **B4（Claude Code）、B5（Codex）、B6（Hermes）三份第一方清单可直接按本文并行开工。**

---

## 1. 模块总览（`V/adapter/`）

| 模块 | 职责 | 主要公开 API |
|---|---|---|
| `V/adapter/manifest/` | 独立清单 API、清单解析校验、版本变体选择、`targets.x.<agent>` / `mcp.x.<agent>` 校验、`DeclarativeAdapter` | `ADAPTER_API`、`validate`、`validate_target_extension`、`validate_mcp_extension`、`load`、`DeclarativeAdapter`、`version::{Version, VersionReq}`、`extension::{ExtensionSchema, ExtensionField, ExtensionType}` |
| `V/adapter/transforms/` | 内置纯变换与物化器（`MarkedBlock` + `StructKey` + MCP 编解码） | `marked::{START, END, extract, splice}`、`structured::{parse_pointer, encode_pointer, canonical_digest, parse_document, extract, apply, serialize_document}`、`mcp::{McpCodec, StdioFields, HttpFields, SecretStyle, EncodedMcp, DecodedMcp, merge_entry_preserving_unknown, mcp_effects, find_secret_handles}`、`materialize`、`fragment_sha256`、`changeset`、`derive_effects`、`check_owned`、`fragment_effects` |
| `V/adapter/host/` | 适配器宿主：插件注册与哈希钉住、缺插件 / 未知版本只读策略、导入和渲染前字段过滤与密钥句柄替换 | `AdapterHost`、`AdapterStatus`、`HostView`、`MemNode`、`SecretLedger`、`SecretRecord`、`SecretBytes`、`HostImportResult`、`HostRenderResult`、`filter::{filter_structured_file, sanitize_mcp_fields, sanitize_url_string, is_symbolic_ref}` |
| `V/adapter/planner/` | 共享资源规划器：按物理路径（解析父目录软链）和片段 locator 归并多落点计划、展开 Copy 技能并校验摘要、阻断装法/内容冲突、识别读者扩大并报告 `VisibilityExpansion` | `TargetPlan`、`KnownReader`、`PhysicalPaths`、`PlanConflict`、`MergedPlan`、`MergeOutcome`、`plan`、`inspect` |

---

## 2. 独立清单 API（Adapter API 1）—— B4 / B5 / B6 编写指南

### 2.1 顶层与各节 Schema

```toml
# 必填外层标识（格式 v1 第 7 节只检查这三项，其余由本清单 API 校验）
id   = "codex"                  # format-1 ID，必填
name = "Codex"                  # 非空字符串，必填
api  = 1                        # 必须为 1；其他正整数 → blocked；<=0/非整数 → invalid_params

# 可选版本与排除规则
supported_versions = ">=0.100, <1.0"  # 可选 semver 范围；不匹配或无法解析 → 自动降为只读
require_version    = false            # 默认 false；true 时 version = None 也只读
exclude            = ["auth.json", "sessions", "memories", ".env"]  # 自动加入所有 instance.home 的 PathScope.exclude

[detect]                        # 必填（禁止 binary / version / home_env，出现即 blocked）
home                = "~/.codex"      # 必填，必须以 ~/ 开头
profiles_dir        = "profiles"      # 可选（Hermes）：扫描 <root>/profiles/<id>/ 作为具名 profile
profile_file_suffix = ".config.toml"  # 可选（Codex）：扫描 <root>/<id>.config.toml 作为具名 profile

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

### 2.2 路径模板规则

- `<rel>`、`{home}/<rel>`：落在 `instance.home` 下。
- `{profile_root}/<rel>`：当 `instance.native_profile = None` 时落在 `instance.home/<rel>`；当 `Some(p)` 且声明了 `[profiles] dir = "profiles/{native_profile}"` 时落在 `instance.home/profiles/<p>/<rel>`。
- `~/<rel>`：落在 `user_home/<rel>`（由 `AdapterHost` 通过 `DeclarativeAdapter::with_user_home` 传入，单测未传时按 `detect.home` 深度从 `instance.home` 推算）。
- 模板中禁止 `..`、`\`、绝对路径 `/` 和未定义占位符；`{native_profile}` 必须是合法 format-1 ID。

### 2.3 三家第一方清单要点速查（B4 / B5 / B6）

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

---

## 3. 宿主过滤与句柄替换（`V/adapter/host/`）

### 3.1 导入路径（`HostView` + `AdapterHost::import`）

1. `AdapterHost::scope(&instance)` 从清单生成 `InstanceScope { read, write, fields }`。
2. 磁盘上使用 `HostView::open(&scope.read, &scope.fields)`（Unix 固定根句柄 `openat(O_NOFOLLOW)`，按请求路径和真实物理路径双重匹配 `FieldRule`，满足审查第 19 项）；纯单测使用 `HostView::from_memory(&scope.read, &scope.fields, nodes)`。
3. **带 `FieldRule` 的结构化文件**：
   - 宿主先解析为 JSON/TOML/YAML，只保留匹配 `FieldRule.portable`（支持 `*` 通配，例如 `/mcpServers/*/url`）的字段，丢弃 `oauthAccount`、`projects` 等非可移植字段并记录受管对象内被剥离的未知键名。
   - 再对匹配 `FieldRule.secret` 的字段做句柄替换（HTTP 敏感头、stdio 敏感 env、URL 内嵌用户密码和敏感查询参数 `token`/`key`/`secret`/`password`/`auth`），保留已符号化的 `${env:...}` / `${secret:...}` / `${VAR}` 引用和 `Bearer ` 前缀。
   - 最后做纵深全树 `redact::suspect` 扫描，确保任何疑似凭据都不会原样流给适配器；序列化回原格式字节再交由 `Adapter::import` 读取。
4. **无 `FieldRule` 的普通文件**：与 `ScopedView` 一致，命中 `redact::suspect` 直接 `Code::Blocked`。
5. `AdapterHost::import` 负责把宿主记录的被剥离字段回填到 `ImportItem.untranslatable`，并断言整个 `ImportSet` 序列化结果不含任何已捕获密钥原值。

### 3.2 渲染路径（`AdapterHost::sanitize_target` + `AdapterHost::render`）

1. 缺插件：`AdapterHost::resolve` 返回 `AdapterStatus::Missing`，`AdapterHost::render` 返回带 `Support::Blocked` 和 `EffectKind::Unknown` 的空计划，零写入。
2. 未知版本：`AdapterHost::prepare_instance` 强制 `instance.read_only = true`，写范围为空，`render` 报 `Blocked` + `EffectKind::Unknown`，导入仍可正常只读运行。
3. 哈希钉住：`AdapterHost::register_trusted(manifest_text, "sha256:<HEX>")` 校验 SHA-256，不符拒绝（`Code::Blocked`）。
4. 渲染前净化：`AdapterHost::sanitize_target` 先用清单校验 `target.extension`（拒绝未知选项、密钥引用、疑似凭据、本机绝对路径），再筛查常驻/按需笔记，最后过滤 `ResolvedMcp.fields` 只留可移植键与清单声明的 `x.<agent>` 键、把任何原值密钥替换成 `${secret:host-secret-N}` 句柄后才调用 `adapter.render`。

---

## 4. 结构化变换与旧 MCP 编解码（`V/adapter/transforms/`）

- `transforms::materialize` 和 `transforms::fragment_sha256` 已接入 `FileOp::StructKey`（JSON / TOML / YAML）：
  - JSON：RFC 6901 指针局部更新，保留其他顶层键和兄弟服务。
  - TOML：`toml_edit` 局部更新（提取自 `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`），保留注释、格式和无关表。
  - YAML：仅重写受影响的顶层块并重解析核对等价（提取自 `crates/continuo-core/src/adapters/mcp.rs @ fb30d4a`），无关块逐字节不动。
  - `StructKey.value == Some(Value::Null)` 明确拒绝（`Code::InvalidParams`，对应审查第 16 项），消除与 `None`（删除键）的往返歧义。
  - `fragment_sha256(StructKey)` = 规范 JSON 值（键排序）的 `sha256_hex`，键被删除时为 `None`。
- `transforms::mcp::McpCodec` 统一承担三家 MCP 编解码，渲染和导入都报告 `EffectKind::McpConnection`，绑定 `${secret:...}` 时同时报告 `EffectKind::SecretDestination`（描述中绝不含密钥原值）。

---

## 5. 共享资源规划器（`V/adapter/planner/`）

调用 `planner::plan(&targets, &known_readers, &resolver, target_view, skill_sources, &owned)` 或只读检查 `planner::inspect(...)`：

1. **物理路径归并**：通过 `PhysicalPaths::from_fs()`（解析父目录软链，不解引用叶子本身）或 `PhysicalPaths::from_aliases(...)`（单测用）把多落点路径归一化为物理路径，同一物理文件最多写一次。
2. **片段归并**：同一物理文件的不同 `locator`（多个 `MarkedBlock` 或多个 `StructKey`）折叠进同一条 `FileChange`；相同 `locator` 内容一致时合并 `readers` 和 `sources`，内容不同报 `PlanConflict::Content`（`Code::Blocked`）。
3. **装法冲突阻断**：同一物理技能目录上同时出现 `Symlink` 与 `Copy`（含同路径 `Symlink` vs `Dir`/`WholeFile` 以及祖先 `Symlink` vs 子路径 `WholeFile`）→ `PlanConflict::InstallMode`（`Code::Blocked`）。
4. **Copy 技能展开**：对 `SkillInstall::Copy` 的占位 `Dir` 操作，从已批准 `skill_sources` 逐文件读取并核对 `len` 和 `sha256` 后展开为 `Dir` + `WholeFile`（保留执行位并检测 `SKILL.md` 超出 `name`/`description` 的 frontmatter → `EffectKind::ToolPermission`）。
5. **读者扩大须确认**：若某片段含 `Layer::Persona` / `Layer::Project` 来源，且该物理路径存在作者落点之外的其他读者（同布局其他落点的 `read_paths` 或 `KnownReader`），自动补充 `EffectKind::VisibilityExpansion`（`Tier::Confirm`），由 `Service::call` 强制本机确认。
6. **最后读者删除与手改保护**：仍有其他启用落点需要的共享资源不会被单个落点的 `Remove` 删掉；无所有权的 `Remove` 报 `PlanConflict::UnownedRemoval`；合并后统一运行 `transforms::check_owned`、`derive_effects` 与 `fragment_effects`。

---

## 6. 待集成人（D1）处理的契约 / 接线建议

以下改动超出 B3 允许修改的目录范围，B3 已通过兼容方式完成全部验收，建议集成人合并时按需跟进：

1. **`V/contract/view.rs`（`ScopedView::with_fields`）**：目前 `ScopedView::filtered` 仍返回 `not_implemented("host field filtering...", "B3")`。建议 D1 在 `import_ops` / `native_ops` 接线时改用 `adapter::host::HostView`（或让 `ScopedView` 委托 `adapter::host::filter`）。
2. **`V/contract/plan.rs`（审查第 16 项）**：B3 已在 `transforms::structured` 拒绝 `StructKey.value = Some(Value::Null)`（`invalid_params`），消除空值变删键的歧义；若希望类型层彻底杜绝，可在集成阶段把 `Option<Value>` 升级为显式 `enum StructMutation { Set(Value), Remove }`。
3. **`V/adapter/first_party/mod.rs`**：B4、B5、B6 交付后由集成人在 `BUILTIN` 登记 `codex`、`hermes` 清单。
4. **`V/service/handlers.rs`**：后续接入 `adapter.list` / `adapter.install` / `adapter.trust` 及多落点 `local.plan` / `local.apply` 时，直接路由到 `AdapterHost` + `planner::plan`。
