# 验证记录

2026-10-09，macOS arm64，Rust 1.87.0 / Node.js 22.23.2。

已通过：

- `cargo test --workspace --locked`：10 项集成测试，使用临时数据目录和临时 bare Git 仓库。
- 两个独立本地节点的创建、离线并发修改、加密上传/下载、冲突合并、重复同步、删除传播。
- 错误密钥与不完整事件图不会部分导入；加密拒绝密文篡改和文件名替换。
- 本地同时修改同一版本，只有一个成功，另一个获得 revision_conflict。
- CLI JSON 输入、跨进程持久化；MCP 初始化与授权工具目录、结构化应用错误。
- 启动计划保持指令的字面值，不插入绕过运行时权限的参数。
- 替换适配器注册表后，接口 schema 和路由自动跟随；重复 ID 被拒绝，领域记录不依赖本机支持的 agent 清单。
- 前端 TypeScript 检查、Vite 生产构建、Prettier 检查。
- `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml --locked`：Tauri 原生桥接编译通过。
- Rust 源码格式检查通过；提交未包含测试数据、密钥或构建缓存。

未验证：真实 GitHub 数据同步、真实 agent 会话/配置投递、桌面实际渲染、Linux/Windows 实测、设备撤销与密钥恢复（尚未实现）。当前浏览器自动化未提供可用浏览器。

所有测试使用隔离数据；没有导入私人配置、修改既有项目或执行实际 agent 会话。

## 0.1.1 双入口验证

- 保留十项 Rust 核心/CLI/MCP 集成测试通过。
- `npm run test:web`：三项 Web 集成测试通过（含真实 HTTP → MCP → Rust 与生产资产提供）；涵盖创建/修改/删除、CLI 共享持久化、过期版本、三种适配器、任务材料接续、只读权限与接口目录。
- Web 拒绝错误 token、跨 Origin、Origin:null、非法 Host、静态文件路径/软链接越界、错误 JSON、超大请求与参数提权。
- TypeScript/Vite 与 Prettier 检查通过；`npm run app:build` 在 Mini 构建了 0.1.1 macOS arm64 `.app`（约 10.57 MiB）。JS API 与 Rust Tauri 均锁定为 2.11 小版本系列。最初 Tauri bundle 的签名校验失败；随后增加本地 ad-hoc 签名与严格验证，不使用个人证书。
- 使用隔离 `.local-demo` 在 Mini 启动本机 Web 服务与 App 进程；普通沙箱中的 App 进程立即退出，沙箱外启动使用同一演示目录。原生界面读取未返回有效状态，被中止；没有确认 App/Web 实际显示。浏览器工具没有可用浏览器入口。
- 41e9e04 的远端 main 与四项 CI 已只读确认全部通过；0.1.1 的 CI 结果以本次交付链接为准。

没有修改 Air、上传演示数据库、发布公网服务或导入真实个人配置。演示步骤与剩余边界见 [demo.md](demo.md)。

## 0.2.0 身份模块验证

- `cargo test --workspace`：14 项集成测试通过。新增身份测试覆盖真实能力/MCP 关联、三个适配器的字面指引、当前选择的版本检查与只读权限、同步内容与设备选择分离、失效关联和身份的阻断、并发身份冲突与合并、远端缺失依赖保留。
- `npm run test:web`：4 项测试通过，新增 Web → MCP → Rust 身份激活、CLI 读取相同当前身份、失效关联阻断与显式跳过身份流程。全部使用临时目录；网络监听仅 loopback。
- TypeScript/Vite 构建通过；Tauri 独立 manifest 检查与 macOS arm64 0.2.0 App 构建通过，开发包本地 ad-hoc 签名校验通过。
- 上一版 6f8b2ad 已按用户要求在 Air 部署 App 与本机 Web，用户确认看到了界面。本轮新身份表单未通过浏览器自动交互检查：Chrome 和 in-app browser 均报告不可用。接口测试和生产资产构建不能替代实际点击验证。

真实 GitHub 数据同步、实际 agent 进程执行、配置投递、细粒度权限和设备配对仍未完成或实测。

## 0.3.0 任务模块验证

- 18 项 Rust 集成测试通过；新任务测试覆盖状态/原因、检查记录、决策与产物、扩展字段保留、过期写入/材料、只读权限、任务指定身份与三种适配器、一对设备通过临时加密 bare Git 仓库离线记录并显式合并。
- 5 项 Web 测试通过；任务操作真实经 HTTP → MCP → Rust，CLI 可读取相同记录；新旧任务接续方法共享实现，启动计划绑定期望版本。
- 5 项 jsdom 界面回归通过，直接连接临时目录和 loopback 服务，覆盖完整任务表单流程、过期保存保留草稿、只读界面、跨视图未提交记录和退出保护，以及身份关联/当前选择回归。没有用模拟业务记录替代核心。此验证不证明真实浏览器像素布局和原生窗口渲染。
- 增加 `npm run test:ui` 与 CI 检查。初次使用 npm 10 安装新增测试依赖遇到内部 peer 依赖解析错误；以临时 npm 11 生成完整 lockfile 后，标准 npm 10 `npm ci` 重建成功，没有更换用户全局工具。

## 0.4.0 能力模块验证

- 21 项 Rust 集成测试通过；新增能力测试覆盖文本导入待检查、精确摘要/revision 检查、来源与扩展保留、依赖顺序/去重、三个适配器字面参数、任务身份自动应用能力、不兼容/删除/缺失/循环阻断及修复、只读策略、临时加密 bare Git 仓库中的离线修改与删除冲突。新 adapter 未实现能力应用时明确报错，不丢弃正文。
- 6 项 Web 测试与 8 项真实核心驱动的 jsdom 表单测试通过，覆盖能力导入/检查/计划、修改使检查失效、过期保存保留草稿、取消编辑与只读、不兼容 agent。已有任务和身份回归保留。
- TypeScript/Vite 构建、格式检查、Tauri 独立 manifest 检查通过。macOS arm64 0.4.0 App 构建通过（约 10.89 MiB），本地 ad-hoc 签名校验通过。
- 本轮界面工具库存返回 apps/browsers 均为空，所连接的 Mac 锁屏且自动解锁失败；无法访问 Air 的实际浏览器或原生窗口。这些接口与表单测试不构成视觉验收。

未实测真实 agent 运行、完整 skill 目录/脚本加载或私有 GitHub 同步。既有个人配置、agent profile 与演示数据没有被用作测试夹具。

## 0.5.0 MCP 模块验证

- 25 项 Rust 集成测试通过。新增 MCP 测试使用临时自建 stdio 服务，覆盖初始化/工具目录、三种注册文档与字面参数、Codex TOML 实际解析、身份关联、独立执行许可、超时/错误/非法和超大输出、取消/并发忙碌、检查 ID 和版本绑定、本机映射清除后的版本保护、临时加密 bare Git 的定义冲突与本机状态排除。
- 7 项 Web 集成测试、10 项真实核心驱动的 jsdom 界面测试通过，包含定义→本机映射→注册文档→显式检查→取消/重试/清除流程。默认 Web 不暴露检查执行工具；获准的隔离服务能在检查期间响应取消。
- TypeScript/Vite、格式检查与 Tauri 独立 manifest 检查通过；macOS arm64 0.5.0 App 构建和本地 ad-hoc 签名验证通过，约 11.09 MiB。
- 未运行陌生 MCP 服务、读取私人凭据或写 agent 原生配置。HTTP 连接、凭据解析、实际三种 agent 安装/运行和私人 GitHub 同步仍未实测或实现。协议检查不构成执行沙箱。
- 界面工具仍报告所连接 Mac 锁屏且无可用浏览器；表单/协议测试和可执行包构建不能替代真实 App/Web 视觉验收。

## 0.6.0 会话模块验证

- 30 项 Rust 集成测试通过；新增五项会话测试覆盖三种 adapter 的精确原生恢复参数与默认未实现契约、原生/接续区别、任务身份一致性、用户记录的取消/重新打开及原因、失效关联修复、只读授权、映射 CAS/清除 tombstone、标识变更使本机确认失效、缺失可执行文件、非法本机路径/原始历史字段、临时加密 bare Git 的会话冲突合并及本机环境排除。
- 8 项 Web 和 14 项真实核心驱动的 jsdom 界面回归通过。新增完整登记/关联、原生恢复确认与清除、跨 agent 材料/计划、取消编辑、过期保存保留草稿、只读控制、关联任务变化时清除旧材料。未执行真实 agent，会话存在性与运行时版本明确为用户记录。
- TypeScript/Vite、Prettier/Rust 格式检查、Tauri 独立 manifest 检查通过。macOS arm64 0.6.0 App 构建及 ad-hoc 签名验证通过，约 11.23 MiB。最初打包命令缺少本机 Rust PATH；补上现有工具链路径后完成，没有安装或更换全局工具。
- 原生恢复仅计划，未核验实际 agent 版本/登录/历史；没有跨账号发现或读取私人配置。设备上的 native-state 确认不构成安全或账号证明。
- 本轮重新查询界面工具，仍返回所连接 Mac 锁屏、apps/browsers 为空；App/Web 视觉验收仍有缺口。

## 0.7.0 同步与恢复模块验证

