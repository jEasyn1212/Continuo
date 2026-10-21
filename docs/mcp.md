# MCP：仓库与原生安装

MCP 与 Skills 使用相同的「安装」「仓库」入口及固定页头。仓库保存可迁移定义，安装查看执行主机上实际的 agent 实例/profile，或独立工作区的 agent 原生配置。App、Web、CLI、供 agent 调用的 MCP 工具均经 Service::call；SSH 下文件位置和环境变量属于远端执行主机。

## 存储与配置边界

MCP 定义仍以 Markdown 的 frontmatter 为真源，参与加密 Git 同步。内容包括名称、说明、server_key、stdio/http、程序名称提示、不含凭据和查询参数的 HTTPS endpoint、所需环境变量名称。删除及并发版本遵循现有因果历史；不会用最后修改时间选赢家。

可执行文件、argv、cwd、环境引用、HTTP header 引用和 bearer token 引用属于设备映射；不进入 Markdown 或同步事件。SQLite 是辅助索引，`.continuo/local-state.json` 保留本机设置以供重建。索引及 writer fence 当前为 9，防止旧客户端丢失 MCP 安装状态；Skill Git 协议仍为 2。

映射仅接受引用：`env_refs: {TOKEN: "env:MY_TOKEN"}`、`header_refs: {"X-Key": "env:MY_KEY"}`、`bearer_env: "env:MY_BEARER"`。不在 UI 填 token 值，不读取 agent 的 `.env`、auth.json、keychain 或账户会话。原生配置由 agent 自己解析变量；Continuo 只能验证格式，不能保证当前 agent 进程拥有这些变量。stdio 检查只从服务进程读取明确引用的环境变量，其他变量不继承。npx/uvx 等程序需要 PATH 时，应显式设置 `PATH=env:PATH`。

从原生配置纳入管理时，只将可携带的定义写入 Markdown，本机程序位置留在本机映射，原始参数与 env/headers 及原生专用字段留在原生配置和设备备份。默认预览隐藏所有原生字符串和数值，包括未知字段；不会按字段名猜测哪些值是秘密后再暴露其他值。原生参数与认证只留在实例私有快照，不进入通用 mapping/prepare/probe 接口；原实例可按完整快照启停。要跨设备安装、独立导出、修改运行配置或做检查，必须手动补齐映射的完整参数和认证引用。已有 literal 认证不会自动变为可移植凭据：在另一台设备须重新配置认证。URL 含凭据或查询参数的原生连接不能直接导入可同步定义。

本机状态与恢复备份是明文，目录/文件使用 700/600；没有新增 OS 秘密存储或静态加密承诺。加密 Git 后端只上传事件及已支持的包对象，不上传 local-state、SQLite、原生文件、安装备份或 journal。

## 安装状态与操作

- **已安装**：原生配置中存在这一连接，不代表 agent 已加载、连接成功、OAuth 完成或工具已授权。
- **已安装 · 原生停用**：原生字段 enabled=false。明确启用会改为启用状态。
- **Continuo**：有明确安装/纳入管理记录。单凭相同名称或相同字节不会自动接管。
- **仓库**：定义已保存，可为此实例配置并启用，还没有此实例的管理绑定。
- **外部配置**：原生已有连接，支持隐藏值预览，须明确纳入管理才启停。
- **外部修改**：当前条目与管理记录不一致，阻止覆盖；可解除管理并保留原生配置。

启用/禁用先生成预览，再确认应用。预览摘要绑定目标版本、定义版本、本机映射版本、管理状态和原生文件全部字节；提交时重新校验，变化则拒绝。旧注册名称变化时，移除原有受管键并检查新键没有被占用。配置被外部改动、同名外部连接、畸形文件、符号链接和硬链接均阻止写入。

只合并目标 MCP 条目，其他模型配置及连接保留。Codex TOML 用 toml_edit 保留无关格式和注释；Hermes 只改常规顶层 mcp_servers 块，保留其他 YAML 文本，无法证明安全的特殊结构拒绝写入。MCP 块内部注释可能规范化。原生专用字段如 timeout、tools、sampling 和未知字段在更新时保留；与变更后传输方式冲突的核心字段会移除。预览显示字段名变化，认证字段被替换时单独提醒。

仅改名称、描述或程序提示时保留原有认证和原生条目。映射/实际连接字段变化时，安装页显示更新入口，按本机映射生成配置；已有 literal 认证需要先迁移为明确变量引用。

