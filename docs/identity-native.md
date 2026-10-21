# 身份、预设与原生 profile 投递

日常流程是在 Continuo 管理并应用配置，在各 agent 的 desktop / gateway 中继续工作。应用身份无需工作目录或启动参数。agent.prepare 保留为高级接口，不执行 agent。

内容、组合关系和因果历史以文件为真源，SQLite 为辅助索引，详见 [Markdown 真源](markdown-source.md)。预设是独立组合层与主导航入口，不属于身份字段或身份的子页面。

## 内容模型

- prompt：名称、用途、正文。身份的 prompt_ids 按顺序组合，随身份常驻。原有 identity.instructions 保留为补充提示词，不自动迁移。
- reference：名称、读取条件说明、正文。身份的 reference_ids 只生成名称、用途和读取路径；正文单独落盘，不使用会展开全文的 @import。
- identity：补充提示词、提示词组合、References、skills / 能力、MCP 关联。
- preset：可选一个身份，以及额外提示词、References、skills / 能力、MCP。同类绑定去重，提示词顺序为身份补充、身份提示词、预设额外提示词。关系失效或并发版本未解决时阻止投递。
- Skills 包括依赖，先校验内容审核与适配性；正文写入各自 SKILL.md，不拼入常驻指令。依赖读取入口放在 skill 正文中，仍然按需读取。
- 身份安装页和 Agent 配置通过完整应用接口同时处理身份、References、Skills 与关联 MCP；缺少映射、注册名冲突或适配不支持时先显示阻碍，整次操作不写入。用户可明确排除 MCP，单独应用身份资源。旧的配置接口保留独立身份投递兼容；已完整应用的目标后续刷新沿用完整模式。

同步的是内容对象与因果版本。目标路径、profile 绑定、文件备份和投递状态均为设备本地元数据，不进入同步事件。账号凭据、运行历史、自动记忆不读取、不搬运。

## 本机目标与实际路径

身份是 Continuo 的可复用内容；native profile 是 agent 的本机配置 / 状态实例，两者分别建模。

| Agent / profile | 身份文件 | skills | References |
|---|---|---|---|
| Claude Code 配置实例 | `<CLAUDE_CONFIG_DIR>/CLAUDE.md，默认根 ~/.claude` | `<配置根>/skills/continuo-<UUID>/SKILL.md` | `<配置根>/continuo-references/<UUID>.md` |
| Codex 配置实例 | `<CODEX_HOME>/AGENTS.md，默认根 ~/.codex；已有 AGENTS.override.md 时明确选择它` | `标准 ~/.agents/skills；自定义 CODEX_HOME 使用其 skills 兼容目录` | `<配置根>/continuo-references/<UUID>.md` |
| Hermes default | `<根>/SOUL.md，默认根 ~/.hermes` | `<根>/skills/continuo-<UUID>/SKILL.md` | `<根>/continuo-references/<UUID>.md` |
| Hermes 具名 profile | `<根>/profiles/<名称>/SOUL.md` | `<根>/profiles/<名称>/skills/continuo-<UUID>/SKILL.md` | `<根>/profiles/<名称>/continuo-references/<UUID>.md` |

配置根可显式指定。Hermes discovery 只识别带原生配置标记的目录，不读取标记文件内容；仅含日志的目录不会被当作 profile。目录必须已经存在，在 agent 中创建 profile 后再绑定。Codex 命名配置 profile 共用全局身份文件，本轮不冒充独立身份目标；独立实例需选择不同 CODEX_HOME。Claude 独立实例也使用不同配置根。

投递只发生在当前执行设备。不推断 desktop 连接哪个远程 gateway，不切换 agent 的 sticky profile、Bot、账号或正在运行的会话。用户需选择实际运行 agent 的设备与配置实例。UI 显示完整路径和指令入口：Claude 常驻用户指令、Codex 开发者指令、Hermes 系统身份；三种原生入口的消息优先级不同。

## 投递、更新与恢复

1. target.discover 查看 profiles 与具体路径；target.map 保存本机目标，target.list 获取绑定与已解除记录。目标名称可编辑；未投递目标可调整路径、agent 和 profile。已投递目标改路径或 profile 前必须 rollback。target.remove 需确认，只解除管理关系，原生文件与撤回备份保留；target.restore 恢复管理关系但不写原生文件。两者使用目标 revision 校验。
2. configuration.preview 为身份或预设生成常驻内容、按需索引及修改前后完整差异，不写入文件。
3. configuration.apply 匹配所预览的来源、目标、上次投递版本与文件内容摘要。只替换原生指令的 continuo:identity:start/end 标记区块，保留区块外原文；资源路径撞到不属于 Continuo 的文件时阻止写入。拒绝符号链接、硬链接、特殊文件与路径穿越。
4. configuration.inspect 分别报告文件状态、来源是否变化和加载条件，不凭文件存在宣称当前会话已加载。
5. configuration.refresh 在明确编辑后更新已经应用过、启用自动更新且未被外部修改的目标。自动更新在「Agent 配置 → 本机实例」按实例独立设置，通过 target.settings 的 expected_revision 校验持久保存；旧目标默认启用。此设置只属于当前设备，不进入可同步内容，也不写 agent 原生文件。更新执行时在本机锁内再次检查策略，避免关闭后仍由已排队的刷新写入。界面保存身份、提示词、References、预设会请求 refresh；接口修改会按已有实例策略检查；界面可见且无草稿或长操作时，每约 3.5 秒检查直接 Markdown 编辑、其他接口修改及同步导入。关闭界面后不创建常驻守护进程，可通过 configuration.reconcile 显式检查。关闭自动更新不限制明确的手动预览与应用。
6. configuration.rollback 回滚最近一次投递，恢复准确原文；若文件被外部修改则拒绝覆盖。多文件更新使用私有持久 journal、本机锁、SQLite 事务与中断恢复检查。本地备份不加入同步。