- Rust 工作空间 35 项通过：原有领域/适配器/并发/加密测试，加上预检不导入不建分支、断网保留与去重重试、历史缺失、密钥丢失/替换/权限、未来格式、本机停用 CAS、删除历史恢复重新校验关联、MCP 取消/超时、已发布却超时的 publication unknown 重试去重。
- Web 9 项通过，桥接使用真实 Rust/MCP 核心；卡住的临时 Git worker 可取消、超时，并保留本地事件。无公共监听、无放宽 CORS。
- 共享 UI 17 项通过，新增真实加密 bare Git 配置/预检/同步/停用/重试、删除历史预览/取消/恢复、两设备并发版本显式整理。测试发现初始加载时配置/恢复可提前点击，已增加未就绪禁用。
- TypeScript/Vite、Prettier/Rust 格式、Tauri 独立 manifest 通过；macOS arm64 0.7.0 App 构建及 ad-hoc 签名验证通过，约 11.38 MiB。
- 所有同步故障和双工作区测试使用临时目录/临时 bare Git。没有真实同步仓、个人 token、私人 agent 配置或原生历史夹具。
- Air 更新前只读核验：0.6.0 原演示设备标识保留、业务事件 0、未配置同步；Web writes/admin 开启但 sync/probes 关闭，仅 127.0.0.1:1421。0.7 更新须继续沿用此数据与权限，具体新版本进程核验以交付记录为准。
- 本版视觉验收仍缺：工具所连 Mini 锁屏，未绕过；jsdom、构建和进程/接口核验不等于 App/Web 实际窗口外观。真实 GitHub + Mini/Air 同步、原生 agent 执行仍需按可用性清单的具体授权范围另行验收。

## 0.7 后受管配置源码阶段

- Rust 工作空间 40 项通过；新增四项契约/故障流程覆盖三种 native 文件、独立配置目录、模拟程序清空环境、计划正文/CAS、外部改动保留、回滚、符号链接拒绝，以及 staging 写入失败保留旧指针并清理未完成 home。默认未实现 adapter 契约也测试明确报错。
- Web 10 项覆盖真实 Web→MCP→Rust 的计划/投递/回滚与 CLI 共享选择、服务层写/admin 权限。TypeScript/Vite、格式检查与 Tauri 独立 manifest 检查通过。
- 所有新增 home 和配置仅存在于临时 vault。运行的模拟程序仅为 /bin/sh 环境检查，没有调用三个已安装 agent，没有复制凭据文件、生成账号凭据、操作真实同步密钥或个人配置。
- 本阶段是服务/adapter 源码最小闭环；没有新增专用工作区界面、打包更新 Air 或宣称原生 runtime 已读取配置。Air 仍是已交付的 0.7.0，视觉与真实双设备验收缺口不变。真实执行、账号隔离和个人配置合并仍需下一阶段与明确授权。


受管配置阶段 CI 首轮 macOS 暴露同步完成后立即重试偶发 sync_busy。文件描述符复制夹具在旧实现稳定复现：只关闭原描述符时，同一 open file description 的副本仍持有 flock。同步 lease 改为退出作用域显式 unlock，并重试被信号中断的锁调用、区分真正 busy 与 I/O 失败。新增内核文件锁回归测试，无需真实进程/账号或同步仓。

2026-12-23 补记：`native-apply.lock`、`workspace.lock` 和 MCP 连接检查锁当时没有跟着改，CI 因此偶发 native_apply_busy、workspace_busy。插桩确认报 busy 时进程内没有持有者，几毫秒后锁自行放开。三把锁改用同一个退出时显式 unlock 的守卫（`src/lease.rs`），互斥不变，没有加重试；前两把各有一条改前失败、改后通过的回归测试，连接检查锁没有实际见到误报，属于同类预防。v2 的 `TxLock` 本来就显式 unlock，未改。

## 0.7 后：内置模拟生命周期与共享受管工作区

- Rust 工作空间 46 项通过（含1项同步锁回归）；新增6项隔离生命周期测试覆盖三个生成 home、清空继承环境、确认与默认拒绝、选择/控制版本、每路4096字节输出、退出码、停止与TERM回退、超时回收、MCP父进程退出后重新查询/CLI停止、监管者丢失/保存PID复用的恢复、stdin关闭即退出，以及已恢复的 starting 记录拒绝延迟监管者。
- Web 11 项、共享 React/jsdom 19 项通过。新增真实 Web→MCP→Rust 的默认关闭、启动、洪泛输出、桥重启后停止；表单验证预览/确认投递、版本回滚、取消启动确认、启动/停止与权限不能由请求自行扩大。测试发现初始加载前选择框可提前操作，已增加就绪禁用。
- TypeScript/Vite、Prettier、Rustfmt、Tauri独立manifest检查通过。macOS arm64 App 构建与ad-hoc签名严格校验通过（11.55 MiB）；对包内自身worker角色使用临时home/清空环境验证固定模拟输出和退出码7，无GUI/真实agent启动。
- 受管配置生成与内置模拟生命周期已接上 App/Web/CLI/MCP。版本仍为0.7.0，不新增发布编号；源码、接口说明、能力清单与端到端步骤已核对，见 managed-processes.md。没有给Air演示提升权限或更新二进制；窗口视觉、真实agent与真实GitHub双设备同步仍未验收。
- 全部夹具为项目程序、临时home/vault和临时bare Git。没有读取账号/私人profile、迁移现有配置、使用用户私有同步仓、转交密钥或建立新的持续访问。后续真实验收仍待用户明确范围与交接；本里程碑后先完成一致性收尾，不扩展其他功能。

## 身份、预设与原生 profile 投递（2026-10-10）

本轮本地验证完成：Rust workspace 62 项测试、Web/MCP 12 项集成测试、React UI 28 项集成测试全部通过。前端构建、Rust/Prettier 格式检查、git diff --check 与独立 Tauri Cargo 检查通过；macOS arm64 App 已构建并通过本地 ad-hoc 签名验证。

新增 12 项原生身份测试覆盖三个适配器的常驻提示词和按需资源、Hermes 多 profile 目标、预设去重、来源/文件并发修改阻断、回滚与独立历史版本、权限和链接保护、已应用目标更新、按需正文生效条件、中断恢复、临时 bare Git 加密同步及任务接续不携带按需正文。新增 3 项 UI 测试与 1 项 Web 测试通过真实隔离服务验证 profile 选择、原生投递、References 编辑后更新及过期预览保护。

未读取或改动真实 agent 配置、登录态、会话历史和私人同步仓库。真实 agent 加载回执、运行中重载以及 profile 的 MCP 原生投递仍未实现。产物保存在 Mini 本地，尚未替换 Air 上的旧 App；本轮未提交或推送，未触发 CI。当前流程与实际路径见 [身份与原生投递](identity-native.md)。

## 2026-10-10 界面重构与 Air 交付

- 重构共享 App/Web 的导航、首页、列表/详情、表单、提示条、空状态和图标；新增本机浅色/深色偏好。身份内容与原生投递分别呈现在独立页签，原有权限与投递保护保留。组件与布局见 [界面体系](interface-design.md)。
- 最终本机通过62个 Rust、28个真实 Web/MCP 界面流程和12个 Web 测试。CLI、renderer 构建、独立 Tauri check、格式与 diff 检查，以及 arm64 App 构建/ad-hoc 签名验证通过。同步 UI 测试曾在并行完整打包时超时，打包结束后完整回归通过，未放宽断言或超时。
- Air 独立安装目录：`/Users/tu/Applications/Continuo-0.7.0-interface-20261010`。SSH 核对 App 进程 PID 62183 来自该目录。包 SHA-256 `42b00bb1da75a69df636ec059e59585e3f59a44a2f101313a1356521e2a64627`；App 二进制 SHA-256 `6ac1c4ca0436e6c832c9c41587754ad679cd06fcce29026586d3a29907cb51c8`，两端一致。
- 新 App 继续使用原有 Air 演示数据。保留旧包和旧窗口；未导入私人 agent 配置。整套包同时附有同版 CLI/Web 资产与可选1422端口启动脚本，未替换或提升旧1421 Web 服务权限；未自动启动新的 Web 服务。
- 实际窗口/像素验收仍需用户在 Air 查看：工具报告 Mini 锁屏，原生 UI 不可用，in-app browser 也不可用；没有把进程检查和 jsdom 当作视觉验收。当前源码包含本地身份与界面变更，尚未提交/推送，未触发 CI。

## Markdown 真源、独立预设与目标管理（2026-10-10）

- `cargo test --workspace --locked --offline`：75 项通过。新增 10 项 Markdown 测试验证正文与元数据分离、外部编辑及过期请求、删除/重命名/恢复、删除 SQLite 后重建、跨设备文件迁移、旧库升级及已打开旧连接写入阻断、非法旧记录阻断、历史校验与未提交版本忽略、链接保护，以及临时 bare Git 上直接编辑 Markdown 后的加密同步/并发合并。
- 原生身份测试由 12 增至 15 项：目标版本校验、编辑名称、应用后禁止改路径、解除/恢复、重复目标保护、解除后禁止原生撤回写入，以及索引删除后保留本机备份并可恢复撤回。
- UI 30 项、Web 12 项通过，均使用真实临时核心/MCP 服务和隔离目录。新增界面测试验证目标编辑/解除/恢复、不删除原生文件、独立预设入口与实际 Markdown 路径。会话登记测试改为等待真实任务选项加载后再选择，避免在初始空列表上设置无效选项值。
- React 构建、Prettier 检查、Tauri 单独 `cargo check`、macOS arm64 App 构建与 ad-hoc 签名校验通过。
- Air 交付：`/Users/tu/Applications/Continuo-0.7.0-markdown-20261010`，新版 App 进程 PID 34206 已确认。沿用原有 Continuo 演示数据目录，成功生成 Markdown 历史清单；没有创建示例记录、导入私人配置或改动真实 agent 文件。旧 App 软件包和进程保留，升级兼容性检查阻止其向新版索引写入。
- 最终 ZIP SHA-256：`448eb0f575d85efcf509019d1e917f3d83846a42863849acbc2a39c0c864aae7`。App 二进制 SHA-256：`5eb39c7ff946e01cdd8d22a4fa6a9fce46aea899ff357d7de73ba0c730e07f9d`。本包包含共享 Web 资产和可选 loopback 1423 启动脚本，没有默认启动额外 Web 服务。