写入使用共享 native 锁、SQLite 事务、同目录临时文件替换、fsync 和设备 journal。提交状态持久化后才删除 journal；原始文件与新状态留在 `mcp-install-backups/`。恢复只接受预期的 before/after，遇到第三方改动保留文件与 journal，拒绝覆盖。只读检查不会恢复或修改原生配置。

解除管理只删除本实例的所有权绑定，保留原生条目、外部编辑、仓库定义及备份；解除后同名条目显示为外部配置。移除 agent 实例也不隐式删除原生连接。

## 三家适配器

| Agent | 实例配置 | stdio | HTTP 注册 | 凭据引用 | cwd |
|---|---|---|---|---|---|
| Claude Code | 默认 `~/.claude.json`；独立配置目录内 `.claude.json` | type/command/args | type=http/url/headers | `${VAR}` | 明确拒绝 |
| Codex | 所选 CODEX_HOME 的 config.toml | command/args/env_vars | url/env_http_headers/bearer_token_env_var | 原生变量名称；stdio 源与目标名称需一致 | 支持 |
| Hermes | 所选 profile 的 config.yaml | command/args/env | url/headers | `${VAR}`，由 profile 秘密范围解析 | 明确拒绝 |

格式、路径、解析与写入均在 AgentAdapter 中实现。通用 MCP 安装逻辑不判断 agent 名称；新增 agent 仍需产品决策、适配器和契约测试。Hermes profile 分别安装，不切换 gateway/Desktop 正在使用的 profile。

本轮读取的是所选实例对应的配置文件；插件附带连接、账号/云端连接、企业策略与所选配置文件之外的其他层级不纳入本页计数，计数不等于 agent 当前全部工具列表。

原生配置更新后在 agent 中重新加载 MCP；需要时新建会话或重启。Continuo 不自动启动、重启、信任工作区或授予工具权限，也不宣称当前会话热加载已验证。

## 工作区 MCP

