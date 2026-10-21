# Markdown 真源

Continuo 的内容记录以 Markdown 文件为真源，SQLite 是可重建的内容索引。App、Web、CLI 和 MCP 的修改都经 `Service::call` 写入同一套文件，不是保存数据库后再导出 Markdown。

## 文件布局

```text
vault/
  identities/<ID>.md       身份：正文为补充指令，头部关联提示词、资料、技能、MCP
  prompts/<ID>.md          提示词：正文常驻加载
  references/<ID>.md       资料：正文按需读取
  presets/<ID>.md          预设：独立组合层，可关联一个身份和额外资源
  workspaces/<ID>.md       虚拟工作区：正文指令与可迁移项目引用
  capabilities/ tasks/ mcps/ sessions/
  devices/               仅兼容旧设备资料，现已移除产品模块
  .continuo/
    history/<revision>.md 不可变的因果版本，包括删除版本
    history.json          版本校验与原子提交清单
    working.json          编辑文件与基准版本的对应关系
    local-state.json      本机状态的恢复副本，不可作为跨设备配置发布
  continuo.sqlite         索引与本机事务缓存，可删除后重建
```

十种可迁移记录采用同一格式。正文是 Markdown；`---` 之间的头部使用严格 JSON（兼容 YAML 的 JSON 子集），保存名称、关联 ID、扩展属性和因果信息。不接受任意 YAML 标签或隐式类型。身份本身也是 Markdown 文件，身份关联的提示词和 References 是各自独立的 Markdown 文件。

详情中的「Markdown 真源」显示实际文件位置。这与投递到 agent 的 `SOUL.md`、`CLAUDE.md` 或 `AGENTS.md` 是不同文件：前者是 Continuo 的可迁移内容，后者是适配器生成的原生应用结果。

## 直接编辑

可以修改正文、名称和数据字段；保留 ID、kind、revision、parents、device_id 和时间等因果字段。授权调用时会重新检查文件，直接编辑形成新的子版本。旧版本保存的修改请求会因版本过期而失败，不覆盖外部编辑。

在所属目录内重命名文件不会改变身份或删除记录。删除工作文件会产生 tombstone；完整历史仍保留。在正常删除后放回原文件可以恢复为删除版本的后继。中断投递留下的旧文件和基准不会触发自动恢复。

多个并发版本保留各自 `.md` 文件，界面要求明确合并；不使用时钟选胜者。不可变历史被改动、父版本缺失或文件使用符号链接、硬链接时会明确失败。编辑器不参与 Continuo 的锁协议，编辑时应避免同时保存同一文件；发现文件变化会保留已提交的因果版本并要求重新刷新。

`document.info` 返回本机源文件路径；`document.reconcile` 显式协调外部编辑。这两个操作与目标编辑/解除/恢复操作都由共享目录暴露给 CLI 和 MCP。

## 迁移、同步与本机恢复

完整迁移需要内容目录、`.continuo/history/`、`history.json` 和 `working.json`；只复制当前正文会丢失并发历史和删除记录。迁移到新设备时不复制 `local-state.json`、原生投递备份、密钥、运行目录或 SQLite；新设备生成自己的 device ID，重新绑定本机 agent 位置。尚未提供一键迁移包向导。

同一设备的完整备份应保留私有本机状态文件和原生投递 journal，它们用于恢复目标、同步配置、投递状态与撤回备份。SQLite 缺失时可以重建这些已完成操作的索引。不要将整个 vault 直接当作 Git 同步目录：本机状态可能含有路径、备份正文和密钥位置。

正常跨设备同步继续使用用户配置的加密 Git 存储。只发送校验后的可迁移因果事件，在接收设备落成 Markdown；不发送 SQLite、`local-state.json`、真实 agent 状态或原始会话内部记录。References 正文进入加密配置存储，但应用身份时仍只生成按需索引，不拼进常驻指令。

旧版 Continuo 自身的数据目录在打开时升级：校验既有事件，先提交完整文件历史，再生成工作文件。遇到同名来源目录、非法旧记录或历史缺失会阻止自动覆盖。索引版本升级为 5，并通过连接能力检查阻止已经打开的旧客户端继续写数据库；升级后使用新版 App/Web/CLI。

Markdown 和本机索引都是本地明文，目录权限 700、文件 600。远端事件加密不意味着本机静态加密；秘密仍应使用独立凭据存储，不能写入正文。

源码软链接作为本机派生记录单独校验；索引版本 5 阻止旧客户端写入时丢失链接清单。可迁移 Markdown 格式未因此增加本机路径。

完整 Skill 包是目录文件真源：管理元数据仍为 Markdown，原始文件字节保存在 .continuo/skill-blobs，展开目录为 skill-packages。迁移还需携带包对象，不能只复制管理记录，详见 [Skills](skills.md)。