实际视觉验收仍由用户在 Air 新窗口完成；没有以 jsdom 或进程检查冒充窗口截图验收。尚无一键迁移包、真实 agent 热重载回执或身份投递中的原生 MCP 安装。源码为本地工作区修改，未提交/推送；交付包 version.json 明确记录基准提交与未提交状态。文件格式及迁移边界见 [Markdown 真源](markdown-source.md)。

## 共用 Agent 配置中心（2026-10-10）

- 从身份和预设中拆出本机实例/profile 与应用流程，收进「配置 → Agent 配置」。默认实例列表，另外提供应用与更新、适配能力；身份与预设详情可携带来源跳转。内容编辑不要求先登记目标，普通导航重新打开配置中心默认实例页。
- 自动更新由临时页面开关改为每个目标的持久本机策略。`target.settings` 经过 Service/catalog 的写/admin 权限和目标 revision 校验；旧目标默认启用。关闭自动更新仍允许明确手动应用；刷新在锁内重检策略，避免扫描之后关闭造成继续写入。目标应用摘要不冒充运行时加载回执。
- Rust 77 项、UI 33 项、Web 12 项通过。两项新增核心测试覆盖策略 CAS、只读拒绝、独立实例更新、重开持久化、名称编辑保留、旧目标兼容与非同步内容；三项新增真实隔离 UI 流程覆盖来源跳转/应用状态、策略关闭后内容编辑保留原生文件、未保存配置导航保护与无目标内容创建。夹具只使用临时目录和临时 bare Git。
- React 构建、Prettier/Rustfmt、diff 检查、独立 Tauri check、arm64 App 构建与 ad-hoc 签名验证通过。UI 首轮两项测试失败来自应用后等待异步刷新未结束、同名标题选择不明确，改为等待按钮启用与指定标题层级后完整 33 项通过，没有放宽超时或断言。
- Mini 连接曾中断；恢复后完成回归和交付。Air 独立目录 `/Users/tu/Applications/Continuo-0.7.0-agent-config-20261010`，启动进程 PID 45358 已核对。沿用已有 Continuo 数据目录，保留旧包/旧进程，没有迁移私人配置或写真实 agent 文件。
- ZIP SHA-256 `f06576a8fcbcdf31eefeaa9adba402683ef9cca62b0cebb162f231f6ca2aba60`；App 二进制 SHA-256 `1113856d37d888411197139448a039ba2e7b00d8fdb738dac6cf10267f248742`，Mini/Air 一致。包附同版 CLI、共享 Web 资产和可选 loopback 1424 启动脚本；未自动启动新的 Web 服务。

本轮未做实际像素验收，Air 新窗口由用户检查。真实 agent 热重载和身份流程中的原生 MCP 投递边界不变。源码尚未提交/推送，交付包明确记录未提交状态与基准提交。

## 虚拟工作区首版（2026-10-10）

- 新增独立「工作区」导航及上下文、关联项目、在 agent 中使用三个页签。共享 Service/catalog 接入 inspect、map_project、preview、generate、reveal，Markdown 为真源，本机路径与生成记录不进入同步。
- Rust 84 项、真实隔离 UI 36 项、Web/MCP 13 项通过。七项新增核心测试覆盖三种 adapter 的原生文件、身份/预设组合、按需正文、源码不复制、绑定 CAS、预览过期、外部生成文件修改保护、符号链接、Markdown 编辑/索引重建、旧客户端写入阻断，以及临时 bare Git 上的本机信息隔离、并发版本和删除记录。三项新增 UI 流程和一项 Web 回归覆盖创建/绑定/生成/删除、只读禁用与旧版本草稿保存保护。
- React 构建、Prettier/Rustfmt、diff 检查与独立 Tauri check 通过。计划读取使用一致索引快照，生成和本机绑定写入使用事务及版本校验。索引 schema 升至 3，阻止不识别 workspace kind 的旧 Markdown 客户端继续写入。
- 没有克隆或复制真实项目源码、修改真实 agent 配置或自动启动/信任 agent。首版需要手动将生成目录加入桌面项目列表，更新生成新目录并从那里开启会话；MCP 自动安装、稳定目录热更和真实加载回执仍未实现。详见 [虚拟工作区](workspaces.md)。

- arm64 App 构建与 ad-hoc 严格签名验证通过。Air 独立安装目录 `/Users/tu/Applications/Continuo-0.7.0-workspaces-20261010`；SSH 确认新版 App 进程 PID 61629 来自该目录。沿用既有 Continuo 数据，旧软件包保留，没有自动启动新 Web 服务。
- ZIP SHA-256 `e2a2c6685e7989b63eef684ff5ea9bef613f6583f435674557624b0399812360`，App SHA-256 `1a388be135ddfb9a41e8e6220d018d4d2dc69bc0e49c75ade838e739dff180d3`，Mini/Air 一致。包附同版 CLI/Web 资产、可选 loopback 1425 启动脚本与工作区说明；不含数据库、密钥、私人配置或构建缓存。
- 像素效果与真实 agent 会话由用户在 Air 新窗口评审，未将 jsdom 或进程检查当作视觉/加载验收。源码尚未提交或推送，交付包 version.json 明确记录基准提交与未提交状态。

## 工作区取消编辑修复（2026-10-10）

取消编辑原先依赖 `window.confirm`。本机 Wry 0.55.1 的 WKWebView delegate 未实现 JavaScript confirm 面板，桌面路径缺少确认 UI，导致未保存草稿无法退出。改为 App/Web 共用的原生 HTML dialog，保留继续编辑、放弃修改、Esc 取消、安全默认焦点与焦点恢复。工作区内部导航和主导航的未保存提示也复用该组件，不需要新增依赖或扩大权限。

38 项真实隔离 UI 流程及13项 Web/MCP测试通过。新增两项测试让浏览器 confirm 始终返回 false，验证取消现有编辑、空名称新草稿、未修改新建、继续编辑、Esc 取消和主导航切换；已保存 Markdown 保持不变，也不误创建记录。既有异步只读页签测试改为等待实际控件出现，没有放宽断言。CLI 构建、React 构建、格式检查与单独 Tauri check 通过。本轮未修改核心 Rust 领域逻辑，沿用此前84项通过的核心验证。

修复版 arm64 App 构建/ad-hoc 签名校验通过，Air 独立目录 `/Users/tu/Applications/Continuo-0.7.0-workspaces-fix1-20261010`，实际运行路径已核对（PID 74383）。保留原窗口与草稿，沿用已有数据。ZIP SHA-256 `c3c5e420125bf5926beac2642d74f74b2a2072dd15ecf0c331376523ef25c7ab`，App SHA-256 `fa6d6f9e6d5d9b932b7bd4a43f265d54444d4433ffe095d0848f4846011ac085`，两端一致。附同版 CLI/Web 与可选1426启动脚本，未自动启动 Web；真实桌面点击仍由用户在新窗口确认。源码未提交或推送。

## 源码准备、受限发现与工作区软链接（2026-10-10）

本地实现完成：已有源码提供 macOS 原生目录选择/绝对路径输入；查找在明确根目录内匹配 Git remote 或名称，支持 worktree 元数据，跳过符号链接、隐藏/构建目录和 vault；获取源码先展示 HTTPS 地址、父目录与新目录名，确认后执行 Git clone 或 SVN checkout。源码在外部真实目录，生成工作区的 projects/ 下是可验证软链接。每个入口仍经过 Service/catalog 和服务授权；本机路径/链接清单/下载状态不进入可迁移事件。

- 完整 Rust workspace 92 项通过，之后的发布错误处理调整经6项核心单元与10项工作区测试通过；schema-3 旧写入连接的升级专项也通过。八项新增测试覆盖真实临时 bare Git 克隆/原子发布/绑定/软链接、临时 SVN checkout/隔离配置、超时回收、下载期间并发编辑阻断、候选发现、软链接读写/替换/源码移动与删除保留，以及确认/网络权限/已有目录保护。
- 最新 CLI 上 UI 41 项、Web/MCP 14 项通过。三项新增真实隔离界面流程验证发现→确认绑定→生成→实际链接读写、下载预览/未授权网络禁用/过期草稿，以及准备期间主导航锁定；Web验证同一共享 API 与原生链接。界面测试初轮过早在放弃确认后的状态更新之前切换导航，改为等待准备面板关闭后回归通过，没有放宽断言。
- CLI、React 构建，Prettier/Rustfmt、diff 检查，独立 Tauri check 及 arm64 App 构建/ad-hoc 签名验证完成。索引升级4并原子替换旧写入触发器，保护源码链接清单不被旧客户端丢弃；Markdown可迁移格式没有加入本机路径。
- 原生目录弹窗未在隔离测试中打开，留待用户在 Air 点验；真实 agent 对链接的访问与权限仍待实测，不宣称软链接突破沙箱或替代项目指令。没有读取私人 agent 配置、克隆真实用户仓库或迁移源项目；所有仓库/路径夹具在临时目录。源码尚未提交或推送。流程详见 [虚拟工作区](workspaces.md)。

