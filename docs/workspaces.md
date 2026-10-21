# 虚拟工作区首版

工作区围绕一组工作组织上下文：选择身份或预设，再组合工作区指令、提示词、按需 References、skills 和关联项目。它有独立导航，不属于身份或本机 Agent 配置。身份提供角色，预设提供资源组合，工作区提供具体工作的上下文。

## 使用

1. 在「工作区」创建记录，填写指令，选择身份或预设及额外资源。
2. 添加 Git、SVN 或仅本地的项目引用，在「关联项目 → 绑定本机目录」准备源码：已有源码可使用原生目录选择器；查找源码只在选定范围内推荐候选；没有源码则选择父目录和新目录名称，预览后明确获取并绑定。
3. 在「在 agent 中使用」选择 Claude Code、Codex 或 Hermes，预览指令、文件和源码软链接后生成目录。
4. 复制或打开生成目录。Codex Desktop 中将该目录添加为项目；CLI 使用界面提供的命令。Hermes 使用工作区选择入口，并根据原生提示确认项目 skills 信任。

首版不会自动打开特定桌面 agent 或切换已有会话。生成完成表示文件已写入，不表示运行中的 agent 已读取；新版本需从新目录开启会话。原生沙箱、访问权限和信任确认仍由 agent 自身决定。

## Markdown 与设备配置

`workspaces/<ID>.md` 是可迁移真源，正文为工作区指令，头部关联身份/预设、提示词、References、skills 和项目引用。与其他内容一样保留因果版本、并发冲突和删除记录，使用用户配置的加密 Git 同步。

项目引用仅携带名称、类型和远端地址。首版 Git/SVN 接受不含凭据、查询参数或片段的 HTTPS URL，暂不接受 SSH 地址。仅本地项目没有可迁移路径。不会自动克隆或自动绑定；用户自行确认候选或已有目录。Git 查找读取仓库的远端配置并比较地址（支持匹配已有 SSH remote），匹配地址不等于验证源码内容或访问权限。SVN 与仅本地项目目前按目录名推荐。

本机路径、绑定版本和生成目录记录保存在私有 metadata/`local-state.json`，不进入同步事件；SQLite 仍为辅助索引。新设备重新绑定项目目录。不要直接同步整个 vault 或生成目录。

生成路径是 `.continuo/workspace-runs/<工作区 ID>/<agent>/<内容摘要>/`，包含当前指令、资料、skills、README 和本机 `PROJECTS.md`，**不复制关联项目源码**。`projects/<名称>-<项目 ID>` 是指向本机真实源码目录的软链接；修改链接里的文件会直接修改原项目。若搜索工具不跟随链接，明确搜索项目路径或使用 `PROJECTS.md` 中的真实路径。软链接不授予 agent 额外权限。修改关联项目之前应读取其自己的 AGENTS.md、CLAUDE.md 等约定，工作区指令不能替代项目约定。

| Agent | 工作区指令 | 原生 skills 目录 | 使用条件 |
| --- | --- | --- | --- |
| Claude Code | `CLAUDE.md` | `.claude/skills/continuo-<ID>/SKILL.md` | 从生成目录启动，遵守访问权限 |
| Codex | `AGENTS.md` | `.agents/skills/continuo-<ID>/SKILL.md` | 桌面添加为项目，或从该目录启动 CLI |
| Hermes | `AGENTS.md` | `.hermes/skills/continuo-<ID>/SKILL.md` | 空本机 Git 根用于发现 skills，需要用户原生信任确认 |

Hermes 的空 Git 根没有 remote、源码、提交或继承模板/hooks，不执行自动信任。工作区指令不写入全局 `SOUL.md`。References 和 skill 正文保存在各自文件中，常驻指令只列用途和读取位置，按需加载。skills 必须通过既有审核，依赖通过共享能力检查。

身份/预设的 MCP 关联只作建议。MCP 安装页可按工作区与 agent 明确启用，Claude Code 写 `.mcp.json`，Codex 写 `.codex/config.toml`；Hermes 暂不支持工作区级 MCP 配置，在「实例」管理 profile 的连接，工作区会话仍可使用该 profile 的 MCP。MCP 与 Skills 共用版本生成器，更新任一项保留另一项，须从新目录开启会话。配置与工具权限由原生 agent 管理，见 [MCP](mcp.md)。工作区不是账号、身份隔离或权限沙箱。

## 版本与保护

预览捕获完整来源版本和本机绑定版本，生成时重新检查摘要。来源变化需重新预览；绑定操作使用工作区与绑定两个版本进行 CAS。数据库事务保证计划从同一索引快照读取。

