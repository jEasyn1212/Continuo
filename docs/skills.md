# 完整 Skill 包

Continuo 管理用户提供的 Skill 来源，不提供全局发现市场，也不提供 Skill 正文编辑器。Skills 页面分为安装与仓库；已移除文本规则页和编辑器。Skill 只读预览、导入、更新和版本回退。共享 App/Web、CLI/MCP 入口都走 Service 与统一操作目录。

## 来源与添加

- 本机目录：选择包含 SKILL.md 的完整目录，或选择用户指定的父目录并从其中的候选 Skill 中挑选。不是扫描整台设备。原目录不改动。
- ZIP：选择 ZIP，预览其中完整 Skill；拒绝路径穿越、重复路径、符号链接和超量解压。
- GitHub：填写仓库链接、分支/标签/commit 与可选子目录。也支持简单 tree/blob 链接（例如 tree/main/skills/research 或 blob/main/skills/research/SKILL.md）；含斜线的分支请用仓库根 URL 和独立字段明确指定。

GitHub 获取通过本机 Git，在私有临时仓库浅 fetch 精确 ref，记录 FETCH_HEAD commit，使用 git archive 读取该 commit 的文件。没有 checkout、hooks、smudge、子模块或依赖安装，不执行 Skill 脚本；不默默改用其他分支。默认 HEAD 表示来源仓库默认分支，固定 commit 不自动漂移。Git 认证使用本机凭据机制，日志不回显认证诊断；授权由入口网络/admin/writes 策略共同检查。本轮真实传输验证使用临时 Git 仓库，未访问用户私人仓库。

这是独立实现，参考 CC Switch 2db86e94da13365caae55bb08d09295e31500d21 的主副本、目录导入、来源和更新流程，没有复制其源码。该参考版本实际用 GitHub 仓库 ZIP，而不是本实现的精确 Git fetch/archive。

## 文件存储

```text
vault/
  capabilities/<ID>.md              Skill 的管理记录：来源、当前包描述、组合信息、因果版本
  .continuo/history/<revision>.md    所有管理记录版本，包括删除与冲突
  .continuo/skill-blobs/<hash>       完整文件字节的不可变主副本，可去重
  .continuo/skill-packages/<digest>/<原 Skill 名称>/
    SKILL.md                        原始 YAML 头部与 Markdown，不重写
    references/ scripts/ assets/ …   原文件、相对位置、二进制与执行位
  .continuo/skill-staging/<ticket>.json   本机预览票据与来源位置
  .continuo/local-state.json         本机来源路径等恢复信息，不同步
  continuo.sqlite                   可重建的内容索引
```

SQLite 不保存唯一的 Skill 正文。管理记录与不可变文件共同构成真源；展开的 package 目录根据包清单与 blobs 校验，不复制 .git 和 .DS_Store。不同来源的同名 Skill 可在仓库并存，组合到一个原生目录时明确报名称冲突。完整迁移/备份必须包含管理记录、因果历史与 skill-blobs；skill-packages 可在缺失时重建。不能只迁移 Markdown 元数据。

单文件限8 MiB，单包64 MiB/2048文件，SKILL.md限64 KiB；文本预览限256 KiB，超出或二进制仍完整保存。来源目录拒绝符号链接、硬链接和特殊文件。包内脚本可以保存与投递，但安装不执行它们。保存完整包不是凭据检测，导入预览需要确认包内没有私人凭据。

## 更新、冲突与移除

Github来源支持检查更新：获取记录的来源/ref/目录，按完整文件路径、字节摘要和执行位比较，列出新增、修改、删除。确认精确预览票据与当前因果版本后，产生新的管理版本；本机目录/ZIP用导入新版本完成相同流程。内容没变化不重复更新。历史包保留，可以回退为一个新因果版本，不覆盖旧历史。

下载失败、过期预览或目录冲突不会覆盖当前包。并发更新保留两个 head，界面选择并预览要使用的包后，明确引用全部 head 创建合并版本；时间不选胜者。移除产生 tombstone，包和历史保留供恢复，原始来源目录不删除。移除后需调整身份/预设/工作区关联并重新应用；当前没有垃圾回收或历史包彻底擦除。