Air 交付完成：独立安装目录 `/Users/tu/Applications/Continuo-0.7.0-source-projects-20261010`，启动进程 PID 79943 的实际路径已核对，严格签名验证通过。沿用既有 Continuo 数据目录，保留旧包与旧窗口；没有自动启动新的 Web 服务，包内附同版 CLI、共享 Web 资产与可选 loopback 1427 启动脚本。既有工作区需重新生成，才能得到本轮新增的 projects/ 源码软链接。

ZIP SHA-256 `22a39c6e9d200131fd440a9ae9580ef32f2d18961b62867a7f25308479964550`；App 二进制 SHA-256 `ef9bef8d12f14d83809d4df4148bc13244a0d0df4c8b40c2244c068ab534c6a6`，Mini/Air 一致。交付包明确记录源码未提交状态与基准提交。没有阻塞；实际原生弹窗点击、像素效果及真实 agent 访问仍需用户在 Air 新窗口验收。

## 完整 Skill 包重构（2026-10-12）

能力模块新增独立 Skills 资料库：GitHub 仓库/tree/blob 来源、本机目录和 ZIP 添加，用户来源内的候选选择，文件树与只读 Markdown/原文预览，来源更新的新增/修改/删除差异、精确确认、历史回退与并发版本选择。没有全局发现市场，不提供 Skill 正文编辑；文本规则单独保留。Skill 原始 YAML、相对文件、资料、二进制和执行位保留，不执行脚本或安装依赖。详情见 [Skills](skills.md)。

- 最终 `cargo test --workspace --offline` 101 项通过。九项新增验证覆盖真实临时 Git fetch/archive 精确 commit/子目录/缺失分支与 export 属性保护、完整文本/二进制/执行位、ZIP 导入与路径穿越、三个 agent/profile 投递与工作区目录链接、原生目录/被改动链接保留、版本 CAS/确认/回退、存储完整性与入口权限、两个临时设备的完整包加密同步/并发 head、本机来源不上传，以及远端缺少包对象时整批拒绝导入与存储名不暴露明文摘要。
- 43 项真实隔离 UI 流程通过。新流程覆盖本机包添加/原文/资源预览、更新与实际历史回退、网络禁用、取消保留/放弃与准备期间实际主导航阻断。旧文本规则测试继续在独立规则组件覆盖。首轮回归修复旧用例的 tab 定位、Markdown 展示与历史列表加载的异步等待；导航测试改为检查真实点击不能离开，而不要求所有导航按钮使用 disabled 属性。并行构建时旧同步用例曾超时，完整回归结束后通过，未放宽断言或超时。
- 最终 CLI 上15项 Web/MCP 测试通过，新增完整包共享 API、资源实际保存与网络授权拒绝。前端 TypeScript/Vite 构建、Prettier/Rustfmt、diff 检查与独立 Tauri Cargo 检查完成；最终 arm64 App 构建与严格 ad-hoc 签名验证通过。Markdown渲染使用react-markdown/remark-gfm，禁用原始HTML及自动图片请求；独立chunk避免拖大主入口。新增依赖许可文本随包保留。
- 索引升级5阻止旧客户端丢失包记录/原生链接journal；Git完整包协议2分开加密因果事件与不可变文件对象，包内容缺失或损坏时不部分导入。主副本与历史仍以文件为真源，SQLite可重建。现有纯文本Skill不自动伪装成目录包，原记录和历史不删除。
- 没有导入私人 Skill/agent配置、访问用户私人来源或同步仓库。原生目录选择对话框、实际像素效果和真实 agent 对整个包的运行时加载仍需用户在 Air 实测；不把 jsdom、生成文件或进程检查当作加载回执。当前无 Windows/copy 投递回退、包垃圾回收、自动更新/同步或运行中热重载；更新后明确重新应用目标配置/生成工作区。源码未提交或推送。

Air 交付完成：独立目录 `/Users/tu/Applications/Continuo-0.7.0-skills-20261012`，实际启动路径与进程 PID 3452 已核对，严格签名验证通过。沿用既有 Continuo 数据，旧包/旧窗口保留，没有自动启动 Web 服务。包附同版 CLI、共享 Web 资产、可选 loopback1428脚本、完整依赖许可文本与来源/未提交状态记录。

ZIP SHA-256 `26bddcbee0ecc6f2dc5ea4a848e0ad947b26200bb67c1645a00688c51f235f9c`；App SHA-256 `32c7ee5afbedc7b6c5528c2e5a9a06242d0f5d17106c4bd33abcad3b92b16a0a`，Mini/Air一致。没有交付阻塞；真实GUI与agent加载仍需用户在新版窗口验收。源码未提交/推送。

## Skill 排版修复（2026-10-12）

根因为新页面使用未定义的 identity-tabs 和未配置的 actions 样式，来源 fieldset 也保留了浏览器默认边框。改为共享 ui-tabs、独立来源分段选择、作用于 Skill 区域的按钮组与表单 reset；导航位于页面标题之后，添加时隐藏重复的顶层添加按钮，资料库/详情共用完整卡片。按钮组可换行并有12px间距，提交区与输入区通过24px外距、18px内距和分隔线分开。文本规则页也复用共用页签，不扩大到其他模块样式。

101项核心、43项真实隔离UI及15项Web测试通过，CLI、TypeScript/Vite、格式与diff检查、独立Tauri App构建/严格签名验证完成。没有新增镜像CSS实现的单元测试。额外以独立Chrome无头实例、隔离真实loopback Web/MCP服务与临时Skill目录进行渲染验收，检查GitHub表单、本机导入、完整包详情和760px窄屏。截图为 /tmp/continuo-layout-github.png、local.png、detail.png、narrow.png（后面三项共用continuo-layout-前缀）；实际测量fieldset边框0px、来源切换按钮间距6px、提交按钮距输入区43px，截图已人工查看。没有把jsdom当成像素验收，也没有使用真实私人Skill或agent profile。

排版修复已交付Air：`/Users/tu/Applications/Continuo-0.7.0-skills-layout-20261012`，实际进程PID35276及安装路径已核对，严格签名验证通过，沿用原有数据并保留旧窗口。ZIP SHA-256 `97e9697d56c6d7f3ff4e3172865081fb24c0fbf4762c30590d2ffd4e9ce1e5e3`；App SHA-256 `16fbed8edeb44eed2799dda2e79a843a521e2036fd2e11c24b3ce996976f5f71`，Mini/Air一致。附同版CLI/Web与可选loopback1429脚本，未自动开启新Web。源码未提交或推送，无交付阻塞。


## Skill 作用空间首版（2026-10-12）

能力界面改为 Agent 作用空间与 Skill 资料库。文本规则入口及编辑器移除，已有记录与因果历史保留。新操作 skill.scopes、scope_inspect、scope_read、scope_import_preview、scope_toggle 通过统一 Service/catalog 暴露给 CLI/MCP/App/Web。原生目录可用、资料库未启用、Continuo 管理、外部包、原生设置停用和外部修改分别显示；真实已安装版本与资料库新版本不会混淆。

启停由 native journal/历史及工作区不可变生成负责；本机选择在身份重新应用与自动刷新中保留，同名同字节也不能获取另一个记录的安装归属。兼容旧安装路径以精确已记录包版本识别，索引6拒绝旧 writer 丢失范围选择。工作区旧目录保留，返回新目录；可明确选取实例查看继承的 Skill，并回到实例范围调整。外部目录仅预览或明确确认收录，未接管时不能直接启停。

- cargo test --workspace：110 项通过。新增真实临时目录覆盖三种 adapter 启停、身份刷新、过期范围摘要、外部修改保护、完整包收录预览、工作区新旧目录、profile 版本独立更新、已安装文件预览、原生 Codex 停用、Hermes 外部目录、服务权限、索引旧 writer、旧路径归属和同名同字节归属。
- npm run test:ui：41 项通过。移除4项旧规则表单测试和1项 App 规则计划测试，加入3项真实 Skill 范围流程：启停与原始外部文件保留、外部完整包收录、App 新入口、只读限制、操作中主导航阻断、新工作区目录。
- CLI 构建后 npm run test:web：15 项通过；npm run build、Prettier 与 cargo fmt 检查通过。
- 独立 Tauri manifest 的 release App 构建通过，arm64 开发包通过 codesign --verify --deep --strict。不是正式 notarized 发行。
- 独立临时 Chromium/CDP 与真实 core 数据渲染1280×950和760×1050，检查浅色/深色、原始 Markdown、范围切换和真实工作区停用。宽屏没有水平溢出，表格列间距16px，开关宽56px、标题22px。截图 /tmp/continuo-scopes-{native,preview,dark,workspace,disabled-workspace,narrow}.png；脚本 /tmp/continuo-scopes-visual.mjs。没有使用用户浏览器 profile、原生 agent 运行缓存或私人同步仓库。

最后回归修正了新增 manifest 归属读取的编译引用，以及索引版本断言；旧路径与同名归属回归补齐。测试最终全部通过，未放宽超时、授权或保护断言。