内容变化生成新目录，旧目录与用户新增文件保留。重复生成相同版本复用目录，但生成文件或受管项目链接被外部修改时拒绝覆盖；源码目录移动/删除、链接替换和异常路径会显示状态。源码与 Continuo 数据目录必须分开，避免循环链接和将本机私有状态暴露进工作区。删除工作区产生 tombstone，不删除项目源码或以前生成的目录。首版没有自动清理旧目录或在稳定目录内热更新。

## 查找与源码获取

默认查找三层，接口最大六层；队列与访问上限 2000 个目录、最多 50 个候选，遍历主动时间预算三秒。跳过隐藏目录、缓存/构建目录、符号链接和 Continuo 数据目录，不扫描整台设备，不读取源码正文，也不自动绑定。Git worktree 的 gitdir/commondir 元数据用于寻找本机 remote；有 include 等复杂配置时可能需要直接选择目录。

目录选择器首版支持 macOS，App 和本机 Web 经同一 Service 接口调用；其他平台可输入绝对路径。选择器不产生远端路径映射。原生 GUI 点击由用户验收，隔离测试不打开真实系统弹窗。

获取源码只支持项目定义中的无凭据 HTTPS 地址。Git 使用默认分支克隆，SVN 执行 checkout；不会获取 submodules 或 SVN externals。先下载到用户所选父目录内的私有临时目录，重新检查工作区/本机绑定版本与父目录身份，再以不覆盖的原子重命名发布，随后绑定。已有目录（含空目录）一律不覆盖。失败/过期会清理自己的临时目录；发布成功但绑定失败时保留源码，并要求刷新后手动绑定。

获取必须满足服务层写入、管理和网络权限，并提供精确预览摘要与 `confirm_clone: true`。当前网络开关仍沿用 `--allow-sync`，它会允许该入口的网络操作；界面不自行扩大授权。未开启网络的 Web 可查找/绑定/预览，获取按钮禁用，可先用原生 Git/SVN 获取源码。Git/SVN 进程超时上限 90 秒，不自动重试或在已有目录执行 pull。

Git 不继承全局 hooks、模板或过滤器配置；macOS 使用系统 osxkeychain 凭据助手，不保存或导出凭据。保留标准 HTTP(S)/ALL_PROXY 与 NO_PROXY 环境变量，不打印其内容。SVN 使用独立临时配置、非交互模式和禁用凭据缓存；需要交互认证的仓库可先用原生 SVN 检出再绑定。参照 [Git clone](https://git-scm.com/docs/git-clone)、[SVN checkout](https://svnbook.red-bean.com/en/1.8/svn.ref.svn.c.checkout.html)。

## Agent 可调用接口

App、Web、CLI、MCP 都经 `Service::call` 与共同 operation catalog：

- `entity.create/update/delete/resolve`：工作区 Markdown 内容，`kind: "workspace"`。
- `workspace.inspect {id}`：来源、绑定、生成状态和实际 Markdown 路径。
- `workspace.map_project {id, expected_revision, expected_mapping_revision, project_id, path?}`：绑定或解除本机目录。
- `workspace.choose_directory {purpose}`：`source/search/clone` 的本机目录选择器。
- `workspace.find_projects {id, project_id, root, max_depth?}`：受限查找，返回候选，不修改绑定。
- `workspace.clone_preview {id, project_id, parent, directory_name}`：明确远端与全新实际路径，返回摘要。
- `workspace.clone_project {id, project_id, parent, directory_name, plan_digest, confirm_clone, timeout_ms?}`：确认获取并绑定。
- `workspace.preview {id, target_agent}`：只读计划及 `plan_digest`。
- `workspace.generate {id, target_agent, plan_digest}`：生成本机目录。
- `workspace.reveal {id, target_agent}`：macOS 请求在文件管理器打开目录。

本机路径预览、绑定、生成和打开受服务层管理权限约束；写操作另需写权限，不启动真实 agent。CLI/MCP 参数格式由 `system.describe`/工具目录查询。

原生发现依据：[Codex 指令](https://learn.chatgpt.com/docs/agent-configuration/agents-md)、[Codex skills](https://learn.chatgpt.com/docs/build-skills)、[Claude skills](https://code.claude.com/docs/en/skills)、[Hermes 上下文](https://hermes-agent.nousresearch.com/docs/user-guide/features/context-files/)、[Hermes 项目 skills](https://hermes-agent.nousresearch.com/docs/user-guide/features/skills/#project-local-skills)。已验证实际生成文件和隔离接口，尚未对真实 agent 会话做加载回执验收。

完整目录型 Skill 按原始名称链接到版本副本，不再重写 SKILL.md；旧文本规则接口继续保留。包文件与同步方式见 [Skills](skills.md)。