## 原生应用

身份、预设和虚拟工作区依然以能力ID关联 Skill。原生投递使用 adapter 的具体 skills 位置，以原始名称建立指向完整 package 的目录软链接。Codex 工作区使用 .agents/skills，Claude Code 使用 .claude/skills，Hermes 使用 .hermes/skills；profile 级投递沿用对应已绑定实例的路径。

常驻指令只列名称、用途和 SKILL.md 入口，正文与资源按需读取。原生应用沿用预览摘要、版本检查、journal/回滚与外部改动保护；不会替换不属于 Continuo 的现有 Skill 目录。macOS/Linux 当前使用软链接，不提供 copy 回退或 Windows 包投递。更新仓库后，已应用目标需明确重新应用配置，虚拟工作区需重新生成；不会宣称运行中 agent 已重载。

既有纯文本型 Skill 记录与历史不删除，也不伪装成完整目录包；请导入原始 Skill 目录。共享 API 保留旧能力接口供兼容，新 Skills 界面不提供旧文本型 Skill 编辑。

## Git 跨设备同步

完整包不依赖另一台设备再次访问上游。Git continuo-sync 分支的协议版本2支持：

```text
manifest.json
 events/<revision>.json    加密的因果管理事件，包清单也在密文里
 blobs/<opaque-id>.json    独立加密的文件字节
```

文件用 ChaCha20-Poly1305 独立加密，存储ID按同步密钥和内容摘要派生，远端名称不直接暴露明文内容摘要。协议事件与包对象使用不同 AAD 命名空间。新设备验证所有清单、大小、完整性和包对象后再导入事件，还原原文件。缺少任何所需对象时整批事件不导入；随机nonce、因果头、tombstone与普通fast-forward push语义保留。

本机绝对路径、预览票据、安装链接、agent配置、SQLite和密钥不上传。没有包时仍使用事件协议版本1；包同步需要各设备使用本轮协议版本2客户端，旧客户端会拒绝包含blobs的仓库。每次同步的远端协议文件合计上限256 MiB，仍是手动、全历史同步；暂未实现增量读取与历史压缩。本机原始文件明文存储，远端加密不能替代本机凭据存储。