交付与验证分开：本地构建包已归档为 /tmp/Continuo-0.7.0-skill-scopes-20261012.zip。实际 SSH 检查返回 Air SSH unavailable on both LAN and SakuraFrp，尚未传输、安装或打开 Air 新 App。源代码未提交或推送。

本地 ZIP SHA-256：1c5cb08f31843b3826583d05b34f31e75e64caf9036c5594b2d9cd0b3780b5d0；App SHA-256：146a31cd470c2d7d694d0cfbc6e23748af0826a850171696db784b0de9d265b0。归档包通过严格签名校验。


## SSH 执行端首版（2026-10-12）

新增 continuo-client 接口 crate，SSH 持久 MCP 通道、本机连接配置、执行端 epoch、权限交集、断线不确定结果及无回放。App、Web、CLI bridge 接入同一 Manager；领域业务仍在 continuo-core。主机选择清除旧页面状态，远程 chooser/reveal 明确拒绝，提供执行端路径输入。连接元数据及SSH凭据不进入Git同步。用户已要求之后直接更新Air固定Continuo.app，约定见 docs/delivery.md。

最终 cargo test --workspace 116项通过；两个React连接配置测试使用真实CLI/stdin的本地记录通过。npm run build、CLI构建、独立Tauri manifest App构建、格式检查与codesign严格校验通过。StdIO测试覆盖实际MCP并发读、权限和断线，本机控制器测试覆盖真实领域写入、旧epoch拒绝、配置CAS、注入/权限及符号链接保护。

网络验证分开：npm run test:web 在默认沙箱返回 listen EPERM 127.0.0.1，0通过，不能算回归通过。多次提权请求等待被打断，未取得执行结果；之后未再反复请求授权。完整网络UI回归、真实Air→Mini SSH操作及Air安装尚未完成。默认SSH检查还返回Library路由日志/状态写入 operation not permitted，无法据此断言Air真实离线。用户授权已经明确，工具执行环境仍限制工作区外写入和网络，未绕过。

本地交付包 /tmp/Continuo-SSH-latest.zip，含App、CLI、Web、许可证、SSH说明与 install-air.command。固定目标 /Users/tu/Applications/Continuo.app，沿用原有数据；脚本尚未在Air执行。源码未提交/推送。

归档SHA-256：c3b99a2c4ebb9969ed9db497545c569d988f4d9a421eb3e903fc19bd2b9b8896。

### 恢复执行权限后的实际验收（2026-10-12）

用户切换为完整执行权限后，15项Web/MCP测试及43项UI测试全部通过；日志 `/tmp/continuo-ssh-web-full-access.log` 与 `/tmp/continuo-ssh-ui-full-access.log`。Rust116项及App构建结果沿用同版已通过的检查，此后未修改功能代码。

首次使用旧Air内网地址172.16.65.13连接超时；FRP认证成功后在Air读取en0=172.16.66.41，并使用已知主机指纹验证新IP直连。安装及后续验收通过LAN完成。仅更新北京办公站点的SSH别名/路由记录与设备元数据；保留河津家庭站点地址，智能路由已记录lan:172.16.66.41。

初次传输包SHA-256与上述归档一致。Air安装脚本完成临时展开、保留原有数据目录、设置App启动环境、重新ad-hoc签名和固定位置替换。App `/Users/tu/Applications/Continuo.app` 实际进程PID79320核验成功，严格签名验证通过；本机plist使用既有 `/Users/tu/Applications/Continuo-Demo-0.1.1-6f8b2ad/data`。安装后因设置环境及重签名，二进制SHA-256为 `cd745871af6ab808f6711ceff9938ff3b591a27f6f980a529ff04e70d026859a`，不与原始签名包SHA混用。CLI及共享Web资产位于 `/Users/tu/Applications/Continuo-support`；没有启动额外Web服务、导入私人配置或删除旧交付包。

真实SSH脚本 `/tmp/continuo-live-ssh-smoke.py` 及结果 `/tmp/continuo-live-ssh-smoke.log`：使用Air已安装CLI bridge、Air本机临时vault与Mini临时vault/profile/source，验证Air→Mini真实持久MCP通道、远端Markdown记录、完整Skill导入和原生软链接启停、原始来源保留、旧epoch拒绝、只读写入拒绝、远程文件选择拒绝，以及切回Air后本机领域为空。初次脚本未发送MCP初始化完成通知而被协议拒绝；补齐正确协议流程后上述真实链路通过，无功能代码改动。没有使用真实agent profile、用户私人同步仓库或内部运行状态。

此前沙箱阻塞的网络测试、真实SSH与Air安装现已完成。源码仍未提交或推送。实际像素体验、远程SSH主机的用户正式配置及运行中agent重新加载效果仍需用户确认，不把临时验证配置写入用户日常vault。

## Skills 预览、固定页签与标签（2026-10-12）

点击无反馈的原因为预览渲染在整张列表下方，长列表将预览推到视口外。改为 App/Web共用原生HTML dialog，立即显示读取状态，支持关闭、Esc和焦点返回；失败在预览内显示，关闭后的迟到读取结果不覆盖后续预览。两个页面改名“Agent 中的 Skills”“我的 Skills”，共用同一 Skills页头与持久导航；页签只替换下面的内容。受管理Skill可从预览进入标签及版本管理。

标签写入Markdown管理记录data.tags，通过统一skill.set_tags及CAS权限检查暴露给App/Web/CLI/MCP；不修改原始SKILL.md或文件包，不改变内容审核摘要。来源更新、文件版本回退保留当前标签；可添加/移除/复用、搜索、筛选，删除最后一个筛选标签后恢复全部。索引7阻止旧本机writer丢失标签，Git协议2与不可变文件包不变。

- cargo test --workspace：119项通过。新增三项涵盖标签规范、权限/CAS、审核兼容、原文件与原生链接保留、更新/回退、删除SQLite重建、临时bare Git同步和并发head保留、旧schema6写入拒绝。首次完整回归发现既有工作区升级断言仍为6，随升级调整为7后完整通过。
- UI45项及Web/MCP15项通过，均使用真实隔离核心。新增UI流程覆盖读取尚未返回时弹窗可见/可关闭/焦点恢复、Esc、标签增删筛选及原始文件保留。原Skill文件资源预览测试改为等待导入操作结束后按钮可用，新标签建议输入按实际combobox语义定位；没有放宽超时或保护断言。
- CLI构建、TypeScript/Vite构建、格式/diff检查、独立Tauri release构建及严格ad-hoc签名校验通过。
- 真实隔离Chromium/Web/MCP检查浅色、深色、标签详情和760px窄屏；1280×950时预览完全在视口内，页签切换前后top=208.875、left=232、height=41.796875一致。截图 `/tmp/continuo-scopes-{native,preview,tags,dark,workspace,disabled-workspace,narrow}.png` 已人工查看；脚本 `/tmp/continuo-skill-tags-visual.mjs`。不使用用户浏览器profile或真实agent目录作为夹具。

Air更新完成，固定App `/Users/tu/Applications/Continuo.app` 实际PID89311、路径及严格签名核验通过；数据目录沿用原位置，CLI/Web固定目录一并更新。最新安装CLI经真实Air→Mini SSH临时夹具验证标签保存、原文件不改、Mini软链接启停、只读拒绝、旧epoch拒绝及Air领域为空；脚本 `/tmp/continuo-live-ssh-tags-smoke.py`，结果 `/tmp/continuo-live-ssh-tags-smoke.log`。未配置用户日常远程主机或导入私人配置，未启动额外Web服务。

本轮ZIP `/tmp/Continuo-Skills-latest.zip` SHA-256 `fe30260998c61c486acf0758a5f7401c741946536012a3ff1ebcb9e6a4d8df6b`，原始App二进制 `e5d71bb26d7f007817fff34209f45d7a3920541fcb8ffb799ae53b2e1025cf81`；Air设置数据环境并重签名后的二进制 `cbf464e0209f2fcf0286d09b0cf0d5f00bb7d520d921e7426eebed60a5a7c52a`。源码仍未提交/推送。真实Air界面体验由用户确认，原生agent运行中是否重新加载不以文件更新冒充回执。

## Skills 页签改名（2026-10-13）

按用户决定，两个页签改为“安装”“仓库”。列表标题、预览跳转相关提示和Skills文档同步统一名称，保留共用页头与固定导航；没有改变安装、标签、来源更新或存储逻辑，也没有为文字替换新增测试。

CLI构建、Rust119项、UI45项、Web15项、TypeScript/Vite构建、格式/diff检查及独立Tauri App构建/严格签名验证通过。首轮并发构建时一项原有源码准备导航测试失败；构建结束后完整UI45项通过，未改变断言或超时。日志 `/tmp/continuo-skill-names-{rust,ui,web,app,format}.log`。

Air固定 `/Users/tu/Applications/Continuo.app` 已更新并启动，实际进程PID28394与严格签名已核验。原有数据目录保留，同版Web资产及CLI已替换到固定支持目录，没有启动额外Web服务或写私人agent配置。

交付ZIP `/tmp/Continuo-Skill-tabs-latest.zip` SHA-256 `950d8c0f554d291a64b56eb0844734dafc246006798d67e0d25c4bed6e31fc9f`；原始App二进制 `15f9f3fba836d353dcf2532c86e55ff571131916c08d9938b6ad74894fd867e7`；Air设置启动环境并重签名后的二进制 `c9da2bf4b0216fb245d7b52a7b9f2f519f79557f0a03a2f6476f07e11578e2a4`。源码未提交或推送。

## Skill 安装状态文案（2026-10-13）