仅资源正文变化且常驻文件不变时，报告 on_next_resource_read：下次读取获得新内容，当前上下文已有旧内容仍保留。常驻指令变化报告 new_session_or_restart_required。尚未实现真实 agent 的运行中重载控制或加载回执，不自动 restart、compact 或操作 gateway。

reference.read 提供 agent 按需读取正文的共享接口。原生投递也提供文件读取路径，无需把 Continuo MCP 当作使用身份的前提。App、Web、CLI、MCP 都经 Service::call 与共享操作目录；原生预览和写入需要 admin，写入还需要 writes。

## 参考与验证

投递体验参考 CC Switch 已下载版本 2db86e94da13365caae55bb08d09295e31500d21 的 prompts；渐进披露参考只读查看的 my-hub 文档与生成逻辑。本轮无源代码复制、个人内容导入或旧项目改动。

- [Hermes profile](https://hermes-agent.nousresearch.com/docs/user-guide/profiles/)
- [Hermes SOUL 加载时机](https://hermes-agent.nousresearch.com/docs/guides/use-soul-with-hermes/)
- [Codex 指令发现](https://learn.chatgpt.com/docs/agent-configuration/agents-md)
- [Claude 指令与 imports](https://code.claude.com/docs/en/memory)

验证使用临时配置目录、临时 bare Git 仓库和隔离 loopback Web/MCP，不使用真实 profile 或私人同步仓库。

新增 prompt、reference、preset 对象需要各设备使用支持本轮模型的客户端。旧版会拒绝未知类型；应升级客户端，不删除新记录绕过检查。

完整 Skill 包使用原始目录名称与整个目录链接，保留附属资料、脚本、二进制及执行位；原生写入/回滚仍使用同一 journal。上表 continuo-UUID/SKILL.md 仅描述旧文本能力的兼容投递；完整包详情见 [Skills](skills.md)。

## 安装视图与 agent 调用接口

身份页分为「安装 / 仓库」，预设保持独立。安装页在当前执行主机选择实例/profile 或虚拟工作区，独立展示原生当前文件与生成后的完整文件，支持常驻指令和 Reference 正文文件切换以及前后差异。References 仅按需读取；界面预览正文不会将其加入常驻指令。

- `identity.scopes`：列出当前主机登记实例和工作区，工作区独立于实例。
- `identity.scope_inspect {scope_id}`：读取真实原生指令与已应用 Reference 文件，报告缺失、外部修改和不可安全读取的文件。原生读取不依赖组合成功，不使用备份代替实时内容。
- `identity.scope_preview {scope_id,id?}`：实例传入身份或预设 ID；工作区按自身 Markdown 配置组合，无需传 ID。返回完整应用文件和差异。
- `identity.scope_apply {scope_id,id?,plan_digest,confirm_apply}`：验证实例摘要后沿用配置写入器；工作区沿用不可变生成器，保留旧目录。
- `configuration.rollback_preview {target_id}`：预览撤回上次应用的完整修改，再用既有 `configuration.rollback` 和 `expected_revision` 恢复。多次应用时回到上一个版本，不等同于一次删除全部应用历史。

这些操作由 `Service::call` 及统一 catalog 提供给 CLI、MCP、App 和 Web，并要求原生管理权限；读取权限和写入权限分别校验。`scope_id` 为 `target:<UUID>` 或 `workspace:<UUID>:<agent>`。文件和本机路径只在当前连接中展示，不写入可同步配置。

工作区生成预览中的 `identity_files` 仅包含指令和 References；不读取或返回 MCP 原生凭据、源码或内部会话。实际读取针对上次生成目录，来源变更后可先比较再生成新目录。当前文件不是原生完整系统提示词快照；`current_session_verified:false` 明确不证明某个正在运行的会话已加载。

## 完整应用与来源检查（2026-10-15）

`identity.bundle_preview {scope_id,id?,include_mcp?}` 返回常驻文件与 References 差异、Skills、逐项 MCP 计划及阻碍，缺省包含 MCP。MCP 值保持隐藏，仅展示注册名称、文件位置和变化字段。`identity.bundle_apply {scope_id,id?,plan_digest,confirm_apply,include_mcp?}` 核对相同范围与精确预览。实例在同一本机锁、文件 journal 和 SQLite 事务中发布身份、资源、MCP 文件及安装元数据；失败或中断恢复会同时还原文件和元数据。撤回恢复上次应用之前的文件与 MCP 管理状态，外部修改仍阻止覆盖。

工作区使用现有不可变目录生成器，一次生成身份资源与已选择 MCP 配置；旧目录保留。Claude Code/Codex 支持工作区 MCP，Hermes 明确报告不支持，可转到实例配置或明确排除 MCP。手动停用的 Skills/MCP 保留停用；不覆盖未接管的原生连接。重复应用没有变化时不制造额外撤回版本。

`configuration.reconcile {}` 需要 writes/admin，只更新已应用且启用自动策略的实例；返回 updated、pending_apply、external_changes、blocked 或 files_current，并区分下次读取与新会话/重载。直接修改 Markdown 保留因果版本；接口保存成功后附带 configuration_updates，投递失败不冒充内容保存失败。同步导入在下一次检查中按相同策略处理。本机索引升级至 10，旧 writer 被阻止，避免丢失完整应用的私有元数据；可携带 Markdown 与 Skill 同步协议不变。
