# 架构

```mermaid
flowchart TD
    CLI[CLI] --> S[应用服务与接口目录]
    MCP[MCP stdio] --> S
    UI[共享 React 界面] --> T[Tauri 原生桥接]
    UI --> W[127.0.0.1 Web 本机桥接]
    T --> S
    W --> MCP
    S --> P[入口权限与输入校验]
    P --> E[Markdown 内容与因果版本]
    E --> I[可重建 SQLite 索引]
    P --> R[AgentAdapter 注册表]
    R --> C[Claude Code]
    R --> X[Codex]
    R --> H[Hermes]
    E --> G[加密 Git 同步]
    G --> U[用户自己的 GitHub 仓库]
```

`Service::call` 是共同业务入口。`operations()` 保存方法名称、JSON 输入 schema、读写/网络/管理标记和 MCP 工具名称。所有入口复用它，不重复实现业务规则。`system.describe` 返回当前入口获授权的目录，App/Web 接口控制台从它或 MCP tools/list 生成操作列表。输出统一为 `{api_version, ok, data|error}`，错误具有稳定的 `code`，必要时包含结构化 `details`。

本地记录由不可变事件构成。一个事件引用之前的父版本；没有被后继事件引用的版本为当前 head。一个实体有多个 head 时存在冲突。`update` 要求调用者提供唯一当前版本，`resolve` 要求提供全部当前版本。Markdown 不可变版本与原子历史清单提交整个事件批次，SQLite 事务随后更新辅助索引。工作文件可直接编辑，服务将变化记录为新的因果版本；历史和删除记录也存放在文件中。格式、升级、迁移及本机恢复详见 [Markdown 真源](markdown-source.md)。

设备 UUID 是事件来源标识，不是身份认证。事件时间用于显示，不参与冲突胜负。当前只有一个本地 vault，尚无多租户或细粒度资源授权。

`AgentAdapter` 有基础接口：

- `descriptor()`：稳定标识、可调用能力、实际实现的限制。
- `workspace_layout()`：返回项目指令、skills 目录、Git 根需求与实际使用指引，由共同工作区服务生成文件。
- `prepare_launch()`：返回 executable、argv、cwd、env 和告警，不执行 shell 拼接。
- `mcp_registration()` / `prepare_mcp()`：返回注册文档，不自行改写配置。
- `prepare_capability()`：准备检查后的能力文本。
- `prepare_resume()`：准备本机原生恢复参数，默认实现明确不支持；不读取会话历史或执行进程。

添加新 agent 的步骤：实现 trait、登记适配器、增加契约样例并验证目标运行时版本。协议入口和领域存储不应因此改变。未来加入 `probe / inspect / plan_apply / apply / rollback / discover_sessions` 等明确接口时，先定义共同 DTO 和错误，再由适配器实现，不能以一个“支持 agent”布尔值代替细粒度能力。

运行时接口的 agent 参数枚举来自服务的注册表，未安装的适配器不能被调用。会话记录保留 agent 标识作为可迁移元数据，不要求每台设备都支持该运行时，也不会因此执行外部程序。默认注册表严格只有 Claude Code、Codex、Hermes。

当前 Claude Code 身份材料使用 append-system-prompt 参数；Codex 使用 developer_instructions 覆盖；Hermes 使用初始用户消息。它们的语义有差异，描述中明确声明。当前计划基于官方文档和本机 CLI/source 核对，未执行真实会话。原生恢复也只准备本机参数，不说明远端状态已迁移。

Tauri 桥接在 blocking worker 上调用服务。桌面、CLI 与 MCP 默认使用同一个数据目录，也可以显式指定。Web 同一套页面采用同源 HTTP → MCP stdio → Service::call；Node 桥接仅提供静态资产和协议传输，不实现领域规则。它只监听 127.0.0.1，不提供公共 HTTP API 或 Continuo 同步服务。

同步当前通过 `SyncBackend` 的实验性 Git 实现。新增第二种存储前，需将读取远端快照、发布事件和条件提交细化为传输契约，保持加密、因果合并和冲突处理在共同引擎中。

Web 启动时创建一次性内存 token；页面从同源 bootstrap 获取它，API 请求携带 Authorization 和固定客户端头。服务检查 Host、Origin、内容类型、请求大小与静态文件真实路径；不开放 CORS。权限在启动 MCP 子进程时指定，所有操作仍经过 Rust 服务校验。token 不放入 URL、日志或浏览器持久存储。该边界防止跨站浏览器请求，不隔离拥有本机访问权限的其他进程。