格式依据：[Agent Skills](https://agentskills.io/specification)。参考实现：[CC Switch skill service](https://github.com/farion1231/cc-switch/blob/2db86e94da13365caae55bb08d09295e31500d21/src-tauri/src/services/skill.rs)。


## 安装

此页按“实例”和“工作区”分别选择安装位置。实例属于具体 agent/profile，先通过 agent logo选择 agent，再选择实例。工作区是独立的公共定义，列表按workspace ID显示一次，不由实例的agent筛选；没有实例也可使用工作区。进入工作区后，在详情切换查看Claude Code、Codex、Hermes的安装，不将工作区归属于某个agent。

未生成的工作区也可选择，首次启用时生成。工作区公共指令、项目引用及Skill关联保持agent无关；安装目录及本机启停覆盖依旧按adapter独立。切换agent时工作区标题与logo选择保持在原位置，目录和Skill列表加载当前adapter的数据，旧读取不会显示到新安装位置。右侧显示已安装、管理关系、来源和启停操作，可搜索、筛选及只读预览。点击Skill立即打开当前屏幕内的预览面板，先显示读取状态；可以关闭或按Esc返回，读取失败也在面板中显示。受管理Skill可从预览进入“仓库”管理标签与版本。

- 已安装：在列出的扫描目录里发现 SKILL.md，不等于运行中的会话已经加载；原生设置停用的文件仍属于已安装，但单独显示停用状态。预览已安装的原始 SKILL.md，不用仓库的新版本冒充当前生效版本。
- Continuo 管理：原生 journal 或工作区 manifest 能证明该位置及链接目标归属。不能仅凭同名或内容相同推断接管。
- 仓库未启用：完整包已保存在库中，当前范围没有安装，可以直接启用。
- 外部 Skill：已有原生目录可预览，并可预览完整包后确认收录。收录保留原目录，尚未接管，同名目录不覆盖。首版不会直接停用未接管的外部目录。
- 外部修改或同名占用：启停被阻止，原文件保留。源库有新版本时单独显示“更新此范围”，不会把来源更新当作所有范围已经更新。

原生实例启停使用与身份应用相同的锁、journal、预览摘要、版本比较和回滚链。选择作为 native application 的本机数据保存；重新应用身份/预设、自动刷新不会恢复明确停用的 Skill。依赖图仍由 core 检查，启用时加入依赖，不能停用仍被其他已启用 Skill 依赖的包。身份指令的按需索引随实例应用更新，不自动启动或重启 agent。

工作区启停选择独立保存在本机，不改可同步工作区真源，也不改旧目录。事务生成新的不可变工作区版本并更新本机指向，界面给出新目录与重开会话提示。在工作区选择“同时查看实例级 Skill”可查看明确指定的同 agent/profile；继承的受管理 Skill 通过“在实例调整”进入对应范围，不在工作区停用共享实例 Skill。

Codex 标准 ~/.codex 实例投递到官方用户级 ~/.agents/skills；旧 ~/.codex/skills 作为兼容目录预览，显式自定义 CODEX_HOME 保留实例 skills 目录。自定义兼容目录是否被安装的 Codex 版本发现需实际验证。Codex config.toml 的 skills.config 中明确 disabled 的路径单独标出，不用目录存在冒充启用，也不默默改写用户原生设置；需先在原生配置中启用。Hermes 各 profile 的 skills 和配置中最多32个合法外部目录可预览，最多扫描2048个条目、每目录512条，支持一层分类目录；扫描不完整、格式无效或不可读项列入问题。插件、账号同步 Skills、额外未列出的目录和内部运行缓存不宣称已覆盖。

CLI/MCP/App/Web 共用操作：skill.scopes、skill.scope_inspect、skill.scope_read、skill.scope_import_preview、skill.scope_toggle。toggle 必须提供 scope_id、id、enabled、当前 scope snapshot、Skill expected_revision；写操作需要 writes/admin。只读目录预览不执行包内脚本。路径、启停状态和安装备份均留在 local-state/native journal，不参与 Git 同步。

目录规则依据：[Codex Build Skills](https://learn.chatgpt.com/docs/build-skills)、[Claude Code Skills](https://code.claude.com/docs/en/skills)、[Hermes Skills](https://hermes-agent.nousresearch.com/docs/user-guide/features/skills)。本轮验证使用隔离目录，未验证真实登录会话加载。

本机派生索引当前为9，并阻止仍运行的旧版 writer 修改同一 vault，以免旧程序丢失新增的启停选择和标签。文件包和 Git 协议2不变。旧窗口保留，但后续编辑请使用新版 App。

## 仓库与标签

“安装”和“仓库”共用同一个 Skills 页头和页签导航；切换只替换下面的内容，不移动导航按钮。“仓库”保存完整包，管理来源、版本和个人标签，不提供原始 Skill 正文编辑。

标签保存在 `capabilities/<ID>.md` 管理记录的 `data.tags` 中，随因果事件加密同步；SQLite仅索引。原始 `SKILL.md` 和包内文件不会增加 Continuo 标签。标签支持添加、移除、复用已有标签、搜索和筛选；每个 Skill 最多32个标签，每个标签1–32个字符，去除首尾空白并按不区分大小写去重。不把标签加载到 agent 的提示词中。

统一操作 `skill.set_tags` 输入 `id`、`expected_revision` 和 `tags` 数组，需要 writes，组织标签不需要原生安装 admin 权限。只读入口不能修改；过期 revision 被拒绝。标签不改变 Skill 内容审核摘要或已安装文件；来源更新及文件版本回退保留当前标签。跨设备并发修改仍保留多个因果 head，由用户明确整理，不自动选择覆盖。