“目录可用”改为“已安装”，计数、筛选与表格列名统一；保留独立的Continuo管理归属。安装位置说明解释文件/链接存在、原生加载尚未确认、管理记录及停用后归属保留。原生设置停用的已有文件计入已安装，显示“已安装 · 原生停用”，不假装当前会话已加载；管理归属算法及原生启停逻辑未改变。

Rust119项、UI45项和Web15项通过；CLI、TypeScript/Vite、独立Tauri App构建、格式/diff检查及严格签名校验通过。回归复现既有源码准备导航用例的异步取消等待问题；将放弃修改事件通过React act完整等待，专项及完整45项通过，没有放宽断言或超时。日志 `/tmp/continuo-installed-{rust,ui,web,app,format}.log`。

Air固定App已替换并启动，实际PID34009、路径与严格签名已核验，原有数据保留，同版CLI/Web资产已更新；没有启动额外Web或修改私人agent配置。ZIP `/tmp/Continuo-Installed-latest.zip` SHA-256 `dc90e88f1dd74025f8242bfbd47879fd44ab591d54431f79b7c9d5d74f06da64`；原始App二进制 `27ff65723e25c802f00cac04b85e57a69e90e3d85650b65cb50268dc18755f2d`；Air设置启动环境并重签名后的二进制 `b83e8a3c2c54ed1a7cffd6521a5ff748d40f4a159c6eb5b1659b55c9ec5ad8db`。源码未提交或推送。

## 实例、工作区与 agent logo（2026-10-13）

安装位置选择拆为“实例”“工作区”。实例先选agent再选profile；工作区按workspace ID独立列出一次，在详情选择查看哪个agent的安装。工作区不受实例agent筛选，没有登记实例也可管理。公共定义、原生目录格式及各adapter启停覆盖保持现有核心逻辑；切换只改变所查看的安装。标题和agent选择在读取过程中保留，旧位置的读取结果不会显示到新位置；空实例与空工作区各自给出入口，不要求先登记实例来使用工作区。

新增共用AgentBrand组件与Claude Code/Codex/Hermes图像，应用于Skills选择、实例、Agent配置及适配能力卡片。图像字节来自CC Switch固定commit，来源及SHA记录于src/assets/agent-logos/source.json；上游MIT版权文本及补充SVG图集MIT版权文本随包位于licenses/agent-logos，详细说明见THIRD_PARTY_NOTICES.md。核心adapter和品牌表现分开，未增加第四种agent、依赖或存储字段。

- Rust119项、UI47项、Web/MCP15项通过。新增两项真实隔离UI流程覆盖工作区去重、在不存在Codex实例时切到工作区、三个agent安装选择、Hermes/Codex目录链接独立、一个agent停用不改另一安装、实例目录保留及公共工作区capability_ids不被本机启停改写。既有工作区流程适配新的独立入口。
- 补充Vite客户端资源类型声明后TypeScript/Vite构建通过；格式/diff检查及独立Tauri release App构建/严格ad-hoc签名通过。新增测试按实际switch语义定位启停控件，没有放宽断言/超时。
- 隔离Chromium及真实Web/MCP验收：所有可见logo加载成功，1280px视口无水平溢出，预览在视口内；公共页签切换top/left/height一致。切换工作区Hermes→Codex保留标题，工作区列表仅一条。人工查看浅色、深色、工作区/Codex与760px窄屏截图。脚本/tmp/continuo-location-visual.mjs，截图/tmp/continuo-location-{native,preview,tags,dark,workspace,workspace-codex,disabled-workspace,narrow}.png。没有使用用户浏览器profile、私人配置或真实agent目录作为夹具。

Air固定App已更新打开，实际进程PID42180和严格签名核验通过，原有数据保留；同版CLI/Web与图像资源、许可证已一并交付，没有启动额外Web服务或操作运行中的agent。ZIP/tmp/Continuo-Locations-latest.zip SHA-256 `596a7b7f8bbe05e27bd3a9097fc5901fb9aa6ea93ea8ed66f896fc7f4d67a1c3`；原始App二进制 `a54a9284606297b301826e8b5c1ea14606214e86e34ce1d590713a9407aa762d`；Air设置启动环境并重签名后 `91b6a27c9117afdb04ddc2e908579c17f9feadaad81d01d2291565c2a7e35e29`。源码未提交或推送，真实Air像素体验由用户确认，不把文件生成当作agent运行时加载回执。

## MCP 安装与仓库 · 2026-10-13

对照只读 CC Switch commit 2db86e94da13365caae55bb08d09295e31500d21 的 MCP 服务、Claude/Codex/Hermes 格式、原生路径与界面。此前主要支持定义/设备映射、stdio 有界检查及注册文本，缺少对现有实例的实际管理。新增 MCP「安装」「仓库」、原生读取和隐藏值预览、明确纳入管理、启停/更新、解除管理和中断恢复。

原生格式经 AgentAdapter 实现，通用安装逻辑不分支判断 agent。stdio/HTTPS HTTP 注册、环境/header/bearer 引用、Codex cwd 与 Hermes 多 profile 契约已验证。未知或显式 SSE 传输不自动转换；原生专用字段保留，畸形文件、名称占用、外部修改和链接路径阻止覆盖。导入的原生参数及认证仅在实例私有快照中保存，通用 mapping/prepare/probe 不返回它们；名称/描述变更不丢认证。

安装与连接验证分开：安装成功只表示原生文件更新。当前协议检查只验证 stdio initialize/tools/list，不调用工具、自动信任或登录。HTTP 检查、OAuth/秘密存储、工作区级 MCP、身份/预设批量安装、跨 agent 策略编辑和服务器依赖安装仍未实现，完整对照见 mcp.md。

验证证据：

- Rust workspace：126 项通过；新增 7 项 MCP 安装测试涵盖三家合并/注释及专用字段保留、HTTPS/引用/cwd、profile 隔离、显式导入、秘密与参数隐藏、外部编辑/碰撞/畸形文档/SSE/链接拒绝、故障恢复、只读权限和临时 bare Git 的事件/本机状态分离。
- React/UI：49 项通过；MCP 专项验证真实 Web→CLI→core 的导入/启停、私有值隐藏、位置保留及 HTML 确认。完整回归定位并修复同一工作区后台刷新卸载源码准备表单的实际问题；保留在途响应、输入和原有权限/版本断言，未放宽超时。
- Web：15 项通过；CLI 先构建，使用隔离数据与 loopback 服务。未启用公开监听或宽松 CORS。
- npm build、Prettier、cargo fmt、git diff --check 通过。独立 Tauri release manifest check、App 构建和严格 codesign 验证通过。
- 真实隔离 Chrome 检查 1280×950 与 760×1050、明暗主题、三家 logo、安装/仓库页签位置和原生预览。两页签容器均 top=208.875、left=232、height=41.796875；无页面/列表横向溢出，按钮列 gap=16px；原生秘密标记未渲染。
- 实际 Air→Mini MCP-over-SSH，在两端新建临时 vault 与临时 Hermes 配置完成原生安装/启停/导入及恢复原有认证，检查接口不泄露秘密。readonly 拒绝写入、旧 epoch 拒绝跨主机写入；测试临时目录已清理。未使用真实 agent profiles。

本机日志：/tmp/continuo-mcp-{rust,ui,web,app,tauri-check,format,visual,ssh}.log。视觉截图：/tmp/continuo-mcp-{install,preview,library,dark,narrow}.png。

Air 经 LAN 172.16.66.41 安装，固定 /Users/tu/Applications/Continuo.app，正常退出旧 App，保留旧数据和隐藏 App 备份；Web/CLI 更新到 Continuo-support。新 App 实际进程 PID 59645，已激活，严格签名验证通过。原始 App SHA-256 f65e24e7be68593b615a250e6c04deccc6f5376ee50b824beedb54183b2c656f；Air 设置数据目录并重新签名后 SHA-256 c7f03bb5390b5996f865634137ac1ef5a655987fbe41941a04cd2aa6309f7e76；CLI SHA-256 4b68ab3d8690914b2e5acae4ed137823ff06b547bbe157db512050a5ff69cb37。

开发版 /tmp/Continuo-MCP-latest.zip SHA-256 9fae2cb9b5902824fed22d7309755e002bf52704094cb1166713569e4f371038，附原始 CC Switch/LobeHub 图标来源与许可，以及新增 toml_edit 等依赖许可。source base=9495a26e95af55e834f143fd4082213e763634b7，当前源码未提交/推送；索引/writer fence=8，Skill 同步协议=2。参考仓干净未改动，未迁移个人配置、创建远端仓、发布或推送。

## 2026-10-13 工作区 MCP

- `cargo test --workspace`：133 项通过，包括新增 7 项工作区 MCP 契约/状态测试。覆盖 Claude Code 与 Codex 的 HTTP/stdio 原生文件、没有实例时安装、Hermes 明确未验证的工作区支持、精确预览 CAS、映射/工作区版本变化、外部改动/缺失/软链接拒绝、旧目录保留、Skills 与 MCP 相互保留、实例认证隔离、只读权限与版本 8 writer 拒绝。临时 bare Git 验证定义同步与本机路径、参数、安装选择和生成目录分离。
- React/UI：50 项完整串行回归通过，新增真实 Web→CLI→core 工作区安装测试，验证各 agent 独立选择、启停、旧目录保留、无实例依赖、跨仓库页签选择保持及 Hermes 禁用状态。首次完整回归有一个既有 Git 同步异步检查超过测试等待窗口；未改测试断言/超时/产品实现，在无编译并行的完整回归中全部通过。
- Web：15 项通过，CLI 已先构建；普通浏览器使用隔离 loopback MCP 桥接，没有 mock 数据或公开监听。
- `npm run build`、Prettier、cargo fmt 和 git diff --check 通过。

