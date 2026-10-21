# Continuo

**工作在不同 agent、身份和设备之间，持续接续。**

Continuo is an open-source, local-first workspace for identities, tasks, capabilities, MCP connections and sessions across agents and devices. Users bring their own synchronization storage. No Continuo-hosted backend is required.

这是独立的新项目。首版仅接入 **Claude Code、Codex、Hermes**，以适配层隔离运行时差异。App 和 Web 共用 React 界面，桌面端、Web 本机桥接、CLI、MCP stdio 接口共享同一个 Rust 应用服务，agent 可以通过机器接口操作工作空间。

## 当前状态

这是 `0.7.0` 开发原型，六大领域已有真实记录与共享操作接口，本轮完善同步预检、失败恢复、取消与删除历史恢复。已有 macOS arm64 开发 App 与独立 Web 入口；用户已在 Air 确认看到上一版界面。仍未发布正式安装包。

| 已实现 | 范围 |
| --- | --- |
| 虚拟工作区 | Markdown 组合身份/预设、工作区指令、按需资料和 skills；选择/受限查找已有源码或确认 Git/SVN 获取，绑定本机路径，生成三种 agent 的原生目录与源码软链接 |
| 内容对象 | 身份、提示词、References、预设、任务、能力、MCP、会话与工作区的本地记录和因果版本 |
| 身份工作区 | 角色说明、指引、偏好 agent、能力/MCP 关联、设备当前身份、关联检查、冲突编辑合并 |
| 任务工作区 | 目标/验收、六种状态、原因日志、进展/检查、决策/理由、产物引用、版本绑定接续材料 |
| Skill 作用空间与资料库 | 完整包与来源版本管理；按 agent/profile/工作区预览原生目录、管理关系及启停，保留外部文件与旧工作区 |
| MCP 工作区 | 同步定义、本机映射、适配/连接/授权分离、需确认的 stdio 协议检查、超时/取消及注册计划 |
| 会话工作区 | 原生引用登记、状态原因、任务/身份关联、本机环境、原生恢复计划及跨 agent 材料接续 |
| CLI | JSON 输入输出、稳定错误码、乐观并发检查 |
| MCP stdio | 初始化、工具发现、结构化工具结果、按启动授权暴露工具 |
| 三种 agent 适配器 | 能力声明、启动/原生恢复参数计划、MCP 注册文档数据 |
| 同步与恢复 | 自选 GitHub 存储、加密事件、待同步预检、阶段/失败原因、取消/超时、去重重试、并发整理、删除传播与显式历史恢复 |
| App / Web 共用界面 | 六领域管理、版本冲突选择、启动计划、同步配置与手动同步、共享接口控制台 |
| 受管配置与运行 | 单个 MCP 配置的新 home、版本投递/回滚；内置模拟程序的启动、受限输出、停止、超时与中断恢复 |
| 独立 Web 入口 | 普通浏览器经本机 HTTP → MCP → Rust 核心操作真实数据；默认只读 |

原型支持用户确认后的有限 MCP 服务检查，以及受管 home 内的配置生成和内置模拟程序生命周期；仍不执行真实 agent；支持经预览确认的身份/skill 原生投递与工作区生成，不自动迁移个人配置，不读取现有账号与会话日志。运行入口与边界见 [受管运行](docs/managed-processes.md)。原生恢复参数需要目标运行时和本机数据支持；跨 agent 接续输出工作材料，不迁移内部状态。设备资料登记模块已移除；SSH 执行主机、同步来源标识仍保留。首版尚未实现配对、密钥恢复/轮换、细粒度权限和实时会话同步。

「工作区」首版使用流程与限制见 [虚拟工作区](docs/workspaces.md)。生成后需手动将目录加入桌面 agent 的项目列表或使用 CLI 命令，新版本从新目录开启会话。

## 构建

