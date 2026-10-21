# SSH 执行端（首版）

Air 是操作端，Mini 是执行端。SSH 传输 MCP 请求，所有领域操作仍经过执行端的 Service::call 与统一操作目录。SSH 不交换配置副本，不替代 Git 同步，也不要求 Continuo 托管的服务端或公开 HTTP 监听。

## 使用

顶部“选择执行主机”可添加 SSH 主机。填写主机名称和系统 SSH 别名（如 mini），可先「检测连接与路径」：只读查找 PATH、常见 CLI 安装位置及版本，回填绝对路径；已有 CLI/数据目录输入会保留并核对。远端数据目录留空时建议 ~/.continuo，连接前可修改。远端必须已安装兼容 CLI；本版不自动安装、升级或迁移远端数据。

默认只读。明确开启修改内容、agent/Skill 管理、Git/同步、MCP 检查或受管进程操作；入口权限与连接配置取交集，执行端再次通过 Service 策略检查。MCP/进程检查仍需每次请求明确确认。SSH 账号本身的 OS 权限不由身份提示词或这些应用权限隔离。

使用系统 OpenSSH 和 ~/.ssh/config 的端口、密钥、ProxyCommand；不保存密码、私钥或 access key，不自动接受未知主机指纹。首次连接需先在终端确认合法主机指纹并完成 SSH 认证。CLI/data 路径使用 POSIX 单引号转义，SSH 别名拒绝空白、shell 字符和选项注入。

连接建立持久 MCP stdio 通道，读写并发请求按 ID 对应；连接故障使当前通道失效，不自动重连、不重放写入，也不回退本机。写入后失联返回结果不确定，需重新连接并读取执行端状态后决定是否重试。

## 主机和路径边界

切换前检查未保存内容及正在执行的操作。服务端也阻止切换正在执行的请求。切换建立新 execution epoch，旧上下文的调用被拒绝；Web 同时轮换认证 token，App 清除页面数据与草稿、重建模块实例。多个客户端的运行会话各自固定到已连接的主机，不因另一个窗口修改配置自动改变目标。

选 Mini 后，身份、Skill 资料库、agent/profile、MCP、工作区和路径均来自 Mini。安装链接和 AGENTS.md 等文件由 Mini 核心修改。远程文件选择和 Finder reveal 不会弹到 Air 或伪装成可用：可手动填写或浏览远程绝对路径，并调用远端已有的源码查找接口；工作区目录复制后在正确的执行设备使用。已提供只读远程目录选择，列出子目录、父目录、主目录及可选隐藏目录；不读取文件内容、不跟随软链接，每次最多 500 项。配置根目录与项目来源、查找/克隆父目录可使用此接口。本版没有客户端文件上传/SFTP。

本机连接配置保存到 client vault 的 .continuo/client-connections.json，CAS revision 和文件锁防止并发覆盖，文件权限600；拒绝符号链接。连接标签、SSH 别名和绝对路径只在客户端保存，不进入领域事件或 Git 同步。SQLite 与 Markdown 领域真源不改变。

## 接口

新增 continuo-client 接口 crate，管理传输与本机连接配置；continuo-core 不包含 SSH 或新增 agent 分支。

- `continuo --data-dir CLIENT_VAULT connection status`：运行会话、执行端 epoch、连接配置 revision。
- `connection save/select/reconnect/remove --input FILE`：明确的本机连接管理。修改需当前 expected_revision；save 的 host 包含 id、label、destination、binary、data_dir、revision、permissions，新 host 的 id/revision 为空。
- `call METHOD --connection ID|selected --input FILE`：在选定远程执行端调用统一领域接口，不默默修改默认主机。
- `bridge --allow-writes --allow-admin ...`：供 App/Web/agent 使用的 MCP 执行端桥；包括 continuo_connection_control 工具和核心操作目录。tools/call 的 `_meta.execution_epoch` 绑定执行端，连接后先获取 status。
- 原有 `mcp` 保持原地服务；`mcp --connection ID|selected` 使用桥。原有不带 --connection 的 CLI call 不改变执行位置。

App 使用同一 Manager；Web 仍只监听127.0.0.1，通过本机 CLI bridge 连接 SSH，保持 Host/Origin 检查、禁止宽松 CORS、token 和权限边界。普通浏览器不调用 Tauri invoke，也不使用 mock 记录。

## 本轮验证边界

116项 Rust 测试已通过，包括真实核心 stdio 通道的并发读、权限拒绝、断线检测、本地领域写入、旧 epoch 拒绝、连接 CAS、权限、路径/命令注入和配置符号链接保护。两项 React 连接配置流程通过真实 CLI + stdio 适配验证，无端口、无 fake 领域记录。

CLI、React 构建、独立 Tauri App 构建、格式检查和严格 ad-hoc 签名校验通过。执行权限恢复后，完整 Web 回归15项及 React UI回归43项通过（包含上述两项连接配置测试）。

使用 Air 已安装的 CLI bridge，经真实 Air→Mini SSH持久通道验证：远端 Markdown 创建、完整 Skill 包导入、临时 Hermes profile软链接启停、原始来源保留、旧 epoch拒绝、只读写入拒绝、远程 chooser拒绝，以及切回本机后 Air领域数据为空。两端均使用隔离临时目录，没有使用真实 agent profile或私人同步仓库。

Air最新 App已替换到固定 `/Users/tu/Applications/Continuo.app`，实际进程与严格签名已核验；继续使用原有 Continuo数据。CLI/Web位于固定 `Continuo-support`。部署详情与当次校验记录见 [验证](verification.md)。真实 agent在运行中重新加载及最终像素验收仍由用户在 Air确认，不把文件投递或进程检查当作加载回执。


## 连接检测与兼容性（2026-10-15）

connection probe 只运行固定 SSH 检测脚本与所选 CLI 的 --help，不创建远端 vault、不接受新主机指纹、不安装或升级 CLI。网络/解析/端口/认证/主机指纹失败分别报告，原始 SSH stderr 不回显；响应和时间受限。连接后通过 system.version 的 API、功能契约与本机索引识别远端能力，旧核心明确显示升级提示。

filesystem.browse 在实际执行端运行并检查 admin 权限，路径与浏览结果不进入 portable 事件。自动检查失联时读取本机连接状态显示中断，不切换到本机、不自动重放写入。CLI/MCP 可调用相同 probe/目录/完整应用/来源检查接口。