本机验证日志前缀：`/tmp/continuo-workspace-mcp-`。工作区启停写入新目录，使用时须打开新目录并新建会话；测试不声称 Claude/Codex 运行时已信任、登录、授权或热加载。索引/writer fence=9，portable Markdown 和 Skill Git 协议2不变。

实际隔离 Chrome 已复查最终布局：1280 宽及 760 窄窗口、明暗主题、工作区仅列一次、三家 logo、启停预览与复制目录入口。无页面或列表横向溢出；安装/仓库页签位置一致（top=208.875、left=232、height=41.796875），操作列 gap=16px。截图前缀 `/tmp/continuo-workspace-mcp-`。原生秘密值未渲染。App release 构建与源包严格 codesign 验证通过（arm64、ad-hoc）。

独立 Tauri release manifest check 已通过。Air 经内网 172.16.66.41 替换固定 App，正常退出旧窗口、保留现有数据和隐藏备份。已激活新版实际进程 PID 76545；严格签名验证通过。Air 重签名后的 App SHA-256 `9cc2ca998a3c181ff6e044cd15cf7657d7b4c8dbd9c48f7cfa6d62ce88bc170f`，CLI SHA-256 `a6a086e56d1de639504309adf0b056742e799bceeace972eac0f3320e7e4b03b`。

开发包 `/tmp/Continuo-Workspace-MCP-20261013.zip` SHA-256 `f3f934fb759733cf5f6edac588cf388c2e3968ddfd7fde85443f5733ca214fc4`；含 709 份依赖许可文本及 agent 图标来源/许可。归档中的 air_installed=false 表示打包时状态；Air Continuo-support/version.json 已记录实际安装、进程和签名后 hash。源码未提交/推送，参考仓依然干净，未迁移私人配置。

最终实际 Air→Mini MCP-over-SSH 验证通过：Air 使用刚安装的 Continuo-support CLI，Mini 使用新版 CLI，在两端全新临时数据目录完成工作区 Codex MCP 启用/禁用，生成路径确认在 Mini，旧原生文件保留。原生实例启停/私有导入、隐藏秘密、readonly 拒绝写入和过期 epoch 拒绝操作也通过。临时目录全部清理，未使用私人 agent profiles。日志 `/tmp/continuo-workspace-mcp-ssh.log`。

## 2026-10-13 Hermes 工作区 MCP 说明

界面、错误说明与项目文档统一表述：Hermes 暂不支持工作区级 MCP 配置；在「实例」管理 profile 的连接，工作区会话仍可使用该 profile 的 MCP。说明区用选中 agent 的名称和 adapter 支持能力，未添加 agent 行为分支或绑定新 profile。相关既有 UI 流程 1 项通过，Web 15 项、Rust workspace 133 项、React 构建、Prettier、独立 Tauri release check、App 构建/严格签名及 git diff --check 通过。上一轮完整 UI 50 项结果保留，未把本轮专项回归记作完整运行。隔离 Chrome 复查文字、760 窄窗口和页签位置，无横向溢出。

Air 经 LAN 172.16.66.41 差量传输至新的临时包，再正常替换固定 App；已打开并激活 PID 91918。旧数据与 App 备份保留。build=`workspace-mcp-copy-20261013`，Air 签名后 App SHA-256 `37d412ee021c4000b6e5a9f34373af60fcfae12fe79145c361e99d4a8bcf3c67`；CLI SHA-256 `a6a086e56d1de639504309adf0b056742e799bceeace972eac0f3320e7e4b03b`，与已验证 Air→Mini 工作区流程所用 CLI 相同。本机日志 `/tmp/continuo-mcp-copy-{ui,web,rust,build,app,tauri-check,visual,transfer,air-install}.log`。源码未提交/推送，无私人配置迁移。

## 2026-10-13 移除设备资料登记模块

按产品决定移除设备资料领域：导航、概览、最近更新、整块通用编辑表单、草稿状态均已删除；模块数由实际列表计算。CLI/MCP/App/Web 的统一操作目录和 Store::create 不再接受设备资料新建；普通 entity.list 和状态计数只返回九种在用内容。历史 Event/Markdown 解码仍兼容旧 device，ID 读取、因果版本、显式历史管理及加密 Git 同步保留；不删数据、不转换成提示词/Skill/Reference。SSH 执行主机、Agent 配置、跨设备同步及内部来源 device_id 保留。旧资料冲突没有跳转到已移除模块的按钮。

- Rust workspace 135 项通过；新增两项退役数据测试验证创建/目录拒绝、既有历史和源标识保留、临时 bare Git 同步、Markdown 重建与删除历史传播。可携带字段安全测试仍覆盖同样的拒绝边界，使用在用 reference 类型替代已移除类型。
- UI 50 项完整回归通过，设备页审计改为在用身份流程：无设备入口/API 类型、延迟页面响应不覆盖当前记录、未保存稿仍需显式放弃、版本冲突不覆盖稿。首次完整回归暴露一个 Skill 测试缓存已卸载按钮；改为每次在当前 DOM 文件树查找并同步点击，保留正文断言与超时，未修改 Skill 产品逻辑。
- CLI 先构建，Web 15 项、React build、Prettier、cargo fmt、git diff --check 通过。独立 Tauri release manifest check、App 构建及严格 codesign 通过。
- 隔离 Chrome 实际检查：设备导航=false、旧表单=false、概览模块数=5；SSH、Agent 配置、跨设备同步入口均存在。1280/760 窗口、明暗主题、MCP 安装/仓库/工作区无横向溢出，页签位置一致、按钮间距16px。截图 `/tmp/continuo-device-removal-*.png`。

日志前缀 `/tmp/continuo-device-removal-`。portable Markdown 与 Skill Git 协议2、索引/writer fence9不变，不迁移私人配置、未提交/推送。

Air 经 LAN 172.16.66.41 差量更新到固定 `/Users/tu/Applications/Continuo.app`，已激活实际进程 PID 94511，严格签名通过。build=`device-module-removed-20261013`；Air 重签名后 App SHA-256 `266b5bc59dfc75d2dc1647b66810290006c66dd0da8efb900b7eb9a671d14375`，CLI SHA-256 `17ff4dd9e505cde59fe0685d8195d9198be902e0ce62d99c7806951148a7e714` 与交付源一致。现有数据目录沿用、旧 App 隐藏备份保留。安装的 CLI 在新临时目录验证两项操作目录均不含 device、创建被拒绝、状态无设备资料计数但内部 UUID 仍有效；测试目录已清理。结果记入 Continuo-support/version.json，日志 `/tmp/continuo-device-removal-air-install.log`。

## 2026-10-13 身份安装双预览

- 身份固定「安装 / 仓库」页头；安装包含实例/profile 和独立工作区。当前文件直接读取执行主机，不用备份冒充实时内容；生成文件可按常驻指令、Reference 文件与差异切换。已有原生配置、已管理身份、外部修改和当前会话加载分别表示。
- 新增 5 项 Rust 测试覆盖三家适配器的真实临时原生文件、References 不常驻、生成受阻仍能读取实际内容、过期摘要和外部修改拒绝写入/撤回、工作区独立读取上一代及新目录发布、管理/写入授权和拒绝跟随符号链接。
- 新增 5 项 UI 测试，真实 loopback Web → MCP → Rust 验证安装、References 文件预览、差异、撤回、过期拒绝、迟到响应不覆盖新实例、共享草稿对话框和工作区更新。原身份快捷应用测试改为验证在身份安装页完成应用，适配能力仍留在 Agent 配置。
- 完整验证：140 项 Rust、55 项 UI、15 项 Web；CLI、React 构建及格式检查，独立 Tauri 检查、macOS arm64 App 构建与严格开发签名验证。测试全用临时目录；没有用真实 agent profile 或私人同步仓库作为测试夹具。
- 隔离 Chrome 实际检查明暗主题、1280px 双预览、760px 窄窗、工作区生成前后：页签坐标完全相同、预览间距 16px、logo 正常、无横向溢出，Reference 正文不出现在常驻文件。路径默认单行收起，展开可查看完整路径。
- 当前会话加载仍没有原生回执，不自动重启 agent。工作区修改身份来源仍由工作区 Markdown 组合管理，安装页不按 agent 私自建立另一套身份配置。撤回恢复上次应用之前的版本，不宣称一次删除全部历史。

Air 交付已确认：通过内网 `172.16.66.41` 替换并打开固定 `/Users/tu/Applications/Continuo.app`，实际进程 PID `38338`，严格签名校验通过；保留原数据目录。安装构建 `identity-install-previews-20261013`，已安装 App SHA-256 `1fa5c888fefebc55eeede537891d50482709811b464256d530fef864a6e0790b`，CLI SHA-256 `1a8ebfd92ca076a68a61057d6b6ad3bef927fa1b68e1495f1e44bd409f421112`。Air 上用临时目录实测新接口、原生文件读取/应用/撤回与 Codex 工作区生成通过，未写入真实 profile。

## 2026-10-13 导航与可选入口