Web 的资产和本机桥接可在没有 Tauri App 的情况下独立使用，需要 Node、CLI 二进制与构建后的 HTML/CSS/JS；App 不需要 Node 或 Web 服务才能运行。当前尚未提供自动安装、后台托管和签名分发工作流。

## 受管 home 与本机模拟生命周期

共享 UI 的 Agent 配置集中管理当前设备的实例/profile、实际路径、应用与撤回、每实例自动更新策略，以及适配器能力。身份/提示词/References 和预设仍是独立内容领域，只以来源 ID 跳转共用应用入口。`target.settings` 和其他目标操作同样经过 Service::call/catalog 与服务层 admin、写权限和版本校验；本机策略与路径不进入 portable 事件。配置写入结果不等同于运行中的 agent 已加载。

prepare_managed_config 契约由 adapter 生成单个 MCP 注册文件及相对配置根；通用 deployment 服务生成新 home 并以本机 CAS 指针选择，保留历史。进程服务通过同一 Service::call/catalog，仅接收接口注入的自身二进制，不接受来自 API 的 executable/argv/cwd；它消费已验证 home/environment，却不会执行 adapter 的真实 agent 计划。

本机 metadata 保存 run/control_revision/受限输出，文件锁表明独立监管者是否存在。监管者用自己的 Child 句柄停止与回收；接口退出不结束监管者，监管者崩溃则固定模拟 worker 因 stdin EOF 退出。恢复只在锁释放后确认 interrupted，不凭保存 PID 接管、杀进程或自动重试。home、进程、环境与输出不进入同步事件；这些机制不构成安全沙箱或账号隔离。详见 [生命周期契约](managed-processes.md)。

虚拟工作区以 Markdown 保存可迁移组合，本机项目绑定与版本化目录为私有派生状态。共享服务校验引用、技能审核、完整来源快照和本机绑定 CAS，适配器决定原生目录布局；生成不复制源码，通过受管软链接访问真实目录。单独的项目准备接口在精确预览确认与服务网络权限下获取源码，下载到私有临时目录并以原子不覆盖方式发布/绑定；查找和目录选择不触发网络或自动绑定。不自动启动真实 agent。见 [虚拟工作区](workspaces.md)。

## MCP 原生安装

MCP 的可同步定义与设备映射分开。mcp.install_* 经统一 catalog 和 Service::call 管理现有实例/profile，格式和路径由 AgentAdapter 实现。外部连接必须明确纳入管理；默认只返回隐藏值结构，原始参数与认证留在实例私有快照，通用映射/注册/检查接口不会返回它们。

安装使用 shared native 锁、版本及文件摘要检查、原子替换、本机 journal 和备份，保留其他配置与原生专用字段。HTTP 配置可写入三家原生格式，工作区 MCP 通过 `mcp.scope_*` 使用独立 workspace 锁、不可变原生配置目录和本地指针，并与 Skills/项目链接共用生成器；支持范围由 adapter 契约描述。身份/预设完整应用已经接入共享 native journal 与工作区生成器；HTTP 检查/OAuth 仍由原生 agent 处理。详见 [MCP 对照说明](mcp.md)。

设备资料登记已退役。`ACTIVE_KINDS` 是面向产品的九类内容，CLI/MCP/App/Web 的 `entity.create` 与类型目录共用此集合，设备资料不再可创建；普通 `entity.list` 和状态对象计数不展示旧类型。历史事件校验与存储仍兼容旧 `device` 数据，保留 Markdown、因果历史、并发版本、同步、ID 读取和显式历史管理，不自动删除或转换成提示词。内部来源 `device_id`、本机配置作用域、SSH 执行主机不属于该模块。前端清除了导航、概览、最近更新以及整块旧通用设备表单和草稿状态。同步中的旧资料冲突可显式整理，但没有跳转到已移除模块的入口。


完整应用以 identity.bundle_preview/apply 接入同一 Service/catalog，不由 React 分别调多次写入拼接。native journal 的私有元数据快照与文件同时恢复；MCP 预览保持值隐藏。configuration.reconcile 检查已应用实例的因果版本及本机映射，按保存策略刷新；界面周期检查不覆盖草稿、不重启 agent，原生文件更新不等于会话已加载。filesystem.browse 是需要 admin 的只读目录接口，不读取正文或跟随软链接，CLI/MCP/App/Web 及 SSH 共用此契约。