安装页的「实例」「工作区」是独立层级。工作区在列表中只出现一次，在详情选择使用它的 agent；没有注册实例也可以为工作区安装。Claude Code 写根目录 `.mcp.json`（mcpServers），Codex 写 `.codex/config.toml`（mcp_servers）。路径与原生格式来自 `AgentAdapter::workspace_mcp_layout` 及现有 MCP 编解码契约。按当前核对的原生配置机制，Hermes 暂不支持工作区级 MCP 配置；MCP 在 active profile 的 `config.yaml` 中管理。界面明确提示转到「实例」管理 profile，工作区会话仍可使用该 profile 的 MCP。官方 [配置路径实现](https://github.com/NousResearch/hermes-agent/blob/main/hermes_cli/config.py) 的 `get_config_path()` 指向当前 Hermes home 的 config.yaml，[MCP 加载实现](https://github.com/NousResearch/hermes-agent/blob/main/tools/mcp_tool_config.py) 读取其 mcp_servers（以及插件附带连接）。未发现项目目录独立 MCP 配置文件的自动加载机制。Continuo 没有伪造 `.hermes/config.yaml` 或替换 HERMES_HOME。

工作区 MCP 的启停选择按「工作区 ID + agent」保存在实际执行主机本地，不写入工作区 Markdown，不跨设备自动安装。可同步连接定义仍来自 MCP 仓库；身份/预设中的 mcp_ids 可通过明确预览确认的完整应用一起安装；独立工作区 MCP 启停仍可用，手动停用选择保留。新设备需自行配置运行路径、参数、环境和认证引用。原实例导入的 native_snapshot 必须补齐显式设备映射后才能安装到工作区，绝不复用实例私有认证快照。

启用、禁用或更新生成全新的内容摘要目录，包含原生 MCP 文件、指令、完整 Skills 链接和项目软链接；与工作区/Skill 共用生成器，相互调整不丢失另一项。旧目录及个人新增文件保留，禁用仅在新版本移除该连接。预览返回新目录和隐藏值结构，不返回 argv 或认证值；摘要绑定当前文件、工作区来源、定义、映射与选择。外部修改、缺失文件、符号链接和同名连接阻止覆盖；用户先检查并在工作区页明确重新生成。映射变化会标记来源已变化。发布目录与本地指针通过 workspace 锁、事务和原子 rename；中断可能留下未选中的完整目录，但下次可校验后复用，不能选择不完整目录。

**使用时需打开新生成目录并新建会话**，继续使用旧目录会继续使用旧配置。Claude Code 须在原生界面批准项目 MCP，Codex 须信任项目才加载项目配置；Continuo 不写原生信任名单。实例同名连接、插件和企业策略的加载/合并以 agent 自身为准，界面只计数所选文件，不能把两层计数相加冒充最终工具列表。不会宣称热更或桌面当前会话已加载。

## 共享接口

| 操作 | 用途 |
|---|---|
| mcp.scopes | 列出实例与工作区及各 adapter 的原生支持 |
| mcp.scope_inspect | 用 scope_id 统一读取实例或工作区的安装状态 |
| mcp.scope_preview / mcp.scope_apply | 统一预览和应用；工作区发布新目录、实例保持原接口行为 |
| mcp.install_inspect | 读取一个已注册实例的原生条目、所有权、安装状态及快照 |
| mcp.install_preview | 生成绑定快照的启用、更新、禁用预览 |
| mcp.install_apply | 明确确认后提交预览，拒绝陈旧版本 |
| mcp.install_import_preview / mcp.install_import | 预览并明确纳入原生连接；不改原生文件 |
| mcp.install_forget | 解除本实例管理，保留原生文件 |
| mcp.install_recover | 显式恢复中断的安装，外部修改阻止恢复 |
| mcp.inspect / map / clear_mapping / prepare | 定义、本机映射、适配与独立注册文档 |
| mcp.probe / cancel | 有界 stdio 协议检查及取消 |

安装写操作在服务层需要 writes 和 admin；连接检查另外需要 probes 及一次确认。执行主机选择、SSH 权限交集及 epoch 保护继续生效。CLI 使用 `continuo call <operation> --input ...`，MCP 工具按同一 catalog 暴露。

## 对照 CC Switch 的检查结果

参考只读仓库：farion1231/cc-switch，commit `2db86e94da13365caae55bb08d09295e31500d21`，MIT。检查 `services/mcp.rs`、`mcp/claude.rs`、`mcp/codex.rs`、`mcp/hermes.rs`、原生路径辅助函数及 MCP UI；这一轮未复制代码。

| 领域 | 此轮前 | 当前与余项 |
|---|---|---|
| 原生安装/删除 | 只生成文本；另有单连接 generated home | 增加现有实例合并写入、启停、更新、恢复 |
| 原生已有连接 | 没有统一预览 | 增加隐藏值读取和明确纳入管理 |
| 按 agent 管理 | 仓库内选择注册格式 | 独立安装页、logo、实例/profile，各自状态 |
| stdio 参数与环境 | argv 本机保存；所有引用阻止注册 | 三家原生变量引用，显式环境检查；Codex cwd |
| HTTP | 可保存定义，不可注册 | 三家可注册；暂仅无查询参数 HTTPS，未实现 Continuo HTTP 检查 |
| 原生扩展字段 | 不读取现有配置 | 更新保留专用字段；外部改动阻止写入 |
| OAuth / 动态 headers helper | 未实现 | 由原生 agent 操作；不执行 helper，不复制 OAuth token |
| 工具白名单/超时编辑 | 未实现 | 既有原生字段保留；尚未做跨 agent 策略编辑 |
| 安装作用层级 | 未实现 | 实例/profile；Claude Code 与 Codex 原生工作区配置已接入，Hermes 仍按 profile 管理 |
| 预设/身份关联 | 只关联定义，不自动安装 | 继续明确显示独立安装；尚未做一键批量应用 |
| MCP 程序依赖安装/升级 | 未实现 | 不执行 npx/pip/uv 安装；管理连接配置，不管理服务器软件包 |
| 全局市场 | 无 | 不增加市场；管理用户自己的定义与原生已有连接 |

CC Switch 的“启用”主要是向对应原生配置投影。Continuo 借鉴其明确的安装入口与格式转换，不直接继承将实际凭据和所有运行字段放进可同步记录的做法。

格式核对使用官方资料：[Claude Code MCP](https://code.claude.com/docs/en/mcp)、[Codex MCP](https://developers.openai.com/codex/mcp/)、[Hermes MCP reference](https://hermes-agent.nousresearch.com/docs/reference/mcp-config-reference)。契约测试验证文件格式和实际读写；没有拿用户 agent 会话作为测试，原生 agent 运行时重载/登录/工具授权仍需由其自身确认。