- 主导航顺序为预设、身份、工作区、SKILL、MCP；任务、会话默认隐藏，在导航设置中分别开启。概览仅通过 Continuo 标识进入；Agent 配置、跨设备同步和开发工具保留独立入口。概览与最近更新遵循入口偏好，关闭可选模块不删除数据。任务工作流未扩展。
- 完整侧栏、66px 图标栏和应用内悬浮球共用导航条目；位置和模式仅保存在当前客户端。布局切换不重建当前编辑组件；关闭正在编辑的可选模块沿用共享草稿确认。悬浮菜单支持 Escape、外部点击、模式恢复，悬浮球支持鼠标拖动和键盘移动，窗口缩放保持可见。
- 新增 5 项真实 Web → MCP → Rust UI 测试：默认入口顺序与可选模块、偏好保存、图标/悬浮切换保留草稿、跨模块确认、关闭可选模块保留草稿与真实记录、键盘焦点/Escape/位置记忆、本地存储异常不阻断。原测试显式选择可选入口，并跟随 SKILL 名称。
- 140 项 Rust、60 项 UI、15 项 Web 回归通过；当前受影响的 5 项导航测试再次通过。CLI/React 构建、格式校验、独立 Tauri manifest 检查、macOS arm64 App 构建及严格 ad-hoc 签名验证。
- 隔离 Chrome 实际检查完整侧栏、图标栏、设置、悬浮球和菜单、明暗与 760px 窄窗。真实鼠标拖动将位置保存为视口比例，拖动不会误开菜单；菜单和悬浮球保持在视口内，无横向溢出。临时夹具与浏览器 profile 均独立，不操作真实 agent 配置。

补充键盘检查：打开未保存内容确认框时，悬浮菜单不拦截 Escape；原生确认框先处理取消，菜单和草稿保留。此行为通过真实接口的导航集成测试，随最终包交付。

Air 最终交付确认：内网 `172.16.66.41` 替换并打开固定 `/Users/tu/Applications/Continuo.app`，构建 `navigation-modes-optional-modules-20261013-r2`，进程 PID `10431`；严格签名通过，旧数据目录保留。已安装 App SHA-256 `5593813210f3fa35bafb7ea423efb8b15df70a94466472ad7d111f3c2899b204`，CLI SHA-256 `1a8ebfd92ca076a68a61057d6b6ad3bef927fa1b68e1495f1e44bd409f421112`。Air 临时夹具验证原生身份读写、撤回与工作区接口通过，安装 Web 资产包含导航模式及可选入口。真实 Chrome 的 Escape 默认取消确认框后，悬浮菜单和身份草稿仍保留。

## 2026-10-14 紧凑页面与辅助说明

- Skills、MCP、身份、预设、Agent 配置使用单条共享页头，内层面板提供当前操作；工作区、任务、会话、同步及开发页面统一紧凑标题。预设没有重复的单项分页，受管运行没有第二个页面标题。说明移入小问号，真实状态、错误、冲突、路径、来源和适配限制继续显示。
- 140 项 Rust、15 项隔离 Web 测试通过；UI 覆盖 62 项，其中新增 2 项辅助说明的键盘、悬浮、点击与关闭测试。全量运行 61 项通过；同步表单测试遇到预检任务尚未完成时触发下一按钮的等待问题，改为等待控件恢复可用并等待真实同步结果，单独重验通过。其余 UI 源码未在此次重验前后改变。
- CLI、React、macOS arm64 App 构建、格式检查、独立 Tauri manifest 检查、严格 ad-hoc 签名校验通过。无新增前端依赖，无真实用户配置作为测试夹具。
- 隔离 Chrome 使用真实 Web → MCP → Rust 服务，检查 7 个主要页面、安装/仓库切换、Skill 添加表单、辅助说明不推移内容、Escape 关闭、明暗主题与 800px 窗口。1440×900 窗口中，Skills/MCP/身份/预设页头均为 42px，安装内容起点为 128px，工作区内容起点为 120px；未出现横向溢出。8 条临时原生 Skill 可在同一窗口展示，行内不再重复当前实例来源。

Air 交付确认：内网 `172.16.66.41` 更新并打开固定 `/Users/tu/Applications/Continuo.app`，构建 `compact-page-headers-20261014`，进程 PID `41062`，严格签名与当前资产摘要校验通过；保留原数据目录。已安装 App SHA-256 `4cbc868cde1def7e704a84d21eee11e792756fde39f61dc9101ba9b4e477a79b`。校验以当前包清单引用的前端资产为准，不将支持目录残留的旧散列文件误当成活动页面。

## 2026-10-15 完整应用、来源更新与 SSH

- 身份/预设的完整应用统一预览指令、References、Skills 和关联 MCP。缺少映射、名称冲突或外部修改时阻止写入；允许明确排除 MCP。实例共用原生文件锁、持久 journal 和本机元数据事务，撤回/中断恢复同时处理文件与安装记录；工作区沿用新目录发布及旧目录保留。手动停用的 MCP 不被后续完整应用静默开启，预览和结果不返回私有参数或认证值。
- 新增 `identity.bundle_preview`、`identity.bundle_apply`、`configuration.reconcile`、`filesystem.browse` 和 `system.version`，均经共享 Service 与操作目录校验权限。接口保存与同步导入后按已应用目标的自动更新策略刷新；App/Web 可见、无草稿且无长操作时约每 3.5 秒检查 Markdown 来源。关闭界面不创建后台守护进程，agent 可显式调用 reconcile。文件更新、待处理和外部改动分别显示；未获得运行中 agent 的加载回执，不自动重启 agent。
- SSH 增加只读 CLI/数据路径检测、版本能力兼容提示、网络/认证/主机指纹错误分类。Agent 配置和项目准备可浏览实际执行主机目录；不自动安装远端 CLI、接受陌生指纹或重放断线写入。目录接口不读文件正文、不跟随目录链接，限定结果数量并要求管理权限。
- Rust workspace 152 项通过，新增 9 项完整应用测试与 3 项客户端检测/错误分类测试。覆盖三家适配器、隐藏值、零写入阻断、过期预览、手动停用、MD/API 策略更新、工作区发布、文件和元数据中断恢复、目录权限/链接、本机旧 writer 拒绝与临时 bare Git 同步分离。
- React/UI 全量 65 项通过，Web 15 项通过。最终目录选择回调补齐草稿及预览失效处理后，相关 5 项 UI 再次通过；其中项目准备测试改为等待异步控件可用，保留原断言与超时。CLI、React 与 macOS arm64 App 构建、Prettier、cargo fmt、独立 Tauri release manifest 检查和严格 ad-hoc 签名验证通过。
- 隔离 Chrome 使用真实 loopback Web → MCP → Rust，验证完整应用、MCP 隐藏值、外部 Markdown 更新原生身份文件、目录选择、明暗主题与 800px 窗口；未发现横向溢出。截图 `/tmp/continuo-complete-{bundle-preview,applied,source-updates,directory,directory-dark,directory-narrow}.png`。
- 实际 Air → Mini SSH 在两端全新临时目录验证探测与版本、目录浏览、Hermes work profile 识别、完整预设/MCP 应用及 API 编辑后的自动更新，均通过；未使用真实 agent profiles 或私人同步仓库。日志 `/tmp/continuo-next-air-ssh.log`。

本机验证日志为 `/tmp/continuo-next-{rust-release-check,ui-release,picker-guards-final,web-tests,visual,app-final,tauri-check,format-final}.log`。本机索引/writer fence 升为 10；portable Markdown 与 Skill Git 协议 2 不变。源码未提交/推送，无新增 Continuo 服务端，不迁移私人配置。

Air 交付确认：经内网 `172.16.66.41` 更新、打开并激活固定 `/Users/tu/Applications/Continuo.app`，构建 `complete-application-source-watch-ssh-20261015`，实际进程 PID `4069`。严格签名、当前 CLI/Web 资产摘要、新操作与版本能力均已验证；原数据目录和旧 App 备份保留。已安装 App SHA-256 `334978d5d8feabf2c4872f722e0d61467547d94424633d489dc9ca16a7e334cf`；源包 App SHA-256 `08ccc56c26a3cd692b94d5fe71a6da92c469b7e73ed476f9bfe9b001cc9cd857`。开发包 `/tmp/Continuo-Complete-20261015` 含 709 份依赖许可与 agent 图标来源/许可；安装记录位于 Air `Continuo-support/version.json`，日志 `/tmp/continuo-next-air-install.log`。

## 2026-10-21 提交前核查

- 汇总此前已交付但尚未提交的 113 个源码、测试、文档和图标资源文件。文件清单与常见凭据格式检查未发现本地数据库、密钥、运行时配置、构建缓存或生成二进制；唯一二进制资源是已注明来源与许可的 Hermes 图标。
- 使用已有依赖离线执行 `cargo test --workspace --locked --offline`，152 项通过；随后构建 CLI，隔离 Web 15 项通过。React 构建、Prettier、cargo fmt、独立 Tauri release manifest 检查及 staged diff 空白检查通过。
- UI 首轮 64 项通过，剩余同步表单测试在后台重试仍运行时读取 `job.result.uploaded`，超过该断言的默认等待窗口。停止并行编译后单独重验该项通过（1 项通过、64 项跳过），未改产品代码、测试断言或超时；此处不将两次运行记作同一轮全量 65 项通过。

本轮日志 `/tmp/continuo-push-{rust,cli,web,ui,sync-recheck,build,tauri,format,rust-format}-20261021.log`。没有重新部署 App、迁移私人配置或发布安装包。