需要 Rust 1.87+、Git；Web/桌面源码工作流另需 Node.js 22.12+，桌面端还需 [Tauri 平台依赖](https://v2.tauri.app/start/prerequisites/)。

```sh
cargo test --workspace
cargo build -p continuo-cli
./target/debug/continuo --help

cd apps/desktop
npm ci
npm run build
npm run test:web
npm run test:ui
npm run tauri dev
# macOS 本地构建真正的 .app
npm run app:build
```

默认数据目录为 `~/.continuo`；所有入口均可用 `CONTINUO_DATA_DIR` 指定同一个目录，CLI 另支持 `--data-dir`。应用代码、同步仓库和本地数据目录分别保存。

## App 和 Web 两个入口

App 通过 Tauri 原生调用核心，不依赖 Web 服务。Web 是普通浏览器中的独立入口，通过仅监听 `127.0.0.1` 的本机进程读取同一份数据；它不是 Continuo 统一同步服务。两者共用同一套 React 界面和权限目录。

在完成上面的 CLI/UI 构建后，从 `apps/desktop` 启动浏览器入口：

```sh
# 默认只读
npm run web
# 用户明确允许本机修改与配置管理；网络同步仍关闭
npm run web -- --allow-writes --allow-admin
```

打开终端打印的 `http://127.0.0.1:1421`，保持服务进程运行。需要同步时显式增加 `--allow-sync`；可用 `--data-dir`、`--binary`、`--assets`、`--port` 指定本机参数。启动授权通过 MCP 传递，浏览器调用参数不能提升权限。

HTML 位于 `apps/desktop/dist/index.html`，由本机服务提供。直接双击 HTML 会显示启动指引；完整浏览器操作需要本机服务。仅运行 Vite 可查看连接引导，不会生成模拟工作记录。

使用隔离项目目录演示，避免与日常数据混用：

```sh
# apps/desktop 中，两个终端分别运行
npm run demo:web
npm run demo:app
```

二者都使用根目录下被 Git 忽略的 `.local-demo`，默认空白。演示创建的是真实本地记录，不自动导入配置或生成示例数据。Air 的构建、打开及演示步骤见 [双入口演示](docs/demo.md)。

身份的内容与使用流程见 [身份模块](docs/identity.md)，任务的状态、记录与接续见 [任务模块](docs/task.md)。当前身份是设备本地选择，不会同步切换其他设备；三个 agent 的启动计划默认采用它。

## 从 CLI 开始

CLI 的 `call` 接收一个 JSON 对象，输出统一的 JSON envelope。建议通过 stdin 或文件传入复杂文本。

```sh
./target/debug/continuo --data-dir /tmp/continuo-demo status
./target/debug/continuo describe
./target/debug/continuo agents
./target/debug/continuo --data-dir /tmp/continuo-demo call entity.create --input - <<'JSON'
{"kind":"task","name":"开始一个项目","data":{"status":"active","goal":"验证双设备接续","next_steps":["配置同步存储"]}}
JSON
```

`entity.update` 与 `entity.delete` 必须传入先读到的 `expected_revision`。冲突对象使用 `entity.resolve`，提交全部当前版本作为 `expected_heads`。不要把 API key、登录 token 或密码放进对象内容；保存 `credential_ref` 等引用。

## 让 agent 调用

```sh
./target/debug/continuo --data-dir /path/to/continuo-data mcp
```

默认只读。由用户在启动配置中添加权限：

- `--allow-writes`：允许工作空间记录变更。
- `--allow-sync`：允许同步到已配置的远端，需要 `--allow-writes`。
- `--allow-admin`：允许生成本地密钥和修改同步配置，需要 `--allow-writes`。

例如，Claude Code 的 MCP 配置片段：

```json
{
  "mcpServers": {
    "continuo": {
      "type": "stdio",
      "command": "/absolute/path/to/continuo",
      "args": ["--data-dir", "/absolute/path/to/data", "mcp", "--allow-writes"]
    }
  }
}
```

Codex 与 Hermes 的 Continuo 工具注册结构由 `agent.mcp_registration` 生成，供审查后使用。MCP 模块另提供「安装」「仓库」：可读取、明确纳入管理并合并写入三家 agent 的现有实例/profile，支持 stdio/HTTP 注册；工作区另支持 Claude Code `.mcp.json` 与 Codex `.codex/config.toml`，启停生成新版本目录并保留 Skills 和项目链接。工具授权、OAuth 登录和运行中重载仍由 agent 处理。详见 [MCP 设计与 CC Switch 对照](docs/mcp.md)。

## Markdown 真源

身份、提示词、References 与独立预设均为 Markdown 文件，正文可以直接编辑。SQLite 仅作辅助索引；文件中保留完整因果版本与删除记录，缺失数据库时可重建。完整迁移应携带历史目录和清单，设备目标与秘密单独处理。详见 [文件格式与迁移](docs/markdown-source.md)。

## 配置 GitHub 同步

准备一个**用户自己的专用私有仓库**，以及本机 Git 对该仓库的访问权限。支持 GitHub HTTPS/SSH 地址；凭据交给用户的 Git 认证机制管理，不嵌入仓库地址。同步只更新 `continuo-sync` 分支，不使用强制推送。

```sh
# 在仓库之外创建密钥文件。文件已存在时会失败。
./target/debug/continuo call sync.key_generate --input - <<'JSON'
{"path":"/absolute/private/path/continuo.key"}
JSON

./target/debug/continuo call sync.configure --input - <<'JSON'
{"remote":"https://github.com/you/continuo-data.git","key_file":"/absolute/private/path/continuo.key"}
JSON

./target/debug/continuo --allow-sync call sync.run
```

另一台设备配置同一个仓库和同一把密钥，再同步。通过安全的独立渠道转交密钥；密钥不进入 Git。当前密钥文件需为 32 字节，Unix 权限为 `600`，管理界面尚未提供配对向导。失去密钥将无法解密已有数据。

同步存储仅包含格式清单与加密事件。事件正文采用 ChaCha20-Poly1305；设备间冲突按父版本关系识别，不靠时钟判胜负。API key 等登录凭据仍留在设备上。Git 可见提交时间、事件数量和随机标识；此原型尚未完成密码学和恶意存储审计。

GitHub 同步是最终一致、手动触发的工作记录同步。高频会话流、大型工作文件和实时远程执行另行设计。Git 历史保留已删除对象的加密版本，tombstone 不表示物理擦除。

## 项目结构

```text
crates/continuo-core/       领域事件、存储、服务接口、agent 适配器、同步
crates/continuo-cli/        CLI 与 MCP stdio 传输
apps/desktop/              共用 React 界面、Tauri App 与 Web/MCP 本机桥接
docs/                      产品边界、架构、接口、同步协议与决策
```

扩展前请阅读 [架构](docs/architecture.md)、[Agent 接口](docs/agent-api.md)、[同步协议](docs/sync.md) 与 [决策记录](docs/decisions.md)。

## 许可

MIT，见 [LICENSE](LICENSE)。参考来源及代码借用规则见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。Continuo 名称尚未完成商标或域名可用性检索。

历史文本能力兼容接口见 [docs/capability.md](docs/capability.md)；当前界面使用完整 Skill 包，文本规则入口已移除。

MCP 模块与一次连接检查的执行授权、边界见 [docs/mcp.md](docs/mcp.md)。

会话关联、设备环境与原生恢复/跨 agent 接续的区别见 [docs/session.md](docs/session.md)。

六大领域的真实可用程度、未实现和未验收项目见 [可用性清单](docs/readiness.md)，包含下一轮真实双设备流程与具体授权范围。当前测试全部使用临时目录和 bare Git 存储，没有创建个人同步仓或读取 token。

完整 Skill 包管理：GitHub / 本机目录 / ZIP 添加，原始文件只读预览、版本更新/回退、三种 agent 原生目录链接和完整包加密同步。没有全局发现市场。见 [Skills](docs/skills.md)。

SSH 执行端首版：App/Web 的主机选择通过持久 MCP-over-SSH 操作远端核心；CLI/agent 共用接口。使用和验证边界见 [SSH](docs/ssh.md)，Air 的固定位置交付约定见 [交付](docs/delivery.md)。

导航按「预设、身份、工作区、SKILL、MCP」组织基础配置入口。任务与会话可在导航设置中按需开启；支持完整侧栏、图标栏和可拖动的应用内悬浮球，偏好仅保存在当前客户端。
