# Continuo 核心模型 v2（终稿）

> 合稿：Claude（Orca worker），2026-12-21。
> 底稿是 Claude 版（同目录 `core-model-v2-claude.md`），按铲屎官 12-21 的五条拍板改过，并吸收了 Codex 版（同目录 `core-model-v2-codex.md`，已收进本仓库留档）的四块内容：内容分类和组合模型、推送前检查、0.7 迁移器、几条安全边界。
> 基线：分支 `jEasyn1212/continuo-v2-claude` @ `1051d4d`（0.7.0 原型）。
> 现状事实在 Mini 上对照代码和本机文件核实过，清单见附录 A。没核实的地方标了「未核实」。
> 本文是方案，不改代码。给开发看的精简规范在 [`docs/product.md`](../product.md) 和 [`docs/sync.md`](../sync.md)。

---

## 0. 结论先行

> **2026-12-21 修订。** 按 Codex 的交叉审查改过一轮。审查原文在同目录 `review-v2-codex.md`（已收进本仓库留档），逐条处理记录见附录 D。两轮拍板一条没动。
>
> **2026-12-21 第三轮拍板。** 原第 16 节的三个待定问题已经定了，写进 14.3，并相应改了 5.1、5.2、6.7、6.9、7.1、7.6、8.2、11.3、12、13。前两轮拍板没动。
>
> **2026-12-21 Codex 第二轮审查。** 19 条全部采纳，主要补在 6.9（快照一律存、锁记录校验）、7.4（收件人优先、业务密文范围）、7.6（按完整效果分级、生效清单、确认绑定、冻结不漂移、事务日志、片段级撤回、按逻辑条目判双改）、8.2（接管入口和日志）。处理记录在附录 D 末尾。三轮拍板都没动。

1. **一句话定位。** Continuo 把你写给 agent 的东西（规矩、资料、技能、MCP）放进**你自己的私有 Git 仓库**，再翻译成每家 agent 认识的格式装进去。你在 agent 里改了，也能收回仓库。换电脑时，克隆仓库、选一组布局、配对设备，一键装好。
2. **产品本体是仓库，不是 App。**
   - 仓库里以明文为主，人能直接读，也能在 GitHub 上看 diff。只有敏感项和你选定的文件是加密的。
   - 关掉 Continuo，各家 agent 照样能用生成出来的文件。
   - App、Web、CLI、MCP 是四个入口，都走同一个 `Service::call`。
3. **概念收敛成三样：条目、组合、布局。**
   - 一句话说清三者关系：**组合规定装什么、什么时候用；落点指向一个具体的原生配置；布局给各个落点分配组合和安装方式。** 设备只负责解密，和布局分开。
   - **条目**有三种：文字、技能、MCP 连接。另有密钥，供连接引用。
   - **组合**是一份有序的引用清单。一篇文字是常驻、按需还是手动，写在组合对它的引用上，所以同一篇不用复制。
   - 组合不嵌套。每个落点用的是：一份共用组合，加一份人格组合，再加可选的项目补充。
   - **布局**是带名字的配置，进同步仓库，可以有多组，例如 `mini-daily`、`air-light`、`claude-only`。布局里每个落点都有稳定 ID。
4. **适配器只翻译，不动手。**
   - 适配器读原生配置，输出「要写什么」。写入、备份、回滚、查漂移都由核心统一做。写入顺序是：先备份、先落写前日志，再写文件。
   - **宿主先筛字段、把敏感值换成句柄，再交给插件**，导入阶段也一样。
   - 插件以声明式清单为主，配一套内置变换函数。真要写代码的走子进程协议，而子进程插件一旦信任就是完全信任。
   - **数据仓不能安装、升级或运行插件，也不能往本机注册命令。** 每台设备要自己确认装哪个插件。
5. **技能默认用软链指回仓库工作区。** 可以按 agent 或按落点切换成生成副本。
   - **拉取到的改动先在隔离区合并、校验，再按风险放行**：纯文字直接更新软链指向的工作树；要确认的技能先冻结在旧版本，等你确认（7.6）。agent 不会读到半合并的内容或冲突标记。
6. **同步就是普通 Git**：用 merge，永不 force push，不按时间戳裁决冲突。
   - **提交前查一次**：只认你在预览里确认过的那份字节。**推送前再查一次**：查全部外发历史。
   - 拉取时，先把远端取到隔离区校验，合并后对最终文件树再校验一次。发现远端倒退就停。
   - **拉到别的设备的改动，按风险分三级应用**（第三轮决定）：纯文字默认自动应用，可一键撤回；本机手改过或两边都改了就先问；能执行代码或改变凭据去向的永远要确认。App 打开时每 5 分钟 fetch 一次，本地保存后约 30 秒自动提交推送。
7. **密钥先做简版。**
   - **用 age 多收件人加密。** 每台设备一把钥匙，另有一把**恢复钥匙**：恢复私钥用恢复口令加密后存进仓库。不能把口令直接当成收件人，因为 age 规定口令收件人不能和别的收件人混用。
   - **任一已信任设备核对配对码后，就能批准新设备。** 配对码绑定库 ID、一次性请求号和新设备公钥。
   - **密钥只按最新的收件人名单发布。** 离线时改的密钥先留在本机，联网核对名单后再加密推送，免得撤销某台设备后，又被离线设备重新泄露给它。
   - **签名设备名单、单一管理端**放进「以后加固」（第 15 节）。
   - **工作业务知识默认明文进私有仓，整文件加密只作为例外。** 加入设备、恢复、撤销时，所有密文一起重新加密。
   - **解密成功不等于可以把值交给新程序。** 放行绑定 M1 就做。
8. **会话删除，任务移出核心。** `~/.task` 作为「附属仓」挂接。
   - **0.7 的旧库走单向、可选的迁移器**：从只读快照里读 0.7 的明文本地库，挑可移植的内容导入，不需要旧密钥。
   - 不原位转换，也不把旧密文历史解开放进新仓。
9. **现有代码大约一半删除。**
   - core 共 15,299 行，其中约 8,300 行删除，另外整个 `continuo-client`（1,247 行）也删除。
   - 保留并改造的有：MCP 原生编解码、标记区块写入、写前日志和回滚、Skill 精确拉取、`Service::call` 操作目录、Web 本机桥接链路、通用 UI 组件。
10. **M1 就交付 App 加 CLI，在 Mini 上自用。**
    - App 主导航只有「知识库 / 本机应用 / 同步」三页。首次打开只有两个入口：「从这台电脑导入」和「从私有仓恢复」。
    - 范围是 Claude Code、Codex、Hermes 三家，工作、个人两个人格，共七个注入落点：一处改，全对齐。**三家一次接管**，任一家失败整体回到接管前。
    - M1 还包括：基本的布局选择、用恢复口令在全新 HOME 恢复、密钥放行绑定、第三方技能存快照、拉取后分级应用。设备配对、另存布局、附属仓、第三方技能从来源更新放到 M2。
    - **工期：M1 约 72 人日（66–78），全部约 115 人日（105–128）。** 第三轮拍板比上一版多了约 7 人日，依据见 11.3。
11. **原来的 3 个待定问题，铲屎官 12-21 第三轮都定了**（14.3、第 16 节）：三家一起接管；第三方技能来源和快照都存；拉取后按风险分三级应用。目前没有待定问题。

---

## 1. 现状诊断：为什么说概念不清、壳子不对、同步不行

| 症状 | 现状（已核实） | 根因 |
|---|---|---|
| 概念多、边界糊 | `model.rs` 的 `ACTIVE_KINDS` 有 9 类（identity/task/capability/mcp/session/prompt/reference/preset/workspace），另有兼容用的 `device`。身份、预设、提示词、References 四个概念说的其实是一件事：**拼一段给 agent 的上下文** | 按「表单」建模，没按「agent 实际吃什么」建模 |
| 接口膨胀 | `api.rs` 的操作目录约 **122 个操作**：`identity.scope_*`、`identity.bundle_*`、`configuration.*`、`target.*`、`deployment.*`、`process.*` 等多组接口做的是相近的事 | 每加一个领域就加一套 preview/apply/rollback |
| 真源人读不了 | Markdown 文件名是 UUID，头部是 JSON，带 `revision / parents / device_id / timestamp_ms`（`markdown.rs::encode`）；历史放在 `.continuo/history/`，旁边还有 SQLite 索引 | 自建了一套事件溯源，Markdown 只是事件的序列化格式 |
| 同步不行 | Git 里只有 `manifest.json + events/<rev>.json + blobs/` 加密事件（`docs/archive/0.7/sync.md`）。GitHub 上什么都看不懂，不能 diff，不能用普通 Git 工具；每轮读全历史；32 字节密钥文件要「通过独立渠道转交」，没有配对、恢复、撤销；**钥匙丢了全丢** | 把「整个知识库」当成机密，导致 Git 只剩传输功能 |
| 壳子偏成 harness | 大量代码花在：`process.rs`（模拟程序生命周期）、`deployment.rs`（受管 home）、`continuo-client`（SSH 执行主机）、`agent.prepare`（启动参数）、`session.resume_plan`（原生恢复）、`workspace*`（生成带源码软链的工作目录，1,704 行） | 产品边界没守住：「帮 agent 干活」和「帮人管知识」混在了一起 |
| 适配器写死 | `Registry::default()` 固定三家；`AgentAdapter` trait 有 20 多个方法，把启动、恢复、MCP、skill、受管配置混在一起；加一家要改 Rust 重编译；`AGENTS.md` 原来明写「新增 agent 需产品决策」 | 适配器被当成「功能开关」，没当成「格式翻译器」 |
| 实际没被用起来 | Mini 上**没有 `~/.continuo`**。真正在跑的是 my-hub、my-skills、Orca、`npx skills` 四套工具交叉软链：`~/.claude/skills` 里同时有指向 `~/my-skills/.skills`、`~/my-core/refs`、`~/.agents/skills` 的链接；Hermes 的 skills 里还有指向业务项目仓 `.claude/skills` 的链接 | 0.7 没解决铲屎官每天真实遇到的问题 |

最后一行最能说明问题：**v2 要解决的就是 Mini 磁盘上这张交叉软链网。**

---

## 2. 定位与边界

### 2.1 一句话

> **Continuo 把你写给 agent 的东西放进你自己的私有 Git 仓库，翻译成每家 agent 认识的格式装进去，各家里改了也能收回来；换电脑时克隆仓库、选一组布局、配对设备，一键装好。**

「超级个人 agent 终端」理解为「一个入口管所有 agent 的个人配置」。它不是终端模拟器，也不是又一个 agent。

### 2.2 壳子长什么样

- **本体**：一个私有 Git 仓库，建议叫 `continuo-home`。里面以明文为主，只有敏感项和选定的文件加密；离开 Continuo 也能读、能改、能用 Git 管。
- **App 和 Web**：M1 就有，共用同一套 React 界面。
  - App 是 Tauri 桌面应用。Web 是独立浏览器入口，走只监听本机的桥接。
  - 主导航只有三页：**知识库 / 本机应用 / 同步**。
  - 首次打开只有两个入口：「从这台电脑导入」和「从私有仓恢复」。
  - 详见第 8 节。
- **CLI**：一等入口，人能用，agent 也能调，因为 agent 天然会跑命令。
- **MCP stdio**：一等入口，给 agent 结构化地调用。
- **四个入口共用一套服务层。**
  - 都走同一个 `Service::call` 和同一份操作目录，约 45 个操作。
  - 权限在服务层判断：读、写、联网、管理分开标记。
  - **这几类操作必须在本机交互确认**：批准设备和确认新收件人、创建恢复口令、放行密钥给某个程序、信任插件、注册 merge driver，以及实际计划里含高风险效果的任何操作（由服务层判定，7.6）。agent 不能靠传参数给自己授权。

### 2.3 不做什么

- **不当 harness。**
  - 不启动、不停止 agent，不生成启动参数。
  - 不托管进程，不做 SSH 远程执行，不做模拟运行。
- **不碰会话和自动记忆。** 不读会话历史和 transcript，也不读 agent 自动写的记忆，例如 Hermes 的 `memories/`、Codex 的 `memories_1.sqlite`、Claude 的 `projects/`。
- **不管账号。** 不迁移 `auth.json`、`.credentials.json`、OAuth token。新机器上各家 agent 自己登录。
- **不管 harness 设置。**
  - 模型、主题、权限白名单、hooks、沙箱、项目信任列表，v2.0 都不管。
  - 原因：这些字段各家不通用，也常常是别的工具写进去的。比如本机 Claude 的 `settings.json` 里有 16 类 hooks。
  - 不改原生的信任和权限设置。
- **不碰项目仓里提交的配置。** 项目仓里的 `AGENTS.md`、`.claude/`、`.mcp.json` 归项目自己管。项目补充组合（M3）只写本机、并且被 git 忽略的文件，见 6.6。
- **不做**：技能市场、托管后端、实时同步、任务管理、MCP server 软件安装（不跑 npx / pip / uv）。
- **人格不是安全边界。** 人格指令不能隔离账号、文件和工具权限。不能宣称「切到个人人格就看不到工作的东西」，第 13 节有对应风险。

---

## 3. 核心概念模型

### 3.1 实体

| 实体 | 中文名 | 是什么 | 放哪 | 进同步？ |
|---|---|---|---|---|
| Note | **文字** | 一篇 Markdown。它自己不决定常驻还是按需，由引用它的组合决定 | `notes/<id>.md` | 是，明文；可整文件加密（例外） |
| Skill | **技能** | 按 Agent Skills 标准的完整目录（`SKILL.md` + 资源 + 脚本），原样保存 | `skills/<id>/`；第三方技能的来源记在 `vendor/<id>/lock.toml`，快照存在 `vendor/<id>/<variant>/`（6.9） | 是，明文；第三方技能来源和快照都进 |
| MCP | **MCP 连接** | 一个 MCP 定义，包括可移植字段、密钥引用、各家专属字段 `x.<agent>` | `mcp/<id>.toml` | 是，明文，密钥只存引用 |
| Secret | **密钥** | 被引用的敏感值 | `secrets/<名>.age` | 是，加密 |
| Set | **组合** | 有序的引用清单：哪些文字常驻、按需或手动，用哪些技能和 MCP。共用组合一份，人格组合和项目补充各若干份。**不嵌套** | `sets/<id>.toml` | 是 |
| Layout | **布局** | 带名字的配置：启用哪些 agent，每个落点用哪份组合，技能怎么装，本机变量的默认值，附属仓 | `layouts/<名>.toml`，**可以多组** | 是；不放密钥和绝对路径 |
| Target | **落点** | 指向一个具体的原生配置。由布局里的一条绑定展开，确定（适配器，配置根，原生 profile），再指定用哪份人格组合。绑定有稳定 ID；带多个原生 profile 的绑定会展开成多个落点（5.3） | 写在布局里 | 随布局 |
| Device | **设备** | 一台机器就是一把加密钥匙（一个收件人）。**设备和布局分开**：哪台机器用哪组布局，只记在本机 | 公钥在 `secrets/recipients.toml`；私钥在本机 Keychain | 公钥进，私钥不进 |
| Adapter | **适配器** | 一家 agent 的格式翻译规则，是插件 | 内置；本机 `~/.config/continuo/adapters/`；仓库 `adapters/` 只放携带副本 | 见 6.3 |

**三者关系一句话：组合规定装什么、什么时候用；落点指向一个具体的原生配置；布局给各个落点分配组合和安装方式。** 设备只负责解密，和布局分开。

关系（文字示意）：

```text
┌──────────────────────────── 私有 Git 仓库（同步真源，明文为主） ─────────────────────────┐
│  文字 notes/*.md ─┐                                                                       │
│  技能 skills/*/  ─┼─► 组合 sets/*.toml：共用 common ＋ 人格（work / personal）＋ 项目补充 │
│  MCP  mcp/*.toml ─┘     （引用上写 always / on_demand+when / manual，不嵌套）             │
│        │ 引用 ${secret:x}                ▲                                                │
│  密钥 secrets/*.age（加密）     布局 layouts/<名>.toml：落点 → 人格组合（可以多组）       │
└───────────────────────────────────────────────────────────────────────────────────────────┘
                 │ 适配器 render（翻译下去）                 ▲ import / 收回
                 ▼                                           │
   本机：~/.config/continuo/local.toml 选一组布局 + 本机差异 → 各家原生配置
         CLAUDE.md / AGENTS.md / SOUL.md / developer_instructions / 技能目录 / MCP 配置 / 插件目录
```

**用词约定**：

- **「组合」是通用叫法。**「人格」专指落点选用的那份组合，例如「工作」「个人」。
- 共用组合每个落点都会带上，不需要单独选。
- 不叫「身份」，因为它容易和账号身份、权限混在一起，0.7 的文档花了很多篇幅解释「身份不是权限」。
- 「人格」是 my-hub 里已经在用的词。

### 3.2 装载方式和组合规则

**三种装载方式，写在组合对条目的引用上：**

| 方式 | 进上下文的是什么 | 渲染成什么 |
|---|---|---|
| **常驻** `always` | 全文每轮都在 | 落点的常驻指令区块：`CLAUDE.md` / `AGENTS.md` / `SOUL.md` 里的标记块，或 Codex 人格文件的 `developer_instructions` |
| **按需** `on_demand`（带 `when`） | 常驻部分只有一行索引（名字 + 什么时候查），正文用到才读 | 有原生技能的 agent：生成一个技能，`SKILL.md` 的 `description` 就是 `when`。没有原生技能的：在常驻区块写一行索引，加上正文文件路径 |
| **手动** `manual` | 不进上下文 | 在 App 或 CLI 里复制使用；以后能映射到原生命令时再安装 |

- **同一篇在不同组合里可以用不同方式。** 例如发布规范在「工作」里按需查，在「发布检查」里常驻，不用复制。
- **`when` 的默认值。** 不写就用文字 frontmatter 里的 `description`，引用处写了就以引用处为准。
- **按需渲染成技能，my-hub 已经验证过。**
  - 本机 `~/.claude/skills/me-code-style/` 是一个普通目录，只有 `SKILL.md` 是软链，指向 `~/my-core/refs/code-style.md`。
  - 那篇文字自带 `name` / `description` frontmatter。
  - my-hub 靠这种做法，让工作人格的常驻部分省了 59%。

**组合规则（吸收 Codex 版）：**

1. **每个落点的组合是固定的三层**：共用组合，加最多一份人格组合，再加可选的项目补充。**组合不能引用组合**，两份组合想共享一篇，就各自引用同一个 ID。
2. **生成顺序**：共用 → 人格 → 项目，组内按清单顺序。常驻文字就按这个顺序拼接。
3. **完整引用相同才去重。**
   - 同一个引用出现多次时，先比较完整引用：装载方式、`when`、技能内容、连接参数、密钥引用。
   - 完全相同才去重，保留第一次。
   - 只要有一处不同，就按冲突处理，不默默吞掉后面那次。
4. **冲突必须人来选，下面几种情况都算冲突：**
   - 同一篇在两层用了不同的装载方式，或者 `when` 不同；
   - 同名技能内容不同；
   - 同名 MCP 指向不同的服务；
   - 两个 MCP 连接指向同一个服务地址，但用了不同的密钥引用，也就是同一服务的不同账号。

   有冲突的落点不写入，其余落点照常。
5. **依赖排在使用者前面。** 依赖是技能在 `skills.d/<id>.toml` 里声明的 `requires`。依赖出现循环、缺失或正在删除时，受影响的落点不写入。
6. **项目补充只生成增量。** 它不能被偷偷提升成全局。
7. **从空库开始，默认只有一份共用组合。** 没有人格需求的人，不用配置人格。
8. **ID 规则。** ID 是稳定的短英文名，文件名就是 ID。显示名（`title`）可以随便改。改 ID 是一个显式操作，会把全库的引用一起改掉。

### 3.3 0.7 的九类怎么收敛

| 0.7 的类型 | v2 去向 | 迁移时怎么处理（见第 10 节） |
|---|---|---|
| 身份 identity | → **人格组合** + 一篇常驻文字 | 角色正文变成一篇文字，排在这份组合常驻段的第一位 |
| 预设 preset | → **一份组合** | 把旧的身份关系展开成有序引用，复用条目，不复制正文 |
| 提示词 prompt | → **文字** | 按原用途引用成常驻或手动 |
| References | → **文字**，按需引用 | 带上「什么时候查」；带资源目录的变成技能 |
| 工作区 workspace | → **删除** | 里面的指令可以另存成一份项目补充组合；源码查找、克隆、虚拟目录都退出 |
| Skill / capability | → **技能** | 保留资源、执行位、来源、许可；第三方改成来源加快照（6.9）；旧的纯文本 capability 按文字处理 |
| MCP | → **MCP 连接** | 本机程序路径改成变量，认证值走密钥 |
| 任务 task | → **移出核心** | 不迁移，`~/.task` 用附属仓挂接，见第 9 节 |
| 会话 session | → **删除** | 不迁移 |
| （设备 device，已退役） | → **设备**，含义变了 | 只表示加密收件人；布局另起，和设备分开 |

### 3.4 三条判据（沿用 my-hub，按引用模型调整）

1. **常驻、按需还是手动**，问的是这一次引用：
   - agent 不知道这条会做错事，事后也不会主动去查 → 常驻；
   - 知道去哪查就够 → 按需，写清 `when`；
   - 只在人想用时才用 → 手动。
2. **放哪份组合**：
   - 换个人格还成立 → 共用；
   - 不成立 → 对应的人格；
   - 只对某个项目成立 → 项目补充。
3. **进不进 Continuo**：
   - 你明确沉淀下来的（profile）→ 进；
   - agent 自动沉淀的（memory）→ 不进，想要就手动提升。

---

## 4. 从 my-hub / my-skills / ~/.task 吸收的教训

| 教训 | 出处（已核实） | v2 怎么用 |
|---|---|---|
| 标记区块，标记外原样保留 | my-hub `<!-- my-hub:identity:start/end -->`、my-skills `<!-- my-skills:rules:start/end -->` | 用 `<!-- continuo:start -->` / `<!-- continuo:end -->`；能识别并接管前两家的旧块 |
| 共享根先取并集再落盘 | my-hub README：按目标逐个同步，后跑的人格会删掉先跑的人格的专属参考（真实 bug） | 核心先算「物理目录 → 所有读它的落点」，求并集后写一次（6.4） |
| Codex 的 `~/.codex/AGENTS.md` 是真全局 | my-hub 实测：人格写进去后，`codex -p personal` 自称工作人格 | Codex 共用组合写 AGENTS.md，人格组合写 profile 文件的 `developer_instructions` |
| Hermes 写 `SOUL.md`，不写 `memories/USER.md` | my-skills 的 `link_rules.py` 把规则写进 USER.md，被自动记忆冲掉 | Hermes 适配器禁止写 memories |
| 只清理自己的生成物 | my-hub 的 `.my-hub-generated` / `.my-hub-refs` 标记 | 每个落点都有所有权清单，只动清单里的东西 |
| 多跳软链断了，目录看着还在，`SKILL.md` 已读不到 | my-hub doctor：`rglob` 不跟随软链，第一版误报「零断链」 | 逐跳跟随到真实的 `SKILL.md` 再判断可读 |
| 两种链接方式并存 | 本机 `~/.claude/skills/me-devices` 整个目录是软链（指向 `~/my-core/refs/devices`）；`me-code-style` 目录是实体，只有 `SKILL.md` 软链到单篇 `refs/code-style.md` | 导入时两种都识别：单篇 → 按需文字；整包 → 技能 |
| 仓库积压没人盯 | my-hub doctor：`~/.task` 积压 216 个提交一个月 | 同步页和 `status` 显示真源仓库和附属仓的未推送数、最早积压时间、上次成功 fetch |
| 幂等：第一次写入后输出就要稳定 | my-hub 测试抓出重跑报假 `updated` 的缺陷 | 重复应用零写入是每个适配器契约测试的必测项 |
| merge driver 写死绝对路径 | `~/.task/.git/config` 的 merge driver 写的是绝对路径 `/Users/<名>/my-skills/.skills/task-manager/...`，换机器就断 | Continuo 自己的驱动用 PATH 上的命令名注册；附属仓的驱动在布局里只写 ID，由本机映射到受信任的程序（7.3） |
| 工具自己不能成为负担 | my-hub PRODUCT：零依赖、不强制常驻服务 | 一个 CLI 二进制 + App；不内置守护进程，提供可选的 launchd 模板，装不装由用户定 |
| 任务界面不另开写入路径 | my-hub PRODUCT：任务由 agent 写，界面再写一份，Markdown 就不是唯一真源 | 附属仓只读挂接 |

---

## 5. 真源文件布局

### 5.1 仓库目录树（示例）

```text
continuo-home/                         ← 私有 Git 仓库（同步真源）
├── continuo.toml                      格式版本、库 ID、哪份组合是共用组合
├── notes/                             文字（纯 Markdown，frontmatter 可选）
│   ├── identity.md
│   ├── guardrails.md
│   ├── routing.md
│   ├── soul-work.md
│   ├── soul-personal.md
│   ├── code-style.md                  原 ~/my-core/refs/code-style.md
│   ├── deliverable.md
│   ├── toolchain.md
│   ├── work-domain.md                 工作业务知识，默认明文（整文件加密时变成 work-domain.md.age）
│   └── personal-projects.md
├── skills/                            技能包，原样保存；仓库内不允许出现符号链接
│   ├── me-devices/{SKILL.md, references/…}
│   ├── me-agents/{SKILL.md, references/…}
│   ├── git-workflow/ …
│   └── task-manager/ …
├── skills.d/<id>.toml                 （可选）每个技能的变体目录、依赖、排除范围
├── vendor/                            按技能分开保存来源锁和快照（6.9）
│   └── <id>/
│       ├── lock.toml                  每个第三方技能一份来源锁，按变体记录
│       └── <variant>/                 对应变体的快照
├── mcp/                               一个连接一个文件
│   ├── tianshu-online.toml
│   └── gigaops.toml
├── sets/                              组合
│   ├── common.toml                    共用
│   ├── work.toml                      人格：工作
│   ├── personal.toml                  人格：个人
│   └── chatmail.toml                  项目补充（示例）
├── layouts/                           命名布局，可以多组
│   ├── mini-daily.toml
│   ├── air-light.toml
│   └── claude-only.toml
├── secrets/
│   ├── recipients.toml                收件人名单：设备公钥 + 恢复公钥，带名单代数 generation
│   ├── manifest.toml                  全部业务密文的清单：路径、加密时的名单代数、摘要（不含 recovery-key.age）
│   ├── recovery-key.age               恢复私钥，只用恢复口令加密（口令是这个文件唯一的收件人）
│   ├── pending/                       配对请求（公钥 + 一次性请求号）
│   ├── tianshu-online-token.age
│   └── gigaops-token.age
├── deleted/                           删除标记：notes/obsolete.toml 之类，记 ID 和删除前的版本
├── adapters/                          （可选）随仓携带的声明式适配器副本；每台设备自己确认安装才生效
├── .gitattributes                     格式 v1 固定模板，技能、快照、密文和分片保留原字节
└── README.md                          自动生成：组合 → 落点 一览
```

本机目录，不进仓库：

```text
~/continuo-home/            仓库的「活跃工作树」：用分离的 HEAD 检出指定提交，技能软链指向这里；校验通过、按分级放行后才前进（6.7、7.6）
~/.config/continuo/
├── local.toml              纯本机配置：见 5.2
├── staging/                隔离区：提交前检查、拉取合并、校验、预览都在这里做（独立 worktree 或临时索引）
├── state/                  要保留的本机状态（见 5.3）：所有权记录、备份、写前日志、可信远端提交、
│                           已确认的收件人、密钥放行记录（只存指纹）、本机密钥草稿（用设备钥匙加密）、
│                           生效清单、自动应用记录、冻结清单（7.6）、接管备份 takeover/（8.2）
├── out/                    生成物：按需文字渲染成的技能、复制模式的技能、加密技能包的展开副本（目录权限 700）、
│                           冻结副本 out/held/<资源>/<摘要>/ 和执行入口用的已批准固定副本（7.6）、Antigravity 插件暂存
├── cache/vendor/           从来源拉第三方技能新版本时的下载缓存（快照本身在仓库里）
└── adapters/               本机安装的适配器插件
设备私钥：macOS Keychain（退路：~/.config/continuo/keys/device.key，权限 600）
```

> **为什么不用 `~/.continuo`**：
> - 0.7 的默认数据目录就是 `~/.continuo`（`lib.rs::default_data_dir`），也能用环境变量 `CONTINUO_DATA_DIR` 改到别处。
> - Air 上的真实数据到底在哪里，**未核实**：任务说明写的是 `~/.continuo`；`docs/delivery.md` 则记录 Air 开发版 App 通过 `CONTINUO_DATA_DIR` 用了另一个数据目录。
> - v2 用新目录和新环境变量，例如 `CONTINUO_CONFIG_DIR`、`CONTINUO_REPO`。**v2 不读 `CONTINUO_DATA_DIR`，也绝不打开或写入 0.7 的任何数据目录。** 迁移时由用户指定快照路径（第 10 节）。

### 5.2 文件格式示例

**`continuo.toml`**

```toml
format  = 1
repo_id = "<随机 UUID>"     # 拉取校验和配对码都用它：防止把别的仓库当成这个库
common  = "common"          # 哪份组合是共用组合
```

**文字** `notes/guardrails.md`：就是 Markdown，frontmatter 可选。

```markdown
---
title: 行为红线
description: 不知道就会做错事、事后也不会去查的规矩   # 被按需引用且没写 when 时，用它当 when
# paths: ["**/*.go"]   # 可选：仅按需引用时生效；不支持的按 6.5 降级
---
# 行为红线
……
```

**组合** `sets/*.toml` 可手写紧凑数组。生成、合并和字段约束见[仓库格式 v1](../format-v1.md)，生成器每项一行，末项留逗号。加密文字按需引用时必填 `when`。

```toml
# sets/common.toml —— 每个落点都带
title     = "共用"
always    = ["identity", "guardrails", "routing"]
on_demand = [
  { note = "code-style",  when = "动代码前" },
  { note = "deliverable", when = "写汇报、画时序图、交付脚本时" },
  { note = "toolchain" },                    # 不写 when 就用这篇的 description
]
skills = ["me-devices", "me-agents", "git-workflow", "task-manager"]
mcp    = []

# sets/work.toml —— 人格：工作
title     = "工作"
always    = ["soul-work"]
on_demand = [{ note = "work-domain", when = "碰聊天/邮件/敏感词/客服系统时" }]
manual    = ["weekly-report-template"]
mcp       = ["tianshu-online", "gigaops"]

[only.mcp]                    # 可选：某一条只给列出的 agent（白名单，新接入的 agent 默认拿不到）
gigaops   = ["claude-code"]

# sets/personal.toml —— 人格：个人
title     = "个人"
always    = ["soul-personal"]
on_demand = [{ note = "personal-projects", when = "推进个人项目时" }]
```

导入新技能时，向导会问「放进哪份组合」，并自动写进清单。所以不需要 `include = ["*"]` 这类通配，每份组合引用了什么都能直接读出来。

**MCP 连接** `mcp/tianshu-online.toml`：

```toml
description = "天枢控制面"
transport   = "http"
url         = "https://<host>/mcp"

[headers]
Authorization = "Bearer ${secret:tianshu-online-token}"   # 值在 secrets/ 里，加密

[targets]
exclude = ["cursor"]          # 可选：不装给某些 agent

[x.codex]                     # 清单里声明为可移植的专属字段：原样回写给那一家，别家忽略
startup_timeout_sec = 30
```

stdio 连接用 `command`、`args`、`env`、`cwd`：

- `args` 是逐项的字面量或引用，**绝不拼成 shell 字符串**。
- 路径类的值用变量，例如 `cwd = "${var:code_root}/tools"`。
- HTTP 地址里不许内嵌用户名、密码或 token。
- 原生配置里没在清单声明为可移植的字段，不导入，原样留在原生文件里（6.6）。

**布局** `layouts/mini-daily.toml`：

```toml
title       = "Mini 日常"
description = "Claude / Codex / Hermes × 工作、个人"

[vars]                               # 默认值；本机可在 local.toml 覆盖
code_root = "~/Desktop/CodeHouse"

[skills]
install   = "symlink"                # 默认：软链指回仓库的活跃工作树
per_agent = { }                      # 例：{ hermes = "copy" } 按 agent 改成生成副本

[[targets]]
id    = "claude-work"                # 稳定 ID：本机覆盖、状态显示、日志都用它
agent = "claude-code"
home  = "~/.claude"
set   = "work"

[[targets]]
id    = "claude-personal"
agent = "claude-code"
home  = "~/.claude-personal"         # CLAUDE_CONFIG_DIR 实例
set   = "personal"

[[targets]]
id    = "codex"
agent = "codex"
home  = "~/.codex"
native_profiles = { work = "work", personal = "personal" }   # codex -p work / -p personal
# 展开成 3 个落点：codex（共用，写 AGENTS.md）、codex/work、codex/personal（各写自己的 developer_instructions）

[[targets]]
id    = "hermes-work"
agent = "hermes"
home  = "~/.hermes"
set   = "work"

[[targets]]
id             = "hermes-personal"
agent          = "hermes"
home           = "~/.hermes"
native_profile = "mambo"
set            = "personal"
# install = "copy"                   # 按落点改成生成副本

[[linked_skills]]                    # 本机链接、内容不进仓库（来自业务项目仓）
path = "${var:code_root}/Code/chatmail-meta-doc/.claude/skills/aliyunlog-sls-search"

[[companions]]                       # 附属仓：恢复时一起克隆（M2）
id            = "tasks"
path          = "~/.task"
remote        = "git@github.com:<you>/my-tasks.git"
merge_drivers = ["taskmd"]           # 只写驱动 ID；实际程序由本机映射（见 local.toml）。布局不能携带命令
```

这 5 条绑定展开成 7 个指令落点：

- `claude-work`、`claude-personal`；
- `codex`（共用部分，写 `AGENTS.md`）、`codex/work`、`codex/personal`（各写自己的 `developer_instructions`）；
- `hermes-work`、`hermes-personal`。

`layouts/claude-only.toml` 可以短到只有一个落点：

```toml
title = "只要 Claude"
[[targets]]
id    = "claude-work"
agent = "claude-code"
home  = "~/.claude"
set   = "work"
```

**本机文件** `~/.config/continuo/local.toml`，永远不进仓库：

```toml
# 顶层键必须写在第一个 [表] 之前，否则 TOML 会把它们归进上一个表
repo       = "~/continuo-home"
device     = "air"
layout     = "air-light"                       # 这台机器当前照哪组布局
key        = "keychain:continuo-device"        # 私钥位置
disabled   = ["hermes-personal"]               # 临时停用的落点（按落点 ID）
auto_apply = "text"                            # text（默认：纯文字自动应用）| off（全部只提示）；没有「全部自动」（7.6）

[vars]
code_root = "~/Code"                           # 覆盖布局里的默认值

[set_override]                                 # 本机临时给某个落点换人格
"claude-personal" = "work"

[skills]
per_target = { "codex" = "copy" }              # 本机覆盖技能装法（按落点 ID）

[merge_drivers]                                # 驱动 ID → 本机受信任的固定程序；首次注册要本机确认
taskmd = { command = ["python3", "${skill_dir:task-manager}/scripts/task_merge.py", "%O", "%A", "%B", "%L", "%P"], sha256 = "…" }
# 程序来自同步的技能时，记下脚本哈希；${skill_dir:} 解析到本机已批准版本的固定副本，每次使用前再核对哈希（7.6）

[[projects]]                                   # 本机项目补充（M3）。这里可以写绝对路径，因为不进仓库
path = "~/Desktop/CodeHouse/Code/chatmail"
set  = "chatmail"

[trusted_adapters]                             # 本机确认过的插件和哈希
opencode = "sha256:…"
```

### 5.3 本机差异怎么表达，又不污染同步

分三层：

1. **仓库里的 `layouts/*.toml`**：命名布局，可以有多组。
   - **里面写什么**：启用哪些 agent，每个落点的稳定 ID 和人格组合，技能装法，本机变量的默认值，附属仓（只写驱动 ID）。
   - **不放什么**：密钥、绝对路径、可执行命令。路径一律写成 `~` 相对路径或 `${var:…}`，提交前由扫描器把关。
   - **布局不绑定设备。** 新电脑可以任选一组照着恢复，再按本机情况补差异。补完的差异可以「另存为新布局」推回仓库（M2），例如在 Air 上从 `mini-daily` 改出 `air-light`。
   - **不怕冲突。** 布局很少改；两台机器用同一组布局时，冲突也只是普通的文本合并。
2. **本机的 `local.toml`**：纯本机的东西都放这里，永远不进仓库。
   - 仓库位置、私钥位置、当前选的布局；
   - 变量覆盖、临时停用、本机临时换人格、技能装法覆盖；
   - merge driver 的本机映射；
   - 本机项目补充、自动应用设置（`text` / `off`）、信任过的插件。
3. **本机的 `state/`**：分两类，不能一律当缓存。
   - **可以重建的**：搜索索引、`out/` 里的生成物、`cache/`。丢了重新生成就行。
   - **不能当缓存的**：
     - 备份和写前日志：丢了就没法回滚或中断恢复。
     - 可信远端提交：丢了要重新核对远端，不能自动信任当前远端。
     - 已确认的收件人和密钥放行记录：丢了全部回到「待确认」。
     - 本机密钥草稿：丢了要重新填。
     - 所有权记录：丢了要用户重新认领，**不凭同名或相同字节就覆盖**。
     - 生效清单、自动应用记录、冻结清单、本机钉住的条目：丢了就没法一键撤回，冻结中的技能要重新确认，本机实际生效的内容要重新核对。
     - 接管备份：丢了就没法一键退回接管前。

**落点 ID 和布局切换**（吸收 Codex 审查）：

- **每条绑定有稳定的 `id`。** 带 `native_profiles` 的绑定，展开成「`<id>`（共用部分）+ `<id>/<profile>`」。本机覆盖（停用、换人格、装法）都按落点 ID 写；ID 在当前布局里找不到时提示，不默默失效。
- **所有权按「实际路径 + 区块标记或结构键」记录，不按落点 ID。** 两个落点写同一个文件的不同区块，各管各的。
- **切换布局或本机换人格时，先出预览：** 新增、保留、移除各是什么。共享资源要等最后一个使用者退出才清理。
- **当前布局在仓库里被删除或改名时，暂停应用**，提示重新选择，不自动套用别的布局。

内容里的机器差异一律用变量表达：`${home}`、`${var:名}`、`${secret:名}`、`${env:名}`、`${skill_dir:名}`。某个落点缺变量时，标「待设置」，不写入。

### 5.4 什么不能进仓库，什么可以加密进

**不允许进仓库**。每次提交前和推送前，扫描器都会拦截（7.2）：

- `/Users/<名>/`、`/home/<名>/` 这类绝对路径。导入时会自动改写成 `~` 或变量。
- 明文密钥，包括私钥特征、`AGE-SECRET-KEY-`、URL 里内嵌的认证。
- 会话、缓存、auth 文件、SQLite。
- 仓库内的符号链接、子模块。
- 没审过的二进制附件。

**工作业务知识**（12-21 拍板第 5 条）：

- **默认明文进个人私有仓。** 拍板第 2 条要的就是明文：能 diff，能合并。
- **整文件加密开关，只作例外。**
  - 命令是 `continuo encrypt notes/work-domain.md`，加密后文件变成 `notes/work-domain.md.age`。技能整包加密后是 `skills/<id>.tar.age`。
  - 收件人和 `secrets/` 一样，并登记进 `secrets/manifest.toml`。加入设备、恢复、撤销时，和密钥一起重新加密（7.4）。
  - **代价**：不能 diff，不能自动合并（冲突只能二选一），GitHub 上也看不了。
  - **加密技能包不能软链。** 它在本机展开到 `out/` 下权限 700 的目录，再装给 agent；不能软链回密文。
  - **钥匙和恢复口令全丢时，加密的文字和技能包也一起丢失。** 明文部分不受影响。
  - **已经提交过的明文，再打开加密，历史里的明文还在。** 要彻底清除只能重写历史，而这和「永不 force push」冲突。所以这个开关要在第一次提交前打开，界面要提示。
- **私有仓不等于什么都看不见。** 仓库的所有读者（包括托管方）仍能看见：文件名、目录结构、引用关系、提交历史、加密项的数量。

---

## 6. 适配器

### 6.1 职责划分：适配器只翻译，核心负责写

0.7 的适配器既生成内容又自己写文件，每个领域还各有一套 preview/apply/rollback。v2 改成两部分分工：

- **适配器是纯函数。**
  - import：读到的原生内容 → 规范模型。render：规范模型 → 写入意图。
  - 不写盘，不联网，拿不到密钥明文。
  - 宿主先按清单筛出允许的字段，把敏感值换成占位符或临时句柄，再把输入交给适配器。导入阶段也一样。
- **核心负责所有实际操作。**
  - 读文件（有大小上限）、把 diff 渲染给人看、备份、先落写前 journal 再原子写入；
  - 回滚、三方比较查漂移、提交 Git。

这样只有一套写入器要做对、要审计，第三方适配器也没法乱写。

### 6.2 接口

```rust
trait Adapter {
    fn manifest(&self) -> &Manifest;                          // id、接口版本、支持的版本范围、能力声明
    fn detect(&self, host: &HostEnv) -> Vec<Instance>;        // 在允许的根里找实例、原生 profile、版本
    fn capabilities(&self, inst: &Instance) -> Caps;          // 按「作用域 × 资源 × 读/写/反向还原」给能力
    fn import(&self, inst: &Instance, fs: &ReadOnlyView) -> ImportSet;   // 原生 → 规范（带来源位置、是否受管、疑似密钥、不能翻译的字段）
    fn render(&self, inst: &Instance, view: &ResolvedTarget) -> Plan;    // 三层组合解析后的结果 → 写入意图 + 降级报告
    fn read_owned(&self, inst: &Instance, fs: &ReadOnlyView, receipt: &Receipt) -> OwnedState; // 读回自己管的区域
}
```

`Plan` 里包含四样东西：

- **`ops`**：写入意图列表，类型有 `WholeFile`、`Dir`、`Symlink`、`MarkedBlock{start,end}`、`StructKey{format: json|toml|yaml, pointer}`、`PluginBundle`。
- **`degradations`**：每一项是「原生 / 模拟 / 跳过 / 阻断」之一，附原因。
- **`budget`**：常驻正文字符数、索引字符数、估算 token，延续 my-hub 的预算表。
- **`manual_steps`**：要用户手动做的事，例如「Cursor User Rules 需要手动粘贴」「需要在 agent 里重新加载」。

核心在适配器之上提供这些动作：

| 动作 | 做什么 |
|---|---|
| `import` | 宿主按清单筛出允许的字段、把敏感值换成句柄 → 调适配器的 import → 去重 → 预览（值默认隐藏，逐项选密钥怎么处理）→ 确认后写仓库并提交。**原生文件零写入** |
| `plan` | render → 按文件合并 → diff 预览，附影响面（哪些落点、哪些人格） |
| `apply` | 锁住这一批共享文件 → 重新校验来源、插件、布局和文件摘要 → 备份，**并先把写前日志落盘**（每个文件写入前后的内容）→ 逐文件「同目录临时文件 → fsync → rename → 回读」→ 记 Receipt（所有权记录 + 哈希）→ 清掉日志。沿用 `native.rs` 现有的「先写日志、再写文件」顺序。**重复应用零写入** |
| `rollback` | 按 Receipt 和备份恢复。当前字节和上次写入后不一致（被外部改过）时，保留现场并拒绝覆盖，除非用户明确强制。**中断恢复**：只在当前字节等于日志里已知的「写前」或「写后」状态时才动，遇到第三方改动就保留现场。多文件靠日志补偿，不承诺跨文件瞬时原子 |
| `drift` / `reclaim` | 三方比较（6.6），给出「收回仓库 / 恢复仓库版 / 解除管理」 |
| `takeover` | 从 my-hub / my-skills 手里原位接管区块和链接。M1 三家一起接：全部落点一次备份和预览、一次确认、作为一个事务写入，任一家失败整体回到接管前（8.2）。交接期间，每个落点同一时间只有一个写入者 |

### 6.3 插件机制：声明式为主，内置变换补位，子进程兜底

**第一层：声明式清单**（`<id>.toml`）。

大多数 agent 的形状都差不多：一个指令文件，一个或几个 skills 目录，一个 JSON/TOML/YAML 里的 MCP 表。写个清单就能接入，不用重新编译。

```toml
# codex.toml（内置，示意）
id     = "codex"
name   = "Codex"
api    = 1
detect = { binary = "codex", version = ["codex", "--version"], home_env = "CODEX_HOME", home = "~/.codex" }

[instructions]
file      = "{home}/AGENTS.md"
transform = "marked_block"                 # <!-- continuo:start --> … <!-- continuo:end -->
scope     = "shared"                       # 所有 profile 都读：只放共用组合

[persona]
file      = "{home}/{native_profile}.config.toml"
transform = "toml_string_key"
key       = "developer_instructions"       # 人格组合的常驻 + 人格专属按需索引

[skills]
writes = ["~/.agents/skills"]
reads  = ["~/.agents/skills", "{home}/skills"]
ignore = [".system"]                       # Codex 自带技能，不碰

[mcp]
file         = "{home}/config.toml"
transform    = "toml_table_merge"          # toml_edit，保留注释和无关字段
table        = "mcp_servers"
stdio        = { command = "command", args = "args", env = "env", cwd = "cwd" }
http         = { url = "url", bearer_env = "bearer_token_env_var", headers_env = "env_http_headers" }
secret_style = "env_ref"                   # 优先写原生环境变量引用；不支持时才写明文

[[variants]]                               # 版本差异在这里分支（版本号仅示意）
version = "<0.150"
skills.writes = ["{home}/skills"]
```

**第二层：内置变换函数库**。用 Rust 写，清单按名字引用：

- `marked_block`、`import_lines`（Claude 的 `@import` 模式）、`inline_concat`
- `toml_string_key`、`toml_table_merge`、`json_pointer_merge`（含 JSONC 保注释）、`yaml_block_merge`
- `mdc_rule`（Cursor 的 .mdc frontmatter）、`plugin_bundle`（Antigravity 的插件目录）
- `skill_symlink`、`skill_copy`、`skill_copy_fix_frontmatter`（目录名必须等于 name 的 agent 用）、`note_as_skill`（按需文字 → 技能）
- `env_ref_syntax`：`${X}`、`{env:X}`、`${env:X}`、`env_vars=[…]` 这几种写法互转

**第三层：子进程适配器**，作为逃生口。

- 可执行文件叫 `continuo-adapter-<id>`，stdin/stdout 走 JSON-RPC，方法有 `describe / detect / import / render`。
- 它要读的文件由核心代读，并限定在清单声明的路径里。
- 它返回的仍然是写入意图，由核心执行。
- 密钥一律替换成不透明的占位符。

**WASM 先不做。** 受限 WASM 转换器（不给文件、网络、环境变量、进程访问）更安全，但要引入 wasmtime 这种重依赖，放进「以后」。

**信任和边界**（吸收 Codex 版）：

- **数据仓不能安装、升级或运行插件。**
  - 仓库 `adapters/` 里只是「携带副本」，换机时方便取用。
  - 新机器上，App 会提示「仓库里带了 opencode 适配器，要安装吗」，确认后按哈希记进 `local.toml`。
  - 仓库里的副本后来变了，本机不自动跟，会提示重新确认。子进程适配器同样如此。
- **插件不能要求「读整个 home」。** 清单里的路径只能是检测到的配置根下、声明过的相对路径。写入时，拒绝沿未知软链跳出。
- **配置文件混着账号或运行状态时，只交出允许的部分。**
  - 例子：`~/.claude.json` 有 40 多个键，含 `oauthAccount`、`projects`。
  - 核心只把允许的子树交给转换函数，例如 `/mcpServers`。未知内容由核心原地保留。
  - 交出去之前，子树里的敏感值（header、env、URL 里的凭据）先换成句柄。这一步在调用插件之前完成，导入阶段也一样。
  - 没法安全切分的，只读。
- **子进程插件是完全信任。**
  - 按哈希信任，只保证跑的是你确认过的那个程序，不限制它的系统权限。
  - 安装时要写明这一点，并要本机确认。
  - 第一方适配器全部用声明式清单，不用子进程。
- **插件冲突、缺失，或 agent 的版本不在支持的范围里时**，保留已有的布局和原生文件，暂停相关写入。知识本身不受影响。

**适配器放在哪：**

| 位置 | 用途 |
|---|---|
| 内置 | 第一方维护：M1 三家，M3 再加三家 |
| `~/.config/continuo/adapters/` | 本机装的，按哈希信任 |
| 仓库 `adapters/` | 随仓携带的副本；每台设备确认安装后才生效 |

**版本漂移。** 清单里用 `[[variants]]` 按版本区分。

- 例如 OpenCode 新版文档把 MCP 放在 `mcp.servers.<名>`，本机配置还是旧结构 `mcp.<名>`。
- **写哪些版本**（2026-12-25 改）：试过的最低版本以上、下一个大版本以下，都照常写。M1 三家是 Claude Code `>=1.0, <3.0`、Codex `>=0.177.4, <1.0`、Hermes `>=0.22.5, <1.0`。
- 低于最低版本、跨了大版本、认不出版本（包括预发布）的，进入**只读模式**：可以导入，不写入。
- 比实际试过的版本新时照常写，只在「本机应用」里说一句。不弹框，不用确认，不算等人处理。
- 原来是只写试过的那几个版本，Codex 只有 0.177.4 一个：各家的位置和格式变得快，Codex 就换过技能目录（见第 13 节），怕在没试过的版本上写错地方。
- 改掉的原因：Codex 几乎每周升一个小版本，一升级就停写，要等 Continuo 发新版才能恢复，日常没法用，比偶尔写错位置更糟。
- 放宽以后靠这些兜底：写之前配置文件要读得懂，读不懂就停；写完回读核对；写错了可以退回。
- 拦不住的一种：文件写对了，但新版本不再读这个位置。Codex 在 1.0 以前就这样变过，一次是技能目录，一次是 profile 的文件。所以「本机应用」那句话里直接写明：没有读到时，请先更新 Continuo。

**契约测试。** 每个清单都附带两组样例：原生样本 → 期望的规范模型，规范模型 → 期望的原生文件。每个插件都必须测过下面这些项：

- 导入再生成（往返）；
- 未知字段不变；
- 重复应用零写入；
- 手改阻断；
- 回滚；
- 写到一半中断；
- 缺能力时的降级；
- 越界路径被拒绝。

### 6.4 共享资源：按物理资源统一规划

有些目录和文件会被多个落点同时读到：

- `~/.agents/skills`：Codex 读（本机实测），OpenCode 也读（官方文档）。
- `~/.claude/skills`：Claude Code 读，OpenCode 也读（官方文档）。
- `~/.claude-personal/skills` 在本机是指向 `~/.claude/skills` 的软链，两个 Claude 实例实际共用一个目录。
- Codex 的 `~/.codex/config.toml` 对所有 profile 生效。写进去的 MCP，每个人格都能用；profile 文件里能不能单独放 MCP，**未核实**。

**做法**（吸收 Codex 审查）：

1. **按物理资源归并。** 核心把所有落点的计划归到「物理资源」上：真实路径（软链解析后）+ 文件内位置（区块标记或结构键）。
   - 软链只认一种：技能目录本身是本人的链接，一步直达同一家 agent 另一个配置根的技能目录，那边是本人的真目录、别人不能写。读写都走真实路径；链接指向哪里、是哪个目录，都算进预览和确认。之后链接变了，这个落点暂停，不跟过去，也不删原来那边的内容。
2. **同一个物理资源上，各落点的要求必须兼容。**
   - 共用且内容一致的，合并，只写一次。
   - 装法冲突时阻断。例如同一个技能目录，一个落点要软链、另一个要副本，必须先让用户统一装法。
   - 同名不同内容的，算冲突，让用户选。
3. **扩大可见范围，要明确确认。** 人格专属的东西（技能、按需文字、MCP）落到别的人格也会读到的资源上时，预览里标「可见范围会扩大到：个人人格」。默认是「不写，等确认」。用户可以选：
   - 接受扩大；
   - 分根：给该人格单独的技能根或配置，前提是 agent 支持；
   - 跳过这一项。
4. **人格专属的按需文字，默认写成该人格自己常驻区块里的一行索引**，正文放 `out/`，不进共享技能根。这只能让别的人格不被提示到它，不是访问控制：任何能读文件的 agent，仍然读得到 `out/` 里的正文。
5. **删除条目有前提**：已经没有任何启用的落点需要它，并且能证明它归 Continuo 所有。
6. **不重复写。** 已经被共享目录覆盖的 agent（比如 OpenCode），不再往自己的目录写重复内容。
7. **列出已知读者。** 共享资源还可能被没启用的 agent 读取，预览里会列出来。

**做不到的事，不写成承诺**：

- 共享技能根里的技能，别的人格可能发现并调用。
- 全局 MCP 配置里的连接，所有 profile 都能用。
- 人格不是权限边界（7.5）。

### 6.5 能力不对等时怎么降级

降级按阶梯走：能原生就原生，不能就模拟，再不行就跳过并告诉用户；危险的直接阻断。预览里每一项都标 ✔ 原生 / ≈ 模拟 / ✗ 跳过 / ⛔ 阻断。

| 概念 | ✔ 原生 | ≈ 模拟 | ✗ 跳过 / ⛔ 阻断 |
|---|---|---|---|
| 常驻文字 | 用户级指令文件或规则目录 | 没有全局规则文件的（Cursor 的 User Rules 存在应用数据库里）：生成可粘贴文本并复制到剪贴板 | — |
| 按需文字 | 生成原生技能 | 常驻区块里写索引行 + 正文路径 | agent 读不了本地文件时跳过 |
| 手动文字 | 以后：原生命令或提示词模板 | App / CLI 复制 | — |
| 按路径触发的文字 | Claude rules `paths`、Antigravity / Cursor glob | **降成按需**：`when` 写成路径条件（「改 `**/*.go` 时」）。不擅自升成常驻 | — |
| 技能 | 原生 skills 目录 | 纯文档的技能包，经同意可以退成按需索引 | 含脚本的包不宣称能运行 |
| 人格隔离 | 原生 profile 或独立配置根 | 共享根取并集（6.4）；Codex 用覆盖式（共用写 AGENTS.md，人格写 profile） | 只能单人格的 agent：一个落点只能绑一份人格 |
| MCP http | 原生 http | 经 stdio 桥（`mcp-remote`），需要用户确认 | 两样都不行时跳过 |
| MCP 密钥 | 原生环境变量引用语法 | 本机明文写进原生配置（权限 600，和导入前一样） | ⛔ 永不写进项目仓 |
| 某家专属字段 | `x.<agent>` 原样回写 | 别家忽略 | — |
| 常驻超预算（如 Antigravity 规则总预算 2 万 token、单文件 24KB） | — | 警告，并建议把内容改成按需 | 超过单文件上限的不截断，直接报错 |

**用户可以明确排除某一项，然后重新出计划。** 但不允许暗中换作用域、自动授权或悄悄删字段。

### 6.6 双向：导入与回收

**导入时，每个找到的东西都会被归成四类之一：**

| 分类 | 含义 | 本机实例 |
|---|---|---|
| 受管 | Continuo 自己写的 | — |
| 外部 · 可导入 | 你自己的东西 | `~/.claude/CLAUDE.md` 里的规则、`~/.claude.json` 里的 MCP |
| 外部 · 别人管 | 其他工具管理的，只读，不导入 | Orca 写的 `~/.agents/skills/orca-*`、`npx skills` 的 `.skill-lock.json`、Hermes `.bundled_manifest` 里的内置技能、Cursor `skills-cursor/`（有 `.sync-manifest.json`）、Codex `skills/.system` |
| 不读 | 账号、会话、记忆、缓存 | `auth.json`、`sessions/`、`memories/`、`history.jsonl` 等 |

- **导入只读你勾选的范围。** 不执行命令、脚本或远程导入。
- **默认隐藏所有 MCP 参数和 HTTP 头的值。** 只显示键名和「疑似密钥」标记，需要按字段主动展开。
- **去重顺序**：先看软链指向的真实路径，再看内容哈希。同名不同内容时保留两份候选，**不靠名字合并**。所以四家 agent 里的同一个技能只会导入一次。
- **认得前辈工具的痕迹。** 包括：
  - my-hub 和 my-skills 的标记块、`.my-hub-refs`；
  - Claude 的 `@import` 行：会列出实际来源，用户选定可信目录后，才顺着读到 `~/my-core/core/*.md`；
  - Hermes `SOUL.md` 里的内联块：按内容和 Claude 那份对上，不会重复导入；内联副本和原文不一致时，保留两份候选。
- **按来源给推荐：**
  - 单篇 refs（`~/my-core/refs/*.md`，SKILL.md 软链方式）→ 按需文字；
  - 整包 refs 或自己 org 的技能仓（`~/my-skills/.skills/*`）→ 自有技能；
  - `.skills-vendor`（第三方）→ `vendor/<id>/lock.toml` 记来源 + `vendor/<id>/<variant>/` 存快照（6.9）。my-skills 的 `skills.external.json` 里已经有 repo、branch、按 agent 区分的 path，可以直接转换；
  - 业务项目仓 → 布局里的 `linked_skills`。
- **归组建议看证据，不看名字**（2026-12-23）：
  - 多家 agent 里内容相同的，建议共用；
  - 只在某个人格的配置里出现的，建议归那个人格；其中只在一家出现的技能和 MCP，另加 `only`，只给那一家；
  - 只在一家出现、又看不出人格的，建议放共用并加 `only`，只给那一家；
  - 共享位置（Codex 的 `AGENTS.md`、`~/.agents/skills`、`config.toml`）每个 profile 都读，不算哪个人格的。
  - 每条建议都带理由，只是预填，用户随时可改。**布局随归组一起生成**：Claude 和 Hermes 的落点写 `set`，Codex 写 `native_profiles`；已有布局只补缺的绑定，和已有绑定不同就停下来列出。
- **导入页按四栏分组**：「建议共用」「只在某个人格」「本机保留」「需处理」。

**回收（三方比较）。** base 是上次应用时写入的内容，current 是本机现在的内容，desired 是仓库现在渲染出来的内容。

| 情况 | 判定 | 处理 |
|---|---|---|
| current == base | 本机没动过 | 可以直接写入新的 desired |
| current ≠ base，desired == base | 你在 agent 里直接改了 | 「收回仓库」（显示 diff，确认后提交）/「恢复仓库版」/「解除管理」 |
| 两边都改了 | 冲突 | 并排对比，用户选或手改，禁止自动覆盖 |
| 受管目录里冒出新东西 | 例如 Hermes curator 自己生成的技能 | 「发现新技能，收进仓库？」 |

回收时守住这几条（吸收 Codex 版）：

- **还原不了唯一来源时，不自动回写。**
  - 一段常驻区块是由多篇文字拼起来的。如果拼接边界被删了，或者是多对一的翻译，就只能另存成候选，让用户选出要收回的段落。
  - 不会把整份文件覆盖回人格，更不会顺手改共用的 `AGENTS.md`。
- **收回前先列出其他受影响的落点。** 被收回的那篇可能是共用的。例如「收回后还会影响 Claude 工作根和 Hermes 工作 home」。用户也可以选择分出一份只在这份组合里用的副本。
- **原生侧删除了东西，不直接删库。** 只提示。
- **禁止自动循环。**
  - 原生侧（回收方向）的变化，默认只重新算预览。只有人确认后，原生差异才会变回知识。Git 侧的来件按 7.6 分级应用。
  - 回收后要用新源重新生成，并和原生内容对比。不能把包装标记、绝对路径、展开后的索引误当正文。
  - 原生结果相同，就不新建版本。
- **区块外的改动原样保留。**

**无损往返：**

- 清单里声明为可移植的专属字段，放进 `x.<agent>`，回写同一家时原样带上。
- 没声明的未知字段不导入、不进仓库，由核心在原生文件里原地保留。
  - 这样不会把不认识、可能含密钥或本机信息的字段带进仓库。
  - 同一台机器上，这些字段也不会丢。

**项目补充**（M3）只写本机、被 git 忽略的文件：

- Claude Code 写项目的 `CLAUDE.local.md`，Codex / Hermes 写项目的 `AGENTS.override.md`；
- 这些文件会加进该仓库的 `.git/info/exclude`。

写之前先检查两件事（吸收 Codex 审查）：

- **会不会遮蔽项目原有的指令。**
  - 按 Codex 审查引用的官方文档，同层的 `AGENTS.override.md` 优先于 `AGENTS.md`，建一个补充文件就可能让项目原来的指令失效（本次没有打开官方文档核实）。
  - 会遮蔽时跳过，并在预览里说明。
- **文件是不是已经被 Git 跟踪。** `.git/info/exclude` 保护不了已经被跟踪的文件；被跟踪就跳过。

铲屎官的 dev-prep 规则（`task_bind.py`）已经在用这对文件。各家 agent 是否都会加载它们、会不会遮蔽项目指令，都**未核实**，M3 前要实测。

### 6.7 技能怎么装进 agent：软链为主，可切换成副本

12-21 拍板第 3 条：**技能默认用软链指回仓库工作区**，按 agent 或按落点可以切换成生成副本。

| | 软链（默认） | 生成副本 |
|---|---|---|
| 怎么装 | agent 技能目录里的 `<id>` → `~/continuo-home/skills/<id>`（活跃工作树） | 核心把实体文件生成到 `~/.config/continuo/out/<落点>/skills/<id>/`，再按适配器要求放进 agent 目录或链接过去 |
| 在 agent 里改技能 | 改的是活跃工作树里的源文件，同步页列为「待审的源文件改动」 | 改的是副本，靠三方比较发现并收回 |
| 什么时候用 | 大多数情况，沿用 my-skills 跑了半年的做法 | 有五种情况：agent 不跟随软链（各家是否跟随**未核实**，M1 契约测试里实测）；需要改写 frontmatter（Antigravity 要求 `name` 等于目录名）；agent 会往技能目录里写（Hermes curator）；想让 agent 改不到仓库；加密技能包（必须展开成副本） |

**软链的保护：活跃工作树只在校验通过、并按 7.6 的分级放行后才前进**（吸收 Codex 审查，按第三轮决定调整）。

软链直接指向活跃工作树。如果直接在那里合并，脚本可能被立刻替换，技能可能被删除，agent 甚至可能读到冲突标记。等合并完再提示，已经晚了。所以：

1. **在隔离区做完所有准备。** 拉取、合并、校验、预览都在 `~/.config/continuo/staging/` 里做（独立 worktree 或临时索引），活跃工作树不动。
2. **通知和预览里单列技能的变化**：新增、删除、脚本变化（显示 diff）。
3. **按分级放行后才前进**（7.6）。
   - 合并结果里只有自动级的变化（纯文字），活跃工作树直接前进到合并结果（快进，或检出同一提交），事后通知、可一键撤回。
   - 有高风险效果时（7.6），先把相关技能**冻结**：旧版本取自生效清单，按物理资源存在 `out/held/` 下，agent 链接改指向它；MCP 命令、merge driver 这些读者也指向已批准的固定版本。全部隔开后，活跃工作树才前进；隔不开就不前进。你确认后，链接改回活跃工作树。
   - 本机把自动应用调成「关闭」时，所有变化都等确认，变了的技能全部先冻结。
4. **没审的本地改动不被覆盖。** 活跃工作树里有没审的本地改动（agent 经软链改的）时：
   - 来件碰到同一个文件，活跃工作树先不前进，按「先停下来问」处理；
   - 不重叠的，改动原样保留、照常前进，仍列为待审。
5. **冲突只在隔离区解决。** 活跃工作树里永远不出现冲突标记。

**回滚技能要恢复内容，不是恢复链接。**

- 软链模式下，回滚某个落点只能撤销链接本身。
- 技能正文的回退走 Git：把活跃工作树里的技能目录恢复到某个提交的内容，形成新提交。
- 界面要把这两件事分开说清楚。

**其他规则：**

- **切换粒度和优先级**（都按落点 ID）：本机 `local.toml` > 布局里的落点 `install` > 布局 `[skills].per_agent` > 布局 `[skills].install`。同一个物理目录上，装法必须一致（6.4）。
- **永远是生成物的**：按需文字渲染成的技能、加密技能包的展开副本、冻结中的技能副本，都在 `out/` 里。agent 目录里放的是指向它们的链接，或者副本本身。
- **第三方技能**的快照在仓库 `vendor/<名>/` 里，和自有技能一样装，默认软链（6.9）。
- **仓库里不允许有符号链接。** 技能包存实体文件，Git 保留可执行位。

### 6.8 六家 agent 对照表

本机版本：Claude Code 2.1.341、Codex 0.177.4、Hermes v0.22.5、OpenCode 1.14.31、cursor-agent 2026.12.15、Antigravity（agy）1.6.0。

| Agent | 常驻指令 | Skill | MCP 配置 | 人格 | 适配思路 |
|---|---|---|---|---|---|
| **Claude Code**（M1） | `~/.claude/CLAUDE.md`（支持 `@import`；本机由 my-hub / my-skills 写入）；用户级 `~/.claude/rules/*.md`（官方文档；本机目录存在，内容是指向 my-skills 的软链）。【本机核实】 | `~/.claude/skills/<名>/SKILL.md`，本机约 30 项，大多是软链，两种链接方式并存。【本机核实】 | `~/.claude.json` 顶层 `mcpServers`（JSON）。本机 2 个 http 连接，字段 `type/url/headers`。**同一文件还有 `oauthAccount`、缓存、`projects` 等 40 多个键**。`${VAR}` 会展开。【本机核实键名】 | `CLAUDE_CONFIG_DIR` 独立配置根。本机 `~/.claude-personal` 的 skills、rules 都软链回 `~/.claude`。【本机核实】 | 常驻内联写进各配置根 `CLAUDE.md` 的标记块（my-hub 实测 `@import` 不省 token）。MCP 只按 JSON 指针改 `/mcpServers`，整个文件绝不同步。两个实例的共享软链按共享根处理。独立配置根里 `.claude.json` 的位置：仓库 0.7 文档说在配置根内，本机 `~/.claude-personal` 没有这个文件，**未核实** |
| **Codex**（M1） | `~/.codex/AGENTS.md`，对所有 `-p` 都生效（my-hub 实测）；人格专属内容放在 `~/.codex/<人格>.config.toml` 的 `developer_instructions`（本机 work / personal 两个文件里只有这一个键）。官方文档还提到非空的 `AGENTS.override.md` 优先（**未核实**）。【本机核实】 | 官方用户级 `~/.agents/skills`（本机约 20 项，Orca 和 my-skills 都往里写）；旧目录 `~/.codex/skills`（本机还有 my-hub 生成的 `me-*`）；`skills/.system` 是内置的。【本机核实】 | `~/.codex/config.toml` 的 `[mcp_servers.<名>]`：本机字段 `command/args/env/cwd/enabled/startup_timeout_sec`；http 字段取自 0.7 文档和官方文档。**同一文件有 50 条 projects 信任、plugins、hooks**。【本机核实键名】 | 原生 `-p`，但 AGENTS.md 和 skills 是共享的 | 共用组合写进 AGENTS.md 标记块，人格组合整键接管 `developer_instructions`；技能写 `~/.agents/skills` 取并集。MCP 用 `toml_edit` 局部改（复用现有 `adapters/mcp.rs`）；写进 `config.toml` 的 MCP 对所有 profile 生效，人格专属的 MCP 要按 6.4 确认可见范围（profile 文件里能否单独放 MCP，**未核实**）。接管时清理旧 `~/.codex/skills/me-*`（带 `.my-hub-refs` 标记）。桌面版是否使用 CLI profile：**未核实** |
| **Hermes**（M1） | `~/.hermes/SOUL.md`；具名 profile 是 `~/.hermes/profiles/<名>/SOUL.md`（本机有 `mambo`、`player-engagement-bot`）。没有 include 机制，只能内联。**禁止写 `memories/USER.md`**。【本机核实】 | `~/.hermes/skills/`：本机有分类子目录、`.bundled_manifest` 内置清单、`.curator_*`（agent 自己生成和归档技能）、37 个软链（部分指向业务项目仓）。config.yaml 里有 `skills.external_dirs`。【本机核实】 | `config.yaml` 顶层 `mcp_servers.<名>`，本机字段 `url/headers/enabled`；stdio 字段 `command/args/env` 取自 0.7 文档；`${VAR}` 由 profile 的 `.env` 解析。文件有 70 多个顶层键。【本机核实键名】 | 原生 profile 目录，隔离最好 | SOUL.md 标记块内联；MCP 只改 `mcp_servers` 块（复用现有 YAML 块合并）。技能优先试 `skills.external_dirs` 指向 Continuo 的输出目录，一处配置代替 N 个软链（**加载优先级、curator 会不会往里写，未核实**），不行就回退成软链或副本。curator 自己生成的技能是「回收」的主要来源 |
| **OpenCode**（M3） | `~/.config/opencode/AGENTS.md`，本机里有 my-skills 规则块。【本机核实】 | 官方路径 `~/.config/opencode/skills/<名>/SKILL.md`，**同时也读 `~/.claude/skills` 和 `~/.agents/skills`**（官方文档）。本机自己的 skills 目录不存在。 | `~/.config/opencode/opencode.json`（或 `.jsonc`）的 `mcp.<名>`：`{type:"local", command:[数组], environment, enabled}` 或 `{type:"remote", url, headers}`；用 `{env:NAME}` 替换。新版文档改成 `mcp.servers.<名>`，本机还是旧结构。【本机核实键名 + 官方文档】 | 没有对应概念 | 默认**不写**自己的 skills 目录（共享根已经覆盖），只写 AGENTS.md 标记块和 MCP；按版本分支 MCP 结构；保留 JSONC 注释。用它来验证「不改核心就能接入新的一家」。`OPENCODE_CONFIG` 多实例：**未核实** |
| **Cursor**（M3） | 全局 User Rules 存在应用数据库里，不是文件（社区核对，Antigravity 内置迁移文档也这么写）；项目级才有 `.cursor/rules/*.mdc`。Mini 上**没装 Cursor IDE**，只有 cursor-agent CLI。【本机核实 + 未核实】 | `~/.cursor/skills-cursor/` 是 Cursor 自带的（带 `.sync-manifest.json`，不碰）；用户级 `~/.cursor/skills/` 和 `~/.agents/skills/` 见 Codex 版引用的官方文档，**本机未核实**。 | `~/.cursor/mcp.json` 的 `mcpServers`（官方文档）；本机不存在。插值写法 `${env:NAME}`。 | 无 | 最弱的一家：MCP 和技能可以写，全局规则降级成「生成可粘贴文本 + 复制到剪贴板」，不读编辑器私有数据库。铲屎官的 dev-prep 规则写明 Cursor 已停用，排在最后 |
| **Antigravity**（M3） | 全局根是 `~/.gemini/config/`（内置文档）。单文件上限 24KB，常驻规则总预算 2 万 token。本机没有 `~/.gemini/GEMINI.md`。Codex 版引用的官方文档列出 `~/.gemini/GEMINI.md`、`~/.gemini/AGENTS.md`、`~/.gemini/config/rules/*.md`，**本机未核实**。 | `skills/<名>/SKILL.md`，`name` 必须等于目录名（内置文档）；官方文档另列 `~/.gemini/config/skills/`，App 和 CLI 还看 `~/.agents/skills/`（**未核实**） | `~/.gemini/config/mcp_config.json` 的 `mcpServers`（本机存在、0 字节），字段 `command/args/env/cwd/url/headers/disabled/variables`；远端字段是 `url` 还是 `serverUrl`，两份资料说法不一，**未核实**。插件里的 MCP 不展开系统环境变量。【本机核实 + 内置文档】 | 无 | **整包写成一个自有插件** `~/.gemini/config/plugins/continuo/`：`plugin.json` + `rules/AGENTS.md` + `skills/` + `mcp_config.json`。应用就是原子替换整个目录，回滚就是换回旧目录，卸载就是删目录。Antigravity 自带的 `migrate-agent-settings` 技能就是这么做的。0 字节的配置文件要提示初始化，不能当成解析成功。M3 实测后再定，备选是 Codex 版的分别写各落点 |

### 6.9 第三方技能：来源和快照都存（12-21 第三轮决定）

**一律两样都存，没有例外。** 已纳管的第三方技能，必须同时有来源记录和可校验的快照。体积再大也不会退回「只存来源」。

- **来源**记在 `vendor/<id>/lock.toml`。按变体，每个变体记：
  - 来源仓；
  - 完整的提交 ID（不能拿分支名充当）；
  - 跟哪个分支（可选，只记人填过或确认过的；只用来找新版本，不决定存哪一版）；
  - 上游子目录；
  - 仓内安装根；
  - 内容摘要；
  - 许可。
- **快照**存进私有仓 `vendor/<名>/<变体>/`，是锁定提交下那个子目录的实体文件。上游消失、改名或者断网，都不影响恢复。
  - 上游按 agent 区分子目录的（例如 my-skills 的 `skills.external.json`），每个用到的变体各存一份。
  - agent 的链接指向含 `SKILL.md` 的那个具体子目录。`vendor/<名>/` 根下可能根本没有 `SKILL.md`。
- **内容摘要怎么算**：覆盖规范化后的相对路径、实体字节和执行位。快照内部的符号链接先展开再算；指向快照外的，拒绝。原因是仓库里不允许有符号链接。
- **第三方快照和它的锁记录算同一个逻辑条目。** 双改判定（7.6）和提交都按一个条目处理。

**校验：锁记录和目录必须一一对应。**

- **什么时候校验**：导入、提交、拉取、合并、离线恢复，都核对锁记录和快照目录是否一一对应、摘要是否一致。
- **导入时**，核对本机实际检出的版本，以及本机有没有改动。比如 `.skills-vendor` 里有没提交的修改，要提示出来。
- **校验失败不替换旧版**，旧版本和旧链接保持原样。
- **快照缺失或损坏**单列成一项修复操作，不默认为超限。要联网修复的，联网前先说明原因。
- **快照里的二进制**，入仓时审核一次并记下摘要。这只表示「允许进仓库」，不等于新设备已同意执行。新设备上第一次生效，仍按 7.6 和 8.3 由本机确认。

**安装和恢复：**

- 快照和自有技能一样装：默认软链到活跃工作树里的具体变体目录，也可以切成副本（6.7）。 分块快照先在本机校验重建，再按副本安装。
- **新机器优先用快照恢复，不联网**；装之前先核对摘要。

**从链接添加**：`continuo vendor add <地址>`（App 里在知识库页的「从链接添加」）。

- 认仓库地址、`/tree/<分支>/<子目录>`、`/blob/<分支>/…/SKILL.md`、带 `.git` 的、`git@` 的。本机路径、`file://`、`ext::`、`ssh://`、带用户名或令牌的都不认。
- 先拉到隔离区，列出里面的技能和每个技能的文件、程序、二进制、大小、许可、作者写的依赖。仓库里的钩子、子模块、LFS、过滤器都不跑；私有仓只用这台电脑的 git 已有的登录。
- 选好以后预览，确认后一次提交存下快照、锁和（选了的话）组合的改动。之后和导入进来的完全一样。
- 软链跑出目录、嵌套 `.git`、超大、编号已用过或删过、大小写重名、提示里藏控制字符，都拒绝并说清是哪个文件。

**更新**：`continuo vendor update <名>`（App 里在知识库的技能详情页）。不带 `--commit` 只拉取、看差异，并给出提交 ID；带上 `--commit <提交 ID>` 才更新。

1. 在隔离区从来源拉最新版本，或者拉指定的提交；
2. 和当前快照生成差异；
3. 你确认后，替换快照并更新锁记录，形成一个提交。

- 差异里有脚本、二进制或其他高风险效果时，按 7.6 属于「永远要确认」。别的设备拉到这次更新时也一样。
- 不自动检查上游有没有更新。`status` 里可以手动检查一次（要联网）。

**本机改了第三方快照**（软链模式下 agent 改的）：

- 同步页标成「第三方快照被改动」。
- 可以丢弃；也可以转成自有技能，搬到 `skills/<id>/`，之后不再跟随来源更新。

**许可：只描述产品行为。**

- 个人私有仓里记录来源、许可，并给出提示。许可不明的，显著标记。
- 能不能复制和使用，要看具体上游的条款，产品不下法律结论。
- 私有仓是硬要求，首次推送前会确认可见性（7.1、7.5）。将来如果支持公开或共享仓库，再加上按许可拦截（第 15 节）。

**体积：只警告，不降级。**

- **单个快照**超过 10 MB 警告；**全部快照合计**超过 200 MB 提示，因为会拖慢新机器的克隆。
- **单个文件超过 50 MB**：分块存进仓库（`<文件>.part-NN` 加一份清单），安装时拼回并核对摘要。这样不依赖 Git LFS，任何 Git 托管都能用；Git LFS 作为以后的可选项。
  - 这么做是因为 GitHub 对单个文件有上限：官方文档说超过 50 MiB 警告、超过 100 MiB 拒绝推送，本次没有核实。
- **还是存不进去时**（例如托管方拒收），这个技能标成「未完成导入」：
  - 旧版本和旧链接保持原样；
  - 可以调整需要的子目录或容量后重试；
  - 不能悄悄降级，不能宣称已可恢复，三家接管也不能因此算作通过（8.2）。

---

## 7. 同步

### 7.1 Git 怎么用

- **普通 Git 仓库，后端只做 Git。**
  - 先支持 GitHub（HTTPS / SSH）和本地 bare 仓（测试用）。其他 Git 托管应该也能用（**未验证**），按需放开。
  - 不做 Continuo 服务端，不做网盘后端。
- **Git 认证交给系统**：SSH key、`gh`、Keychain 都行。地址里不嵌凭据。
- **两个工作区：**
  - **活跃工作树**（`~/continuo-home`）：技能软链指向这里。它用分离的 HEAD 检出指定提交，只在校验通过、并按 7.6 的分级放行后前进。本机实际生效什么，以生效清单为准（7.6）。
  - **隔离区**（`~/.config/continuo/staging/`）：提交前检查、拉取合并、校验和预览，都在这里做。本机分支 `main` 由隔离区推进，可以暂时领先于活跃工作树（冻结、失败重试时）。
- **保存和发布分开**（Claude 的节奏，加 Codex 的把关）：
  - **保存**：导入、收回、删除、设备操作这类显式操作，有真源变化才立即提交。纯应用和本机撤回均不提交。在知识库里编辑，保存后防抖约 30 秒再提交，连续保存合成一个提交。
    - 暂存的只能是本次操作产生、并且用户在预览里看过的那份字节。
    - 提交前，先过 7.2 的「提交前检查」。
    - 提交信息带机器可读的前缀，例如 `import: claude-code (12 skills, 2 mcp)`、`edit: notes/guardrails`、`device: approve air`。
  - **推送**：提交后自动推送，同样防抖约 30 秒。推送前，对全部外发历史再查一次。
  - **密钥是例外。** 改密钥、改整文件加密的内容时，不立刻提交，先存成本机草稿：放在 `state/`，用设备钥匙加密。联网后，按 7.4 的「发布密钥」流程串行发布。
  - **外部改动不自动提交。** 例如 agent 通过软链改了技能，或者你直接在仓库里编辑了文件。同步页会列成「外部改动待审」，审过才提交。
  - **拉取**：fetch → 在隔离区合并和校验 → 按 7.6 分级（自动级直接应用，其余冻结等确认）→ 前进活跃工作树 → 推送本机积压。App 打开时立刻 fetch 一次，之后每 5 分钟一次；CLI 用 `continuo sync`。不内置守护进程，另提供可选的 launchd 模板（定时跑 `continuo sync`，同样遵守分级，永远不替你确认）。
- **首次推送前确认仓库可见性。** GitHub 能用 `gh` 或 API 查到就查；查不了，就要求人工确认是私有仓。不会自动发首包。
- **状态分开显示**：「已存到本机」「已推到 Git」「原生文件已写」「需在 agent 中重新加载」。没有另一台设备的回执，就不说两端都已生效。
- **拉到新内容后怎么应用，按 7.6 的三级规则**（第三轮决定）：纯文字默认自动应用，本机手改过或两边都改了先问，能执行代码或改变凭据去向的永远要确认。
- **旧工具交接期间，每个落点同一时间只有一个写入者**（8.2）。
- **用 merge，不 rebase 共享历史，永不 force push。**
  - 只做普通快进推送。推送竞争失败，就重新 fetch。
  - 断网、结果不明时，先查远端是否已经包含这个提交。
- **历史就是 `git log`。**
  - App 的「历史」就是 `git log --follow <文件>`。
  - 恢复旧版，就是取出旧内容再做一个新提交。
- **体积**：技能里单个文件超过 5MB 警告，超过 50MB 拒绝。第三方技能的快照一律存：单个快照 10 MB 警告、合计 200 MB 提示，单个文件超过 50 MB 分块存储（6.9）。
- **后台 git 调用的约束：**
  - 一律带 `GIT_TERMINAL_PROMPT=0` 和 `GIT_ASKPASS`，否则 Keychain 弹窗会卡死。这是铲屎官的环境红线。 每次固定 `-c core.autocrlf=false`。
  - 禁用 hooks：`core.hooksPath` 指向空目录。
  - 输出上限、超时、进程组清理，复用 `sync/control.rs` 里现成的实现。

### 7.2 提交前检查、推送前检查、拉取校验（吸收 Codex 版和 Codex 审查）

**提交前**（每次本地提交）：

1. **隔离暂存区里只放这次确认过的精确字节。**
   - 路径必须在白名单里：`continuo.toml`、`notes/`、`skills/`、`mcp/`、`sets/`、`layouts/`、`secrets/`、`deleted/`、`adapters/`、`vendor/`、`skills.d/`、`.gitattributes`、`README.md`。
   - 文件摘要必须和预览时一致，否则中止。
2. **扫描这些字节**，命中以下内容就拦截：
   - 私钥特征（`-----BEGIN … PRIVATE KEY-----`、`AGE-SECRET-KEY-`）；
   - 内嵌认证（`https://user:pass@`、`?token=`）；
   - 高熵字符串；
   - 本机绝对路径；
   - 没审过的附件或二进制；
   - 白名单外的未知文件；
   - 符号链接、子模块；
   - 超过体积上限的文件。
3. **命中就不提交**，并建议改成 `${secret:}` 引用或变量。重点扫技能里的脚本，因为铲屎官有「脚本里写明文密钥」的交付习惯（GUARDRAILS）。

**推送前**（每次推送）：

1. **对全部外发历史再扫一遍**：新提交，以及所有还没推送过的祖先提交，规则和提交前一样。
2. **核对密文的名单代数。** `secrets/manifest.toml` 里每个密文记录的名单代数，必须等于当前代数（7.4）。不等就先重新加密。
3. **历史已经被污染时，隔离后重建。**
   - 情形：某个还没推送的本地提交里已经有了敏感内容，例如用户绕过 Continuo 手工提交。这种情况不能靠「下一个提交删掉」解决。
   - 做法：把这段本地分支挪到隔离引用 `refs/continuo/quarantine/<时间>`（只在本机，永不推送）；从最后一个可信的远端提交出发，用清理后的文件树重建干净的提交，再推送。
   - 没推送过的提交不算共享历史，重建它们不违反「不 rebase 共享历史」。

**拉取时：**

1. **先 fetch 到隔离引用** `refs/continuo/incoming`，不动活跃工作树。
2. **校验远端内容：**
   - 库 ID（`continuo.toml` 的 `repo_id`）和格式版本；
   - 路径是否在白名单内、文件大小、文件模式（拒绝符号链接和子模块）；
   - 引用完整性：组合引用的条目存在；`${secret:}` 指向的密钥要么有 `.age` 文件，要么是合法的 `local_only` 引用（有引用和标记，没有密文）；
   - 仓根 `.gitattributes` 只允许格式 v1 的固定模板，拒绝 `filter=` 和嵌套 Git 元数据。
3. **在隔离区合并，合并后对最终文件树再完整校验一次**：路径、引用完整性、密文清单、名单代数。不是只校验远端那一半。
4. **记录上次可信的远端提交。**
   - 新的远端头不是它的后代（远端倒退）、分支消失、换了根提交，都**停止**并转人工。
   - 单边领先可以快进。
5. **不覆盖未保存的内容。** 应用内有未保存的草稿时先保留；活跃工作树里有没审的外部改动、又和来件碰到同一个文件时，活跃工作树不前进（7.6）。
6. **校验通过后，按 7.6 分级应用。** 校验不过，一项也不应用。

扫描会漏报。用户手工 `git push` 时，这些保护都不生效（7.5）。

### 7.3 冲突、删除和恢复

- **冲突本来就少**，因为一项内容一个文件。双改按逻辑条目判定：技能按整包，第三方快照和锁记录算一个（7.6）。
- **文本冲突**：App 和 CLI 显示「共同版本 / 本机 / 远端 / 受影响的组合」，用户选，或者手改。**不按时间戳自动裁决。**
- **没法按文本合并的，只能二选一。** 包括：密钥、整文件加密的内容、整包技能里同一个文件、组合或技能清单中确实矛盾的相对顺序。界面会显示是哪台设备写的，时间只显示，不用来裁决。
- **冲突只在隔离区里处理。**
  - 活跃工作树和原生 agent 文件里，永远不写冲突标记；不推半份结果。
  - 确认合并时，先检查两个父提交仍然匹配，再生成双父提交。
  - 没有唯一可信基线时，转人工。
- **merge driver：布局只写 ID，命令由本机定**（吸收 Codex 审查）。
  - Continuo 自己的驱动是固定程序 `continuo merge-driver %O %A %B %P`，用 PATH 上的命令名注册，不写绝对路径。这是吸取 `~/.task` 的教训。
  - 附属仓需要的驱动（例如 `~/.task` 的 taskmd），布局里只写驱动 ID。本机在 `local.toml` 里把 ID 映射到一个受信任的固定程序，首次注册要本机确认。
  - 程序来自同步的技能时，本机记下脚本哈希；内容变了，要重新确认。
  - **布局不能携带可执行命令。** 否则数据仓就能决定本机以后执行什么。
- **删除有记录。**
  - 删除时，在同一个提交里移走原文件，并加一个删除标记 `deleted/<类型>/<id>.toml`，里面记 ID 和删除前逻辑条目的 SHA-256 内容摘要。
  - 外部直接删了文件，会提示补标记。
  - 离线的旧副本不能把它复活。
- **「一边删、一边改」必须人选。** 例子：甲机删了评审指南，乙机离线改了它。合并时两版都保留，并列出还在引用它的组合。
  - 选保留：以乙版为起点恢复，撤掉删除标记，并把删除时顺带从各组合去掉的引用放回原处，装载方式和「只给某些 agent」按乙版。删除之前就单独拿掉的不放回；组合本身也被删了的不恢复，只说明；其实是改名的不放回；
  - 选删除：一并修复引用，包括乙机新加的。
- **恢复**：从历史取出选中的版本，移除删除标记，形成一个新的后继提交。删掉的东西可以用 `git log --diff-filter=D` 找回来。

### 7.4 敏感项加密（简版，12-21 拍板第 4 条）

**什么算敏感：**

- MCP 的 header 值：`Authorization`、`*-Key`、`*Token` 等；
- 名字像 `TOKEN / KEY / SECRET / PASSWORD / AUTH` 的环境变量值；
- 带用户名密码或 token 查询参数的 URL。

**导入时逐项选怎么处理：**

- 预览里，每个疑似密钥都有三个选项：「**加密同步**」（推荐默认，为了一键恢复）、「**只留本机**」、「**丢弃**」。
- 选「只留本机」的：仓库里只写引用并标 `local_only`，值只存在本机 Keychain。**每台新设备都要重新填。**
- 任何值都可以手动标成密钥。
- 账号登录态、OAuth 缓存、浏览器 cookie、Git 凭据、整份原生配置，**永不收录**。

**怎么存：**

- 密钥存成 `secrets/<名>.age`，一项一个文件。内容文件里用 `${secret:名}` 引用。
- `secrets/manifest.toml` 列出**全部业务密文**，每项记加密时的名单代数和摘要。包括：
  - `secrets/*.age`；
  - 整文件加密的 `*.md.age`；
  - 加密技能包 `skills/<id>.tar.age`。
- **不包括** `secrets/recovery-key.age`：它只用恢复口令包装，不参与设备换钥。配对、撤销都不需要恢复口令。
- 配对、恢复、撤销、名单变化时，清单里的**每一项**都要重新加密。只换收件人、明文没变的重新加密，不报成业务编辑。

**算法和工具**：age 格式（X25519 + ChaCha20-Poly1305，支持多收件人）。Rust 用 `age` crate，许可是 MIT / Apache-2.0，要登记进 `THIRD_PARTY_NOTICES.md`。Keychain 行为和依赖兼容性，实现前在隔离环境里先验证。

- 不用 git-crypt：整文件用对称密钥加 GPG，难轮换。
- 不依赖外部 sops 二进制：多一个要装的东西。
- 不用 0.7 的单把 ChaCha20 密钥文件：没法区分设备，也就没法单独撤销某台。

**设备钥匙：**

- 每台设备第一次运行时，生成自己的 age 身份。
- 私钥存 macOS Keychain，退路是 `~/.config/continuo/keys/device.key`，权限 600。
- 公钥写进仓库的 `secrets/recipients.toml`，同时记设备名、公钥、加入时间、批准它的设备。名单带代数 `generation`。

**恢复钥匙**（按 age 规范修正）：

- **为什么要单独一把钥匙。** age 规范规定：口令（scrypt）收件人必须是密文里唯一的收件人，不能和设备公钥混用。所以不能把恢复口令直接当成收件人。
- **做法。** 初始化时，另外生成一对普通的 age 恢复密钥。
  - 恢复公钥和设备公钥一起，作为所有密文的收件人。
  - 恢复私钥单独用恢复口令加密（口令是这个文件唯一的收件人），存成仓库里的 `secrets/recovery-key.age`。
- **口令。** 由 Continuo 生成，6 组单词，只显示一次。要求抄进密码管理器，并回输其中两组验证。要和设备分开保管，不能只放在同一台电脑上。
- **恢复流程**：输入口令 → 解开恢复私钥（只在内存里）→ 解密 → 把本机设备公钥加进名单 → 按新名单重新加密全部密文 → 提交。
- **验收**：用全新的 HOME，只凭仓库和恢复口令完成恢复。
- **日常换口令**：用新口令重新包装 `recovery-key.age` 就行。
- **怀疑旧口令泄露**：旧的包装文件还在 Git 历史里，拿旧口令就能解出恢复私钥。所以要按「恢复私钥可能已泄露」处理：换一对恢复密钥，并重新加密当前全部业务密文。

**新设备配对**（M2）：

- **配对码怎么来。** 对（库 ID、一次性请求号、新设备公钥）取摘要，得到一个短码。
- **请求文件。** 放在 `secrets/pending/<设备>.toml`，带公钥和请求号。请求只能用一次，批准后删除。

```mermaid
sequenceDiagram
    participant N as 新设备（Air）
    participant G as 私有 Git 仓库
    participant O as 已信任设备（Mini）
    N->>G: clone（用系统 Git 认证）
    N->>N: 生成设备钥匙，私钥进 Keychain
    N->>G: 推送 secrets/pending/air.toml（公钥 + 一次性请求号）
    N-->>N: 显示配对码 7F3K-92QD（库 ID + 请求号 + 公钥的摘要）
    O->>G: fetch，发现配对请求
    O-->>O: 用同样算法算出配对码，提示「air 请求加入，配对码 7F3K-92QD」
    O->>O: 铲屎官核对两边配对码一致，在本机点批准
    O->>G: fetch，核对名单代数和可信远端提交
    O->>O: 按「本机确认过的收件人 + air」重新加密清单里的全部密文，代数加一
    O->>G: 提交名单、密文清单和全部密文，删除请求文件，立刻推送
    N->>G: pull
    N->>N: 解密成功，按布局渲染并写入各 agent
```

- **手边没有旧设备时**：走上面的恢复流程。
- **伪造配对请求没有用。**
  - 能往仓库推送的人可以伪造请求，但批准必须由已信任的设备在本机核对配对码，重新加密这一步也必须先能解密。
  - 配对码绑定了库 ID 和请求号，拿别的库或旧请求来冒充对不上。

**收件人名单的变化要本机确认。**

- **漏洞是什么**：有推送权限的人，可以直接往 `recipients.toml` 里塞一把公钥。下次某台设备重新加密时，如果照单全收，密钥就会加密给攻击者。
- **简版的做法：**
  - 每台设备在 `state/` 里记下自己确认过的收件人指纹，重新加密时只用这份名单；
  - 拉到别的设备批准的新收件人时，提示「air 已被 mini 批准加入（指纹 7F3K-92QD），确认后本机才会把它当收件人」；
  - **移除收件人**：一发现就立刻停止向被移除者加密；被移除的是本机时，暂停所有敏感操作。变更本身仍要展示、经本机确认才写进本机已确认名单；暂缓确认期间，敏感发布全部暂停，不沿用旧名单。
  - **名单检查排在内容合并之前**（7.6 执行顺序第 2 步），普通冲突不能把撤销通知挡在后面。

**名单代数和密钥发布要串行**（吸收 Codex 审查，堵「撤销后离线设备重新泄露」）：

- **问题**：A 撤销了 B；C 当时离线，仍按旧名单（含 B）加密了一个新值。C 上线后正常合并，含旧收件人的密文就进了 Git 历史，B 从历史里就能解开。
- **规则：**
  1. `recipients.toml` 带名单代数 `generation`，每次增删收件人加一。
  2. 离线时改的密钥，只存本机草稿，不提交。
  3. 发布密钥（含整文件加密的内容）是一个串行步骤：fetch → 校验名单和可信远端提交 → 按当前名单加密 → 提交 → 立刻推送。推送竞争失败，就丢掉这个本地提交，重新 fetch，从头再来。
  4. 名单修改和密钥发布不并行。同一台设备一次只做一件；推送前检查保证每个密文记录的代数都等于当前代数（7.2）。
  5. 合并时发现对方提高了代数，本机所有基于旧代数、还没推送的密文提交，一律丢弃重建，不合进历史。
  6. **发布前同时核对**：可信远端提交、名单代数、收件人集合摘要、本机批准记录。代数相同但名单不同（两台设备各自批准了新设备）时，只留加密草稿，提示先统一名单。普通推送不能夹带旧名单下还没发布的密文提交。
  7. **验收**：把撤销设备、普通冲突、离线密钥草稿放进同一次同步里演练。
- **这些都不需要签名名单。**
  - age 的密文里看不出收件人是谁，所以代数记在 `secrets/manifest.toml` 里。
  - 这份清单没有签名，只防诚实设备犯错，防不了有推送权限的人故意篡改。后者靠第 15 节的签名名单解决。

**全丢以后怎么恢复：**

- **还有仓库和恢复口令** → 全部恢复。`local_only` 的值除外，那些本来就要在新设备重填。
- **口令也丢了** → 明文部分照样全在，包括文字、技能、MCP 定义、组合、布局。
  - 丢的是：所有密钥的值，**以及整文件加密的文字和技能包**。
  - 密钥值可以到各服务重新申请；加密的知识没法找回。这是整文件加密只作例外的又一个原因。
- 0.7 的设计下，丢钥匙等于丢掉全部知识；v2 只丢加密的部分。

**撤销设备：**

1. 先收回那台设备的 Git 访问权（deploy key / PAT）。
2. 从 `recipients.toml` 删掉它，代数加一。
3. 用剩下的收件人，重新加密清单里的全部密文。
4. 提交并立刻推送。

- **撤销只能管以后的值。** 旧密文还在 Git 历史里，被撤销的设备本地也已经有明文。真正止血，要到服务方轮换 token。
- App 会列出「这台设备见过的密钥」，逐个提醒。

**本机侧：**

- 渲染到 agent 原生配置时，优先写原生的环境变量引用。不支持的，解密成明文写入，和导入前一样，文件权限 600。
- 备份里可能含有原生配置里的明文值，权限也是 600。
- 本机密钥草稿用设备钥匙加密，存在 `state/`。
- Continuo 不承诺本机静态加密。用本机钥匙加密备份放进第 15 节。

### 7.5 安全边界（吸收 Codex 版和 Codex 审查）

1. **解密成功不等于授权把值交给新程序。M1 就做**（原先排在 M2，按审查提前）。
   - **风险**：Git 里的明文一改，就可能换了工具地址或启动命令。比如有人把 `mcp/tianshu-online.toml` 的 `url` 改成别的服务器，下次应用时 Bearer token 就会被送过去。
   - **做法**：每台设备在本机记下「密钥 × 落点 × 程序及参数，或远端地址 × 字段」的放行记录（只存指纹）。任何一项变了，都暂停写入，要在本机重新确认。
   - **回滚不会自动恢复已经失效的授权。** 回滚后放行记录对不上的，只写引用，显示「待配置」。
   - **优先写原生环境变量引用。** 不能安全解析的，显示「待配置」。
   - **OAuth 交给原生重新登录。**
   - **M1 的退路**：放行绑定如果来不及做完，M1 就只恢复引用、显示「待配置」，不写真实值。
2. **敏感值不出现在下列地方**：插件输入、日志、SQLite、浏览器响应、命令行参数、Git 明文、diff 预览。
   - **插件输入先脱敏。** 宿主先按清单做字段白名单筛选，把敏感值换成占位符或临时句柄，再交给插件，导入阶段也一样。
   - 没在清单里声明为可移植的字段，不进插件，不进仓库，原地留在原生文件里。
3. **只能在本机交互确认的操作**：
   - 创建或更换恢复口令；
   - 批准设备、确认新收件人；
   - 放行密钥；
   - 安装或信任插件；
   - 注册 merge driver；
   - 实际计划里含高风险效果的任何操作（7.6），由服务层判定。

   App 弹窗或 CLI 的 TTY 提示都算本机交互。MCP 或非交互调用会收到 `needs_local_confirmation`，**agent 不能凭请求参数给自己授权**。
4. **数据仓不能安装、升级或运行插件，也不能注册命令**（6.3、7.3）。
   - **子进程插件是完全信任。** 按哈希信任，只保证「跑的是你确认过的那个程序」，不限制它的系统权限：你能读写的，它都能读写。
   - 核心只控制自己交给它什么、接受它返回什么。真正的进程隔离（macOS 沙箱、受限 WASM）放第 15 节。
5. **扫描会漏报。** 自由文本、脚本、二进制的检测都可能漏，提交前仍需要人工看 diff。用户绕开 Continuo 手工 `git push` 时，这些保护都不生效。
6. **私有仓是硬要求。** 首次推送前确认可见性（7.1）。
7. **人格不是权限边界。** 同一个仓库的所有读者，都能看见工作和个人的全部正文；共享资源上的内容，别的人格也可能用到（6.4）。需要真正的保密边界时，见第 15 节「拆成两个库」。

### 7.6 拉到别的设备的改动后怎么应用：按风险分三级（12-21 第三轮决定，按 Codex 第二轮审查补齐）

**目标**：换电脑、多台设备之间尽量「无感」；但任何能执行代码、或者改变凭据去向的变化，必须有人确认。

**自动写入只对已经开始管理的落点生效**：人在这台电脑上对它应用或接管过、并且成功了。之前同步照常取回、合并、推送，不写它，也不冻结；整批退回过接管的也一样。

**三级：**

| 级别 | 包括什么 | 怎么处理 |
|---|---|---|
| **自动应用**（默认开） | 最终交给 agent 的内容里，只有普通文字的变化：规则和笔记的段落、技能里 Markdown 文档的段落、装载方式（含 `when`）的变化，以及不带来下面任何高风险效果的引用增减。前提是对应资源本机没有被手改过 | 写原生文件，事后通知。每次都有记录、可撤回 |
| **先停下来问** | 资源本机被手改过（三方比较有冲突）；或者同一个逻辑条目两台设备都改了 | 不写，显示三方对比（共同版本 / 本机 / 远端） |
| **永远要确认** | 见下面「高风险效果」 | 开了自动应用也不例外。确认前冻结在旧状态 |

**按完整效果分级，不按文件类型猜。**

- **先算完整效果。** 解析引用、依赖、变量、当前布局和所有共享读者，渲染出应用后的写入计划，再和本机「生效清单」（见下）比较。分级看的是这份差异，不是组合文件或 Markdown 文件本身改了什么。
- **适配器在渲染后报告效果**：动态命令、外部引用、工具权限字段、执行位、可执行文件内容。
  - 动态命令的例子：Claude Code 技能正文里的 `` !`命令` ``，技能加载前就会执行。
  - 外部引用的例子：`CLAUDE.md` 里的 `@路径` 导入。
  - 这两条都按 Claude Code 官方文档核实过。
  - 同一篇笔记渲染成普通指令和渲染成按需技能，效果可能不同，要分别判断。
- **高风险效果（永远要确认）**：
  - 新增或改变可执行行为：脚本、二进制、执行位、正文里的动态命令、`SKILL.md` frontmatter 里 `name`、`description` 之外的字段（例如 `allowed-tools`、`hooks`）；
  - 扩大读取范围：新增或改变外部引用；
  - 删除条目，或移除已安装的资源。只从组合里删一个引用，结果却删掉了最后一份在用的技能、MCP 配置或受管文件，也算删除；
  - 切换布局，以及当前布局里落点、组合分配、装法、变量默认值、附属仓的变化；
  - MCP 的命令、参数、环境变量、URL、工作目录、认证字段变化，新增连接；
  - 凭据去向变化，收件人变化（7.4）；
  - 通过引用、依赖或更换共用组合，把带脚本的技能或某个 MCP 连接带进一个原来没有它的落点；
  - 扩大可见范围（6.4）。
- **效果判断不了的，不进自动档，暂停这一项。** 包括：适配器处于只读模式、插件缺失、解析失败。
- **手改和高风险变化碰在同一处时**，先解决手改，再对最终结果确认。选「用仓库版覆盖」只是解决了手改，不等于放行高风险变化。

**本机分开记三本账：**

| 账 | 记什么 | 谁推进 |
|---|---|---|
| Git 收到了什么 | `main` 指向的提交 | 隔离区持有 `main`，合并校验通过后推进 |
| 工作树检出了什么 | 活跃工作树检出的提交，用分离的 HEAD，不占用 `main` 分支 | 应用流程推进 |
| 本机实际生效什么 | **生效清单**：按「物理资源或受管区块 + 条目 + 已批准版本的摘要」记录实际基线和读者；每项状态是已生效、未安装、待确认、手改、已撤回之一 | 只有写入并回读成功后才更新 |

- **待应用 = 按 `main` 渲染出的期望计划 − 生效清单。** 工作树检出了哪个提交，只说明检出了什么，不代表本机生效了什么。
- **只有真源变化才产生 Git 提交。** 应用现有版本、撤回本机、暂停同步都不产生提交。推送成功也不清空待应用项。
- **App 里改了笔记，同样要应用到原生文件**，按同一份差异判断，不能因为「改动来自本机」就跳过。

**固定的执行顺序：**

1. 隔离区拉取和校验（7.2）；
2. 核对可信远端提交和收件人名单（7.4）；
3. 检查双改；
4. 合并，并复验整棵文件树；
5. 按各资源的生效版本算差异、分级；
6. 保护手改，冻结待批项；
7. 写入、回读、记回执、通知。

- 第 4 步成功后，普通 Git 推送可以独立进行。双改没解决时不能推。密钥另走串行发布（7.4）。

**确认由服务层判定，只对看过的版本有效：**

- **统一判定。** `Service::call` 对每个操作的实际计划统一判定是否含高风险效果。以下操作都经过同一检查：手动应用、恢复跟随、合并裁决、撤回、接管、批量恢复、切布局、撤销设备。
- **确认要绑定**：本机旧内容的摘要、目标版本、展开后的操作、影响范围。任何一项变了，就重新预览，旧确认作废。
  - 例子：你在看 B 的预览时又拉到了 C，不能按条目 ID 把 C 一起放行。
- **只返回「待确认」的调用方**：MCP、后台定时任务、非交互 CLI。它们只能拿到 `needs_local_confirmation`。
- **一次本机确认可以覆盖一整张接管计划**，前提是三家的全部操作都列在这张计划里（8.2）。

**冻结：记住原来的版本，跨多次同步不漂移。**

- **基线取自生效清单，不取自工作树。**
  - 首次冻结时，保存当时实际生效的版本，记作 A。之后来件只更新候选，B 变成 C 也一样。
  - 确认时始终展示 A→C。
- **按物理资源存副本**：`out/held/<资源>/<摘要>/`。
  - 两个落点用同一技能的不同版本，可以并存。
  - 同一个物理资源只能有一个有效结果。
- **待确认的是删除时**，保留旧布局、引用关系和必要依赖，旧条目照常渲染。
- **冻结副本被手改了**，先保护这些改动，不能当成可删的缓存。
- **冻结前，按真实路径列出全部受管读者**：
  - agent 技能目录的链接；
  - 共享目录；
  - MCP 命令里展开的路径；
  - merge driver；
  - 旧链接。
- **执行入口指向本机已批准的固定版本。**
  - MCP 命令、merge driver 里的 `${skill_dir:}`，解析到本机已批准版本的固定副本，不直接指向活跃工作树。
  - merge driver 注册时记哈希，每次使用前还要再核对一次。
- **任何一处不能安全隔开，就不推进活跃工作树。** 无关的文字照常处理。
- **副本模式**：旧副本原地保留。
- **新增的待批技能**保持未安装。不能假定总有旧链接可换。

**双改按逻辑条目判定，包括还在防抖期的草稿：**

- **怎么比。** 在隔离区，按共同祖先比较两边各自改过哪些逻辑 ID：
  - 技能按整包算，一台改说明、另一台改脚本，也是同一条目双改；
  - 第三方快照和它的锁记录算同一个条目；
  - 删除标记归回原条目。
  - 组合和技能清单的引用数组按项做三方合并，独立新增取并集并保留双方相对顺序，装载或顺序冲突才请人裁决。生成的 `README.md` 不计入双改，合并后重建。
- **本机这边要算上**已保存但还在防抖期的草稿，以及待审的源改动。
  - 草稿不能直接重放到新的远端头上。
  - 尚未保存的编辑保留原基线，并提示它和来件有重叠。
- **两类冲突分开处理。**
  - **源条目双改**：整批停止合并、应用和推送。
  - **原生文件手改**：只暂停受影响的资源。
- **裁决后**，重新核对两个父提交和草稿版本。
- **双改造成的积压是合理代价，重点是让人能脱困：**
  - 允许继续本地保存，保留双方版本和待推提交；
  - 同步页和 CLI 同时显示：阻塞的条目、未推数量、最早积压时间，以及一句「这些改动还没备份到远端」；
  - 提供本机保全引用，可以逐项解决，最后整体复核一次；
  - 期间继续只读 fetch。远端又变了就重新比较，你已经做过的选择不丢；
  - 普通冲突不能掩盖撤销设备的通知（7.4）。

**写入和失败恢复：**

- **共用一把本机事务锁**：App、CLI、Web、定时任务都用它。
- **写前日志要在第一次换链接之前落盘**，内容包括：
  - 旧的检出提交；
  - 受管路径和链接；
  - 冻结清单；
  - 原生文件；
  - 生效基线；
  - 预期的新状态。
- **完成的标准**：回读全部通过，并且回执落盘。
- **失败或重启时**，按日志回退或者补完。
  - 保护没审的本地改动。
  - 遇到第三方写入，保留现场、暂停整批。
  - 留下的保护性冻结，记成可恢复的状态。
- **重试读的是未完成的计划**，下一轮 fetch 没有新提交也会重试。同一个失败计划连续两次失败，就停止重试并报错。

**撤回：默认只撤本机，不抹掉后来的改动。**

- **按受管片段和引用做逆向变更**，再以最新的有效计划重新渲染。别的条目和外部修改都保留。
  - 例子：周一自动改了共用规则，周二又改了同一文件里的人格说明，周三撤周一，周二的改动要保住。
  - 片段分不开时，显示三方对比。
- **钉住被撤回的条目**，连同必要的装载关系。
  - 之后同一条目再有改动，先问。
  - 解除钉住后，重新分级。
- **只有明确选「撤回并还原仓库」**，才基于最新头生成一个还原提交。
- **保留期限**：记录和备份至少保留最近 50 次、至少 30 天。冻结和撤回还依赖的版本，不受这个期限限制。

**长时间离线后的汇总：**

- **跨重启保留。** 「待看汇总」持久化保存。
- **离线时长**按上次成功核对远端的时间算。
- **条目数**按相对生效版本有变化的逻辑条目去重计数。
- **触发条件**：离线满 7×24 小时，或者有变化的条目达到 31 个（30 个不触发），满足任一个就触发。
  - 触发后一直保留，直到有人处理；新来件只刷新摘要。
- **后台只记通知，不弹汇总。**
- **`off` 模式下仍然只提示**：汇总里的按钮不能绕开 `off`。
- **阈值只影响展示和确认**，不用来裁决冲突。

**提示注入要说清楚：**

- **首次启用自动应用时说明三件事**：
  - 能往仓库推送的人或设备写的文字，会自动生效；
  - 已经开着的会话可能继续用旧内容；
  - 撤回只能恢复配置，撤不回 agent 已经做过的事。
- **事后通知包括**：提交、来源设备名、受影响的人格和文件、可读的差异，以及「仅撤本机」和「暂停本机自动应用」两个按钮。
  - 来源设备名只是提示，不当成已核实的身份。
- **不把关键词扫描当安全保证。**

**本机设置**（`local.toml` 的 `auto_apply`，每台设备自己定）：

- `text`（默认）：纯文字自动应用。
- `off`：全部只提示，所有变化都按「冻结、等确认」处理。Git 照常合并和推送。
- **不提供「全部自动」。**

**节奏：**

- **App 打开时**立刻 fetch 一次，之后每 5 分钟一次。
- **本地保存后**防抖约 30 秒，自动提交并推送；显式操作立刻提交。
- **密钥**按 7.4 串行发布。
- **CLI**：`continuo sync`、`continuo status`。
- **不内置守护进程。** 提供可选的 launchd 模板，定时跑 `continuo sync --quiet`。后台运行永远不替你确认，通知记在本机。
- **fetch 失败**时退避重试，不弹认证窗口。

**验收用例**（M1 在隔离 HOME 里演练，M2 在两台机器上复验）：

1. 同一篇笔记分别渲染成普通指令、和含 `` !`命令` `` 的按需技能，前者自动应用，后者要确认。
2. 只从组合里删一个引用，结果删掉了最后一份在用的技能，要确认。
3. 预览 B 时拉到 C，旧确认作废，重新预览。
4. A 已生效，B 改了脚本被冻结，C 只改说明：agent 仍是 A，确认页展示 A→C。重启、清理缓存后结果不变。
5. MCP 命令或 merge driver 引用技能脚本：冻结期间，跑的仍是已批准的版本。
6. `auto_apply = off` 时、插件缺失时，各演练一次冻结。
7. 活跃工作树已经前进，但写回执时失败（例如磁盘满）：重启后回退或补完，agent 看到的内容是一致的。
8. 连续两轮来件都有冻结项；整批退回时遇到外部改动。
9. 周一、周二、周三的撤回场景，周二的改动保住。
10. 一台改技能说明、另一台改同一技能的脚本，按双改处理；防抖期内的草稿和来件重叠时，也按双改处理。
11. 离线 8 天后，后台先 fetch，下一轮没有新提交，汇总仍在。

### 7.7 后端只做 Git

理由有三条：

- diff、历史、合并都是现成的。
- 所有托管商都支持，用户已经有 Git 认证。
- 铲屎官的 my-core、my-skills、`~/.task` 本来就都在 Git 上，这套用法已经验证过。

---

## 8. 界面和两条主流程（用户看到什么）

### 8.1 App：三页、两个入口（吸收 Codex 版，M1 就做）

> 导航已改：2026-12-31 起是 7 个入口，见 `docs/decisions.md`。下面保留当时的方案，确认和同步的规则仍然有效。

**首次打开**只有两个大按钮：「**从这台电脑导入**」「**从私有仓恢复**」。CLI 的对应命令是 `continuo init --import` 和 `continuo join <仓库地址>`。

**主导航只有三页**：

| 页 | 放什么 |
|---|---|
| **知识库** | **默认打开上次编辑的组合。** 左边按「共用 / 工作 / 个人 / 项目补充」列出组合和其中的条目，另有「全部条目」。中间是编辑器。**右边是影响面**：这次改动会改哪些本机文件、哪些人格会读到、哪些地方被人手改过；常驻正文和索引分别显示字符数，按需正文单列。选中一个落点，可以反查它的每一段来自哪里。布局的查看和编辑也在这里 |
| **本机应用** | 当前布局下的每个落点一行，状态有 ✔ 一致 / ↓ 有更新待应用 / ❄ 冻结中（等确认）/ ✎ 本机有改动 / ○ 未接管 / ⚠ 冲突或阻断。展开看 diff，可以应用、回滚、收回；首次接管三家一起做（8.2）。**窄窗口先列异常**。这里切换布局（先预览新增、保留、移除），也能「把本机差异另存为布局」（M2） |
| **同步** | 未推送数、最早积压时间、上次成功 fetch；最近的自动应用（可一键撤回）；等确认的项（冻结中，逐项接受 / 暂缓 / 撤销）；先停下来问的冲突；提交前和推送前检查的结果；外部改动待审；合并冲突；历史（`git log`）；设备和密钥（配对请求、确认新收件人、撤销、恢复口令）；附属仓的积压 |

**影响面的例子**：三家 agent、两个人格。

| 改了什么 | 本机要改的地方 | 数量 |
|---|---|---|
| 共用组合里的一条护栏 | Claude 两个配置根的 `CLAUDE.md`、Codex 的 `AGENTS.md`、Hermes 两个 home 的 `SOUL.md` | **5 处** |
| 工作人格里的一条 | `~/.claude/CLAUDE.md`、`~/.codex/work.config.toml` 的 `developer_instructions`、`~/.hermes/SOUL.md` | **3 处** |

七个注入落点都能反查来源，一次保存不能算成七次写入。

App 和 CLI 做同一件事，结果必须一致，因为它们走的是同一个 `Service::call`。

### 8.2 老电脑第一次导入（Mini）

App 里点「从这台电脑导入」。下面每一步都附了 CLI 的等价命令。

1. **建库。**
   - 创建或指定私有仓库：可以先建本地仓库，以后再加远端。
   - 生成本机设备钥匙。生成恢复口令，只显示一次，要求抄下并回输两组验证。
   - CLI：`continuo init`。
2. **扫描。** 列出检测到的 agent 和实例，每个都显示版本，用户勾选要启用的。CLI：`continuo scan`。在 Mini 上应该是：
   - Claude Code：`~/.claude`、`~/.claude-personal`
   - Codex：带 work / personal 两个 profile
   - Hermes：default、mambo、player-engagement-bot
   - OpenCode、cursor-agent、Antigravity（M3 前只能看，不能导入写入）
3. **预览导入。** 分「建议共用 / 只在某个人格 / 本机保留 / 需处理」四栏。CLI：`continuo import --preview`。
   - **跨 agent 去重**：同一个 `git-workflow` 出现在四家，只导入一次。
   - **还原旧结构**：识别 my-hub / my-skills 的标记块和 `@import`，还原成 `notes/*.md`，并推断三层组合：`~/my-core/core` → 共用常驻；`my-profile-*` 的 SOUL → 人格常驻；单篇 refs → 按需。
   - **按来源推荐**：自有、vendor、或本机链接。
   - **密钥字段高亮，值默认隐藏**：例如「tianshu-online：`headers.Authorization` → 加密同步 / 只留本机 / 丢弃」。
   - **推断布局**：根据 my-hub 的注入目标，`~/.claude` 和 Hermes default 对应工作，`~/.claude-personal` 和 mambo 对应个人。生成布局 `mini-daily`，用户确认组合名和布局名。
   - **列出不导入的东西和原因**：会话、记忆、auth、插件、hooks。
4. **确认导入。** 写仓库文件（第三方技能同时存快照，6.9），加密密钥，提交（`import: from mini`）。原生文件零写入。首次推送前确认仓库是私有的，然后推送。
5. **接管：三家一起接，一次确认、整体成败**（12-21 第三轮决定，按 Codex 第二轮审查补齐）。CLI：`continuo takeover --preview`，确认后 `continuo takeover`。
   - **接管前，列出三类东西的原状态，并生成完整预览：**
     - **受管资源**：7 个注入落点、技能目录（含第三方技能，6.9）、MCP 配置。
     - **链接**：连同每个链接原来的指向。
     - **旧工具的入口**：按 my-hub、my-skills 源码只读核实过：
       - my-hub App 的同步接口会调用 `me sync`；
       - `~/my-skills/sync-all` 会强制运行 `link-skills --force` 和 `link-rules --force`，只列底层命令会漏掉这个总入口；
       - 另外还有单独的 `me sync`、`link-skills`、`link-rules` 命令。

       Mini 上有没有定时任务触发它们：按名字在 LaunchAgents 和 crontab 里没搜到，但没有完全核实。
   - **备份只覆盖 Continuo 要动的东西**，存进 `state/takeover/<时间>/`。这份备份不参与轮换清理。
     - 共享根不整目录备份和恢复，免得把 Orca 等其他工具的内容一起覆盖回去。
     - 不读写 agent 自动记忆。my-skills 旧的 `link_rules.py` 把 Hermes 目标写在 `memories/USER.md`；接管时从规则源和允许的规则目录重建索引，旧工具留在自动记忆里的块不碰，提示你自己清理。
   - **「三家一起」是这台电脑上有的一起接**（2026-12-23 补充）。
     - 没找到的不算必需资源，在预览里列为「没找到，这次跳过」，也写进确认摘要。`~/.local/bin`、`/opt/homebrew/bin`、`/usr/local/bin` 都没有它的程序，默认目录和布局写的目录里也都没有它自己的配置文件和运行过的痕迹，才算没找到。
     - 装着但布局里没有它的落点、有配置但找不到程序、程序不能运行、版本没问到、认不出版本或版本不受支持、在本机停用的，都不当成没找到：整批停在预览，并说明怎么办。其中问题出在程序上的（找不到、不能运行、版本没问到、认不出或不受支持），机主可以在本机逐个选「这次先跳过它」。
     - 后来装上了，再接管一次。
   - **你确认一次之后，按这个顺序执行：**
     1. 先记事务日志；
     2. 暂停能控制的旧入口，以及 Continuo 自己的后台写入；
     3. 等旧写入结束；
     4. 锁定要接的全部 agent，复核预览摘要。有任何变化就重新预览、重新确认；
     5. 按写前日志写全部落点；
     6. 验证全部配置、所有权和入口状态都通过，才启用新的写入者。
   - **任一家失败，整体回到接管前。**
     - 顺序是先恢复整批并核验，再按原状恢复旧入口。
     - 遇到外部改动或恢复失败时，两套自动写入都保持暂停，并明确报告「退回未完成」，避免出现两个写入者。
   - **整批停在预览、不执行的情况：**
     - 无法确认旧的自动写入已经停止；
     - 这台电脑上有的 agent 里，有任何一处必需资源无法接管，包括第三方技能「未完成导入」。
   - **手动入口 Continuo 保证不了禁用**，例如 App 里的同步按钮、命令行。向导要写明停用办法。
     - Continuo 不修改旧仓库，也不停止任何正在运行的服务。
     - 接管后如果检测到旧标记被写回，立刻报警并暂停相关落点。
   - **接管失败不撤销已经推送的导入提交**：导入和接管是两件事。
   - **整体退回**：接管备份还在的时候，可以一键「退回接管前」，按上面的顺序执行。接管后又改过的地方不覆盖，列为冲突让你选。退回以后，这些落点先不自动写，知识库照常同步；你对它重新应用或重新接管并成功以后才恢复。
   - **建议**：接管前关掉正在运行的 agent 会话。接管后状态会显示「需在 agent 中重新加载」。
   - **先在真实 HOME 上只读演练**：`--preview` 只读不写。开发期的测试用仿照 my-hub 布局造的假配置，不用真实配置。
6. **完成。** `continuo status`（或本机应用页）每个落点一行，同时显示：
   - 常驻字符数和 token 估算；
   - 断链的技能；
   - 仓库和附属仓的积压。

### 8.3 新电脑一键恢复（Air）

App 里点「从私有仓恢复」，CLI 是 `continuo join <仓库地址>`。Git 认证用系统的。

1. **取回并校验。** 用本机 Git 认证先克隆但不检出（`git clone --no-checkout`），在隔离区按 7.2 校验通过后，再创建活跃工作树。只恢复明文的话，不需要旧设备在线。
2. **密钥有三条路**：
   - 输入恢复口令（M1 就有）；
   - 配对（M2）：屏幕显示配对码，在 Mini 上 `continuo device approve air`，或者在 App 的同步页点批准；
   - 暂时跳过：只装明文内容，用到密钥的连接标「待填」。

   `local_only` 的密钥，在新设备上总是要重填。
3. **选布局。** 问「照哪组布局恢复」，选项是仓库里所有的布局，例如 `mini-daily`、`air-light`、`claude-only`，或者全新开始。
   - Continuo 把选中的布局对到本机检测到的 agent 上。没装的标「未安装：Hermes（跳过，装好后再应用即可）」，不挡其余 agent 的接管（8.2）。缺的变量（例如 `code_root`）问一次，答案写进 `local.toml`。
   - 本机情况不一样时，就地补差异：停用某个落点、换一份人格、改技能装法。
   - 可以「另存为新布局」推回仓库（M2）。
4. **准备。** CLI：`continuo restore --prepare`。
   - 第三方技能直接用仓库里的快照恢复，不用联网，装之前先核对摘要；快照缺失或损坏时单列修复（6.9）；
   - 克隆附属仓（`~/.task`，M2）：目录已存在时，先核对它的远端身份；merge driver 按 ID 在本机映射到受信任的程序，确认后才注册；
   - 检查 MCP 的命令在不在 PATH 上（只检查，不执行）；
   - 仓库里携带了适配器的，问要不要装。
5. **一键应用。** 一页列出可写、会覆盖、将共享、待登录、不支持的项。含脚本、二进制、MCP 命令的项单独标出：这一次确认，就是本机对它们的确认，入仓审核不能代替。用户核对 diff、明确排除没准备好的项，点一次「恢复到本机」（`continuo apply --all`）。最后给出要手动做的事：
   - 「Claude Code 需要 `/login`（账号不迁移）」
   - 「Cursor User Rules 已复制到剪贴板，请粘贴」
   - 「Antigravity 插件请在设置页确认已启用」
6. **开始用。** 打开各家 agent，开新会话就能用。第二次恢复同一个版本，应当零改动。

**目标**：除了各家 agent 的登录，10 分钟内完成。

---

## 9. 任务和会话的去向

| 模块 | 去向 | 理由 |
|---|---|---|
| **会话** | **删除**（代码、接口、界面都删） | ① 拍板第 3 条不读会话历史。会话模块剩下的只有「人工登记一个原生 ID + 摘要」，价值很低。② 原生恢复参数（`session.resume_plan`）是 harness 行为，拍板第 1 条要砍。③ 跨 agent 接续，靠项目里的任务和交接文件比靠登记会话更实在 |
| **任务** | **移出核心，用附属仓挂接 `~/.task`** | ① `~/.task` 已经是一套能用的方案：Markdown + Git（351 个提交）+ 可丢的 SQLite FTS 索引 + 自定义 merge driver，由 `task-manager` 技能驱动，agent 干活时自己维护。Continuo 再造一个任务领域，就是第二个真源（my-hub PRODUCT 明确反对）。② Continuo 能做的是让它跟着人走：`task-manager` 技能由 Continuo 当普通技能分发；`~/.task` 登记成布局里的附属仓，恢复时核对目录和远端身份后克隆，merge driver 按 ID 在本机映射到受信任的程序、确认后注册；同步页显示附属仓的未推送数和积压天数。Continuo **不解析任务内容**，不提供任务编辑，不代推送附属仓 |

附属仓机制是通用的，不只给任务用。以后 `my-profile-*` 这类还没迁进来的仓库，也可以先挂成附属仓过渡。

关于前辈项目怎么收尾：

- my-core、my-profile-work、my-profile-personal 的内容，在 M1 导入后成为 `continuo-home` 的一部分。
- my-hub 退役：M1 三家一起接管后，停用 `me sync`（8.2）。
- my-skills 的 `link-skills` / `link-rules` 在 M1 接管后停用；org 技能仓按「自有 / vendor」导入，第三方技能存快照（6.9）。
- 所有旧仓库只停用、不删除，过一段时间再归档。

---

## 10. 0.7 旧库迁移：单向、可选、从只读快照开始（吸收 Codex 版，按审查更正）

**0.7 的本地库是什么样**（按 `docs/markdown-source.md` 核实）：

- **本机 vault 是明文。**
  - 各类内容目录（`identities/`、`prompts/`、`references/`、`presets/`、`workspaces/`、`capabilities/`、`mcps/` 等）里，是带 JSON 头部的 Markdown。
  - `.continuo/history/<revision>.md`：不可变的版本，包括删除版本。
  - `.continuo/history.json`：版本校验和提交清单。
  - `.continuo/working.json`：编辑文件和基准版本的对应关系。
  - `.continuo/skill-blobs`：完整技能包的原始字节。
- **旧的 32 字节密钥只加密远端。** 它用来加密远端 `continuo-sync` 分支上的事件；读本机 vault 不需要它。
- **本机状态不迁移。** `local-state.json`、原生投递 journal、SQLite 里含路径、备份正文和密钥位置。
- **不能用 `Store::open` 读。** 它打开旧目录时会升级、写历史、写索引。

**Air 上的数据在哪：未核实。** 任务说明写的是 `~/.continuo`；`docs/delivery.md` 记录 Air 开发版 App 通过 `CONTINUO_DATA_DIR` 使用另一个数据目录。迁移器不猜，让用户指定快照路径。

**迁移路径：**

1. **用户自己先做一份只读快照。** 把实际的数据目录复制或打包到别处，去掉写权限。迁移器只读快照，**不碰原目录**。
2. **迁移器离线解析快照：**
   - 用 `history.json` 和 `history/` 还原每个对象的因果版本；
   - 用 `working.json` 找出**还没进历史的编辑**（工作文件比基准新的），单独列出，让用户决定要不要带；
   - 用 `skill-blobs` 按管理记录还原完整技能包。
3. **先整理。**
   - 某个对象有多个 head（并发版本）时，先让用户选定一个。
   - 删除版本（tombstone）对应的对象，默认不迁移，列出来，可以勾选恢复。
4. **预览映射**，按 3.3 的表：
   - 身份 → 人格组合 + 常驻文字；预设 → 组合；提示词 → 文字；References → 按需文字；
   - 纯文本 capability → 文字；带包的 capability / Skill → 技能；MCP → 连接；
   - 工作区 → 可选的项目补充；任务、会话 → 不迁移。

   预览里列出展开关系、缺失的技能包、疑似密钥（按 7.4 逐项选）、和现有新库内容的冲突。
5. **确认后，在新库里生成一个经过审核的提交**：`import: from 0.7 snapshot`。
6. **旧东西留在旧库，新仓从这次审核开始。**
   - 旧事件历史、删除记录、任务、会话都留在旧库。
   - **不把过去整段密文历史解开放进新仓历史。** 只有用户明确要求从旧远端读时，才需要旧密钥；解出来的内容也只进这次审核。
   - 新仓是另一个私有仓库，不是旧仓库的另一个分支，免得把旧密文一起发布出去。
7. **新旧客户端不共写同一份数据。** 迁移失败或不满意，可以继续用 0.7，因为旧目录没被动过。

**排期**：M2，在 Air 上做。迁移器是一个只读快照的独立模块（`legacy/`），0.7 的事件存储代码不留在主运行路径里。

---

## 11. 现有代码改造清单

行数用 `wc -l` 统计。工作量按「铲屎官指挥 agent 开发、单人」估算，单位是人日，只是量级参考。

### 11.1 `crates/continuo-core/src`（共 15,299 行）

| 文件 / 模块 | 行数 | 处理 | 说明 | 工作量 |
|---|---|---|---|---|
| `adapters/mcp.rs` | 271 | **保留改造** | Claude JSON / Codex TOML / Hermes YAML 的 MCP 编解码，并进变换库（`json_pointer_merge` / `toml_table_merge` / `yaml_block_merge`） | 1 |
| `mcp/install.rs` | 738 | **保留改造** | 有价值的部分并进统一写入器：保留未知字段、`toml_edit` 保格式、拒绝软链和硬链、同目录临时文件 + fsync + rename、外部修改检测、MCP 隐值。实例 / 所有权状态机删掉 | 2 |
| `native.rs` | 1,565 | **保留改造** | 有价值的部分并进统一写入器：标记区块替换、写前 journal（保留现有「先写日志、再写文件」的顺序）、备份、回滚、中断恢复、外部修改拒绝覆盖。target / bundle / refresh / reconcile 逻辑删掉，预计剩 500 行左右 | 3 |
| `skill.rs` | 1,156 | **保留改造** | 留下精确 ref 浅 fetch + `git archive`、包路径/大小/摘要/执行位校验、ZIP 防穿越，作为 `vendor` 模块（快照导入、从来源更新）。blob 存储、加密包同步、版本管理删掉 | 2 |
| `composition.rs` | 226 | **重写** | 「常驻 + 按需索引」的概念保留，改写成组合解析器：三层合并、装载方式、去重、冲突、依赖、预算统计 | 3 |
| `api.rs` | 1,329 | **重写**（模式保留） | 保留 `Service::call`、操作目录、读 / 写 / 网络 / 管理权限标记、`{api_version, ok, data|error}` 包裹格式；新增「需本机交互确认」标记；操作从约 122 个收到约 45 个（见下） | 2 |
| `mcp/mod.rs` | 514 | **重写** | 新的 MCP 规范模型（`x.<agent>`、密钥引用、变量、逐项参数），部分字段校验可以沿用 | 1.5 |
| `adapters.rs` | 858 | **重写** | 换成 `adapter/` 框架：trait、清单加载、`[[variants]]`、`Plan/FileOp`、共享根规划、插件信任 | 5 |
| `model.rs` | 219 | **重写** | 新实体：Note / Skill / Mcp / Set / Layout / Secret / Recipient | 1 |
| `crypto.rs` | 199 | **重写** | 换成 age：设备收件人、恢复钥匙（私钥另用口令加密）、名单代数。旧 ChaCha20 解码只在迁移器里作为可选项保留，读旧远端时才用；本机 vault 是明文，不需要它 | 1.5 |
| `sync/control.rs` | 346 | **部分保留** | 受限 git 子进程（输出上限、超时、取消、进程组清理）留给新的 Git 同步；作业状态机删掉 | 0.5 |
| `lib.rs`、`filesystem.rs` | 129 | 保留 | 错误类型、只读目录浏览；`default_data_dir` 改成新目录和新环境变量 | — |
| `store.rs`、`markdown.rs`、`sync.rs` | 1,835 | **删除**（主运行路径） | 事件存储、JSON 头部 Markdown、加密事件同步，由「明文文件树 + Git」代替。迁移器需要的只读解析（JSON 头部 Markdown、`history.json`、`working.json`、`skill-blobs`）挪进 `legacy/` 迁移模块，不经过 `Store::open` | 0.5 |
| `process.rs`、`deployment.rs` | 964 | **删除** | 模拟程序生命周期、受管 home，属于 harness | 0.2 |
| `session.rs`、`task.rs` | 999 | **删除** | 见第 9 节（`capability.rs` 里对 `task::reference` 的调用随 `capability.rs` 一起删） | 0.2 |
| `workspace.rs`、`workspace/projects.rs` | 1,704 | **删除** | 虚拟工作区、源码查找和克隆，属于 harness | 0.2 |
| `identity.rs`、`identity_scope.rs`、`capability.rs` | 955 | **删除** | 由组合和技能代替 | 0.2 |
| `skill_scope.rs`、`mcp/scope.rs` | 951 | **删除** | 安装视图的逻辑并入适配器的 import / drift。Hermes 分类目录、扫描上限这些规则可以参考 | 0.2 |
| `mcp/probe.rs` | 341 | **删除** | 会执行外部命令，属于 harness 边界。以后做 doctor 只做静态检查 | 0.1 |

合计：删除约 **8,300 行（54%）**；保留改造的约 7,000 行，改造完预计剩 3,000 行左右。

**新操作目录**，约 45 个，CLI、MCP、App、Web 共用：

| 分组 | 操作 |
|---|---|
| 知识库 | `library.list / read / write / delete / rename_id`，`compose.preview`（解析某个落点的组合 + 影响面 + 预算），`vendor.preview_add`，`vendor.add`★，`vendor.preview_update`，`vendor.update`★ |
| 本机 | `local.scan / status / plan / apply / rollback / reclaim / takeover`（三家整体，含预览和整体退回） |
| 导入 | `import.preview / commit` |
| 布局 | `layout.list / select / preview_switch / save_from_local` |
| 同步 | `sync.status / check / run / held`（等确认清单）`/ decide`（接受 / 暂缓 / 撤销）`/ undo_apply / resolve` |
| 密钥与设备 | `secret.list`（只列名字）`/ set / forget / publish`，`device.list / request / approve`★ `/ confirm_recipient`★ `/ revoke`，`recovery.create`★，`secret.grant`★，`merge_driver.register`★ |
| 插件 | `adapter.list / install`★ `/ trust`★ |
| 迁移 | `migrate07.preview / commit` |

★ 表示整个操作都必须本机交互确认。另外，任何操作只要实际计划里含高风险效果（7.6），服务层都会要求本机确认，例如 `local.apply`、`local.takeover`、`layout.select`、`sync.decide`、`sync.undo_apply`、`device.revoke`。MCP、后台和非交互 CLI 只能拿到 `needs_local_confirmation`。

### 11.2 其他 crate 和应用

| 位置 | 行数 | 处理 | 说明 |
|---|---|---|---|
| `crates/continuo-client`（本机 / SSH 执行管理 + 探测） | 1,247 | **删除整个 crate** | harness。要先改接下面两处再删 |
| `crates/continuo-cli/src/bridge.rs` | 146 | **重写** | 它是 MCP 接口适配，底下是 `continuo_client::Manager`（本机 / SSH）。改成只服务本机 `Service`，或并进 `mcp.rs`；保留 1 MiB 帧上限、取消响应等有效部分 |
| `apps/desktop/src-tauri/src/main.rs` | — | **改** | 现在 `use continuo_client::Manager as ExecutionManager`；改成持有本机 `Service`，去掉 `connection_control` |
| `apps/desktop/web/mcp-client.mjs`、`server.mjs` | 162 + 330 | **保留** | Web 桥接链路「普通浏览器 → 只监听 127.0.0.1 的 HTTP → 子进程 `continuo bridge` → Service」不变；`server.mjs` 的一次性 token、Origin / Host 检查、不开 CORS 都保留；去掉主机切换相关路由 |
| `crates/continuo-cli/src/main.rs` | 190 | **重写命令面** | `init / join / scan / import / apply / rollback / reclaim / status / sync / layout / secret / device / adapter / migrate07` |
| `crates/continuo-cli/src/mcp.rs` | 206 | **保留** | 换行分隔 JSON-RPC stdio、stdout 只放协议消息；工具列表换成新的操作目录 |
| `crates/continuo-core/tests` | 6,777 | **大部分删除** | 已删模块的测试一并删掉；保留「临时目录 + 临时 bare Git」的测试方式，沿用 `identity_native.rs`、`mcp_installations.rs`、`skills.rs`、`sync_recovery.rs` 里仍有效的断言；新写适配器契约测试、写入器幂等 / 回滚 / 中断测试、组合解析测试、提交前 / 推送前检查和污染隔离测试、隔离区合并和分级自动应用测试、三家整体接管和回滚测试、age 恢复钥匙 / 配对 / 收件人确认 / 名单代数测试 |
| `apps/desktop/src-tauri`、Vite / tsconfig | — | **保留** | 壳子不变 |
| `apps/desktop/src` 的 `ui.tsx`、`useUnsavedChanges`、`useDiscardConfirmation`、`SourceFile`、`AgentBrand`、`DirectoryPicker` | — | **保留** | 通用组件；未知插件沿用 `AgentBrand` 的通用图标 |
| `apps/desktop/src` 的 `TaskWorkspace`（含 3,327 行测试）、`SessionWorkspace`、`ManagedWorkspace`、`VirtualWorkspace`、`ProjectSetup`、`ExecutionHosts`（含测试）、`IdentityCenter`、`IdentityInstallations`、`IdentityWorkspace`、`CapabilityWorkspace`、`AgentSettings` | 约 1 万 | **删除** | 迁出其中仍有效的权限、中断、陈旧请求和草稿测试 |
| `apps/desktop/src` 的 `McpWorkspace`、`McpInstallations`、`SkillScopes`、`SyncWorkspace` | 约 3,300 | **重写**（组件可借用） | 并进三页 |
| `main.tsx`、`Navigation.tsx`、`api.ts` | — | **重写** | 三页（知识库 / 本机应用 / 同步）+ 两个首次入口向导；去掉硬编码的三家选项，从适配器注册表取 |
| `docs/` | — | **归档 + 重写** | 0.7 的 `product.md`、`sync.md` 已挪到 `docs/archive/0.7/`，新写 v2 版；其余 0.7 文档暂留作参考，随里程碑替换；以后补 `format.md`（仓库格式规范）、`adapters.md`（清单规范） |
| `AGENTS.md` | — | **已改** | 见本次改动 |

### 11.3 工作量汇总（修订，含第三轮拍板）

**估算依据：**

- **单位和口径。** 单位是人日，口径是铲屎官指挥 agent 写代码，含隔离测试（临时 HOME、临时 bare Git）和 App / CLI 联调；不含外部安全审计、签名公证、跨平台。
- **怎么估的。** 按工作项逐项估（下表），每项都考虑了能复用的现有代码：
  - MCP 编解码；
  - 标记区块和写前日志（`native.rs`）；
  - 受限 git 子进程（`sync/control.rs`）；
  - Skill 精确拉取（`skill.rs`）；
  - Web 桥接和 UI 组件。
- **M1 为什么比上一版多。** 上一版 M1 是 47 人日。多出来的部分，来自交叉审查补的硬要求：
  - 隔离区合并，加上活跃工作树受控前进；
  - 提交前检查，加上污染隔离；
  - 恢复钥匙、名单代数、整文件加密的完整生命周期；
  - 放行绑定提前到 M1；
  - 按物理资源规划、可见范围确认、宿主侧脱敏；
  - 稳定落点 ID 和布局切换预览；
  - 失败场景测试：中断、离线并发、撤销后的离线设备。
- **第三轮拍板又加了约 7 人日。** M1：三家整体接管 +2，第三方快照 +1（原来的 vendor 锁定 1 扩成 2），分级自动应用 +3；M2：双机验证自动应用的边界情况 +1。
- **Codex 第二轮审查的约束暂不加天数。** 这些约束是生效清单、按效果分级、确认绑定、按资源冻结、事务日志覆盖工作树切换、片段级撤回、按逻辑条目判双改、快照分块，主要落在已有的分级、冻结、写入器、接管这几项里，会把 M1 推向区间上沿。第 4 周重估时，重点看冻结、跨文件恢复和接管演练的耗时。
- **交叉核对。** Codex 独立估的是 M1 60–69、合计 102–122，那是第三轮拍板之前；本版不算第三轮时是 M1 60–72、合计 98–121，量级一致。
- **为什么没拿 0.7 当基准。** 0.7 的提交是批量提交（15 个提交只落在 2 个日期上），推不出真实开发速度。
- **区间怎么定。** 低值是复用顺利、契约测试一次通过；高值是 Keychain / age 集成或三家格式实测时有返工。
- **这是没经过实现验证的估算。** M1 第 4 周左右 CLI 链路打通时，应该按实际进度重估一次。

| 阶段 | 工作项（人日） | 小计 | 区间 |
|---|---|---|---|
| M0 | 冻结 0.7（打 tag `v0.7-archive`），定稿仓库格式规范和样例库 2 | 2 | 2 |
| M1 | 仓库格式 + 组合解析（完整引用比较、冲突样例）4、统一写入器（写前日志、回读、回执、中断恢复）4、适配器框架（清单、variants、Plan、按物理资源规划、可见范围确认、宿主侧脱敏）6、三家清单和契约样例 6、导入流水线 5、三方漂移和收回 4、Git（隔离区合并、活跃工作树受控前进、提交前和推送前检查、污染隔离、拉取校验）8、密钥（设备钥匙、恢复钥匙、名单代数和串行发布、整文件加密生命周期）6、密钥放行绑定 2、布局（稳定落点 ID、基本选择、切换预览）2、第三方技能（锁来源 + 存快照、体积上限、许可记录、按快照安装）2、三家整体接管（全部落点一次备份和预览、一次确认、事务写入和整体回滚、停用旧工具入口）2、拉取后分级应用（风险分级、冻结、自动应用记录和一键撤回、通知列表、launchd 模板）3、操作目录 + CLI + MCP + Tauri / Web 改接本机服务 4、**App 三页 + 两个入口向导 + 联调 11**、失败场景测试和端到端联调 3 | 72 | 66–78 |
| M2 | 配对 / 撤销 / 收件人确认 4、按布局恢复 + 本机差异 + 另存布局 3、附属仓（驱动 ID 映射、目录和远端核对）3、第三方技能从来源更新（隔离区拉取、差异、确认替换）2、0.7 迁移器（按真实格式：history、working、skill-blobs，未入历史的编辑、并发、删除）5、双机验证（含撤销后离线设备、自动应用的边界情况）4 | 21 | 19–25 |
| M3 | OpenCode / Antigravity / Cursor 清单 5、子进程协议（含完全信任的确认流程）3、契约测试工具 3、项目补充组合（含已有规则和跟踪状态检查）4、插件管理界面 2 | 17 | 15–20 |
| 清理 | 删代码、归档文档 | 3 | 3 |
| **合计** | — | **约 115** | **105–128** |

| 版本 | 合计（人日） | M1（人日） |
|---|---|---|
| Claude 初稿（M1 只做 CLI） | 74 | 33 |
| 合稿第一版（App 进 M1） | 82 | 47 |
| Codex 独立审查估算 | 102–122 | 60–69 |
| 交叉审查修订版 | 约 108（98–121） | 约 66（60–72） |
| **本版（加第三轮拍板）** | **约 115（105–128）** | **约 72（66–78）** |

---

## 12. 分阶段路线图

日历时间取决于并行度；单人连续做，按每周 5 人日折算。

| 里程碑 | 目标 | 退出标准 | 人日 / 折合 |
|---|---|---|---|
| **M0 定格式** | 冻结 0.7；仓库格式规范 v1 定稿 | 铲屎官认可第 5 节的格式样例（条目、组合、布局、local.toml） | 2 / 约半周 |
| **M1 Mini 自用：App + CLI，三家一起接管，一处改、七处对齐** | 三页 App（含 Web）+ CLI + MCP，同一个 `Service::call`。适配 Claude Code、Codex、Hermes，**三家都用声明式清单 + 内置变换实现**，先吃自己的插件机制。组合：共用 / 工作 / 个人。布局 `mini-daily` 和基本的布局选择。技能默认软链，加隔离区合并和分级自动应用（7.6）；第三方技能存快照（6.9）。密钥：设备钥匙 + 恢复钥匙 + 整文件加密 + 放行绑定。提交前和推送前检查。推到私有 GitHub | ① 三家一次接管：my-hub 的 7 个注入落点和 my-skills 管的技能链接（含第三方技能）都由 Continuo 生成，`me sync`、`link-skills`、`link-rules` 停用；接管预览一次确认；在隔离 HOME 里模拟其中一家写入失败，三家都回到接管前，字节一致；`~/.task` 的 merge driver 不受影响；第三方技能全部有快照，没有「未完成导入」；② App 里改一条共用规则，影响面显示正好 5 处，工作人格 3 处，应用后只改了这些文件；③ 第二次应用零写入；④ 受管段手改可以收回；共享资源不丢东西；扩大可见范围必须确认；⑤ 每个落点都验证过回滚，包括写到一半中断后的恢复；⑥ 两个隔离 HOME 经临时 bare Git：A 导入推送，**B 只凭仓库和恢复口令在全新 HOME 恢复**。离线「一边删一边改」能合并处理。需确认的变化在批准前，不改变 agent 能读到的技能内容；⑦ GitHub 上能直接读到明文文字和技能。提交前和推送前检查都扫不到 token，假密钥不进任何提交和日志；⑧ 改掉 MCP 地址后，不经本机确认不会把 token 写进去；⑨ CLI 和 App 做同一件事，结果一致；⑩ 两个隔离 HOME 都设成「仅文字」：A 改一段规则正文，B 在下一轮 fetch 后自动应用、可一键撤回；A 改技能脚本或 MCP 命令，B 只冻结不写，确认后才生效；B 撤回后 A 再改同一条，B 转为先问；⑪ 隔离 HOME 演练：工作树已前进但回执写失败、连续两轮冻结、整批退回时遇到外改，都能回到一致状态（7.6 验收用例） | 72（66–78）/ 约 14–16 周（**第 4 周左右先打通 CLI 链路内测，并按实际进度重估**：导入 → 应用 → 回滚 → 推送，再接 App） |
| **M2 Air 一键恢复** | 配对、撤销、收件人确认；选布局恢复 + 本机差异 + 另存布局；第三方技能从来源更新；附属仓（`~/.task`）；0.7 迁移器 | ① 在 Air 上用临时 HOME 或新用户账号，选一组布局从零恢复到可用，10 分钟以内（不含 agent 登录）；② Mini 批准 Air 配对，配对码绑定库 ID 和请求号。被撤销的设备解不开新值；**撤销期间离线的设备上线后，不会把新值加密给被撤销的设备**；③ 迁移器对 Air 旧数据的**快照副本**（路径由用户指定）产出一次审核过的首提交，正确处理没进历史的编辑、并发版本和删除，原目录没被动过；④ Mini 和 Air 互改互同步各一轮，冲突能处理；⑤ 离线超过 7 天的设备上线，先出汇总、点一次才应用文字部分；自动应用中途失败时整体回到应用前 | 21（19–25）/ 约 4–5 周 |
| **M3 插件生态 + 项目补充** | OpenCode、Antigravity、Cursor 三份清单；子进程适配器协议；契约测试工具；项目补充组合；插件管理界面 | ① 不重编译核心、不改 UI，就能新增、停用、回退一家 agent；② 6 家都有契约测试；③ 缺插件时知识还在，原生文件不受影响；④ 项目补充只写被 git 忽略、并且不会遮蔽项目原有指令的本机文件，做不到就跳过 | 17（15–20）/ 约 3–4 周 |
| 之后 | 第 15 节「以后加固」；子 agent / 命令类内容（Claude `agents/`、OpenCode `agent/`、Antigravity `agents/`）；手动文字映射到原生命令；「原生透传」（按家原样同步 hooks 片段等）；受限 WASM 转换器；Windows | — | — |

**M1 怎么兼顾「先证明模型」和「就要 App」：**

- 内部先打通 CLI 链路，用 agent 跑契约测试和真实导入。
- App 和 CLI 一起验收。
- App 只做三页和两个向导，不做六个领域表单。

---

## 13. 风险

| 风险 | 说明 | 应对 |
|---|---|---|
| 各家配置格式变得快 | 本机就看到三次迁移：OpenCode 的 MCP 从 `mcp.<名>` 变成 `mcp.servers.<名>`；Codex 的 skills 从 `~/.codex/skills` 变成 `~/.agents/skills`；Antigravity 迁到 `~/.gemini/config/`（目录里有 `.migrated` 标记） | 清单里按版本分支；低于试过的最低版本、跨大版本、认不出版本的进只读模式，中间的照常写，比试过的新时说明一句（6.2）；每家附契约样例，CI 跑；格式变了只改清单 |
| 和其他管理者抢同一个目录 | Orca 往 `~/.agents/skills` 写，`npx skills` 有 `.skill-lock.json`，Hermes curator 会自己生成和归档技能，Cursor 和 Codex 有内置技能目录，Claude 插件有自己的缓存 | 所有权按「实际路径 + 区块或键」记录，不在记录里的一律不碰；导入时标「别人管」；同名冲突就停下来问，不覆盖 |
| 共享资源扩大可见范围 | OpenCode 会同时读 `~/.claude/skills`、`~/.agents/skills` 和自己的目录；人格专属的技能或 MCP 落到共享资源上，别的人格也能发现和调用 | 按物理资源规划（6.4）；扩大可见范围默认不写、必须确认；做不到隔离就分根或跳过；`status` 报告同名重复 |
| 拉取的改动经软链立刻生效 | 软链指向的工作树一合并，脚本就可能被替换，agent 可能读到冲突标记 | 隔离区合并和校验；只有纯文字自动放行，要确认的技能先冻结成旧版本副本，再前进活跃工作树（6.7、7.6）；技能回滚走 Git 恢复内容 |
| 密钥漏进明文仓库 | 文字里随手写的 token、技能脚本里的明文密钥（铲屎官的交付习惯） | 提交前、推送前两道检查；污染的未推送历史隔离后重建；私有仓是硬要求；扫描器不能保证 100%，界面和文档里说清楚 |
| 撤销后被离线设备重新泄露 | A 撤销 B 时 C 离线，C 仍按旧名单加密新值 | 名单代数、离线密钥草稿只留本机、发布串行、旧代数的未推送提交丢弃重建（7.4） |
| 收件人名单或密文被篡改 | 有推送权限的人往 `recipients.toml` 塞公钥，或者替换某个密文 | 收件人变化必须本机确认（7.4）；密钥放行绑定（7.5）；签名名单放第 15 节 |
| 恢复口令和钥匙全丢 | 加密的文字和技能包无法找回 | 整文件加密只作例外；初始化时强制回输验证口令；界面写明后果 |
| 工作知识明文进个人 GitHub | `work-domain` 这类内容涉及公司内部系统架构 | 已拍板默认明文；整文件加密作为例外；合规由铲屎官自己判断；需要真正的保密边界时，拆库（第 15 节） |
| 软链让 agent 直接改仓库 | 默认软链模式下，agent（或 Hermes curator）改技能就是改活跃工作树 | 从不自动提交外部改动；同步页「待审的源文件改动」；提交前检查只认审过的字节；按 agent / 落点切成副本 |
| 有的 agent 不跟随软链 | 各家是否跟随：未核实 | M1 契约测试实测；不跟随的那家默认用副本 |
| 子进程插件权限过大 | 按哈希信任不限制它的系统权限 | 第一方全部用声明式清单；子进程插件安装时写明「完全信任」并要本机确认；进程隔离放第 15 节 |
| 项目补充遮蔽项目原有指令 | Codex 同层的 `AGENTS.override.md` 优先于 `AGENTS.md`（转引 Codex 审查所引官方文档，本次未打开核实）；`.git/info/exclude` 保护不了已被跟踪的文件 | M3 先查已有规则和 Git 跟踪状态，会遮蔽或文件已被跟踪就跳过 |
| 误碰 0.7 的真实数据 | 0.7 默认数据目录是 `~/.continuo`，也可能被 `CONTINUO_DATA_DIR` 改到别处；Air 实际目录未核实 | v2 换目录、不读 `CONTINUO_DATA_DIR`；迁移器只读用户指定的快照；测试一律用临时目录 |
| 后台 git 卡在认证弹窗 | macOS Keychain 弹窗 | 统一注入 `GIT_ASKPASS` 和 `GIT_TERMINAL_PROMPT=0`；认证失败就报错退出，不等待 |
| 工期超出 | App 进 M1、交叉审查补的硬要求、第三轮拍板（整体接管、第三方快照、分级自动应用），让 M1 从 47 人日涨到约 72 人日（66–78） | App 只做三页 + 两向导；第 4 周先打通 CLI 链路并重估；编解码、写入器、Skill 拉取、Web 桥接、UI 组件尽量复用；0.7 打 tag 保留 |
| 常驻上下文膨胀 | 组合拼接后常驻内容可能超预算（Antigravity 规则总预算 2 万 token） | 影响面里显示常驻和索引字符数、token 估算；超了建议改成按需 |
| 撤销设备不彻底 | Git 历史里还有旧密文，被撤设备本地有明文 | 撤销时引导用户去服务方轮换 token，列出这台设备见过的密钥 |
| 一次接管三家，影响面大 | 写入器的缺陷或某家格式解析错误，会同时波及三家；my-hub 最复杂的几处注入（Codex 的 `developer_instructions`、Hermes `SOUL.md` 的内联块）要一次做对；旧工具可能在切换中途或之后写回 | 接管前完整备份和完整预览；先在真实 HOME 上只读演练；一个事务写入，任一家失败整体回滚；接管后保留一键整体退回；检测到旧标记被写回就报警并暂停；开发期用仿照 my-hub 布局造的假配置做契约测试（8.2） |
| 自动应用把错误或恶意的文字直接写进 agent | 文字也能让 agent 去执行命令（提示注入）。另一台设备上的误操作，或者任何有推送权限的人，改一段规则正文就会自动生效 | 私有仓是硬要求；只有纯文字自动，脚本、MCP、凭据去向永远要确认；每次都有记录、可一键撤回、事后通知；每台设备可以调成「关闭」；首次启用时说明信任范围；关键词提示不当成安全保证（7.6） |
| 冻结后其他入口仍读到新脚本 | MCP 命令、merge driver 可能直接引用技能脚本，只换技能链接挡不住 | 冻结前按真实路径列出全部受管读者；执行入口指向已批准的固定副本，使用前核对哈希；隔不开就不推进活跃工作树（7.6） |
| 冲突让整批同步停下 | 两台设备改了同一条目时合并做不完，本机积压推不出去，其余改动也暂不应用 | 5 分钟 fetch + 30 秒推送让冲突窗口很小；同步页醒目显示积压和冲突；解决后一起合并、推送（7.6） |
| 冻结状态让人看不懂 | 冻结后，同一台机器上「仓库里的版本」和「agent 看到的版本」不一样 | 同步页「等确认」逐项列出；落点状态单独标「冻结中」；`status` 同样显示 |
| 第三方快照让仓库变大 | 快照存进私有仓，克隆变慢 | 单个快照 10 MB 警告、合计 200 MB 提示；大文件分块存储；不会退回只存来源（6.9） |

---

## 14. 已决定

### 14.1 2026-12-18（四条）

1. **核心只做三层**：个人知识 → 适配器双向翻译 → 跨设备同步。harness 功能全砍，包括托管进程、模拟运行、启动和恢复参数、SSH 执行主机、虚拟工作区。
2. **同步真源是私有 Git 仓库里的明文文件树**，只有敏感项加密。
3. **可以读本机 agent 配置做一键导入**，但不读会话历史。本方案顺带扩展成「也不读 agent 自动记忆」。
4. **适配器插件化，不限家数。** 本方案用「声明式清单为主」来落实，代码型插件要每台设备显式信任。

### 14.2 2026-12-21（五条）

1. **M1 就要 App。**
   - 主导航只留「知识库 / 本机应用 / 同步」三页。首次打开只有「从这台电脑导入」和「从私有仓恢复」两个入口。
   - CLI 和 MCP 仍是一等入口。App 和 CLI 走同一个 `Service::call`。
   - 里程碑和工作量已按此重排（第 11、12 节）。
2. **设备布局进同步仓库，而且可以有多组。**
   - 布局是带名字的配置，例如 `mini-daily`、`air-light`、`claude-only`。每组写明：启用哪些 agent，每个落点用哪份组合，本机变量。
   - 新电脑任选一组照着恢复，再按本机情况补差异。
   - 布局里不放密钥和绝对路径。私钥位置、临时停用这类纯本机的东西，放在本机的 `local.toml`。
3. **技能默认软链指回仓库工作区**，按 agent 或按落点可以切换成生成副本。
4. **密钥先用简版。**
   - 任一已信任设备核对配对码后批准新设备，再加一个恢复口令。
   - 签名设备名单、单一管理端写进「以后加固」，不进 M1 / M2。
5. **工作业务知识可以明文进个人私有仓。** 另提供整文件加密开关：整文件加密的内容不能 diff、不能自动合并，只作为例外。

**12-21 同时定下、要从 Codex 版吸收的内容**，已经并进正文：

- **内容分类和组合**（3.2）：常驻、按需、手动写在引用上；组合不嵌套，固定为共用 + 人格 + 可选项目补充。
- **推送前检查和拉取校验**（7.2）。
- **0.7 旧库的单向、可选迁移器**（第 10 节）。
- **安全边界**（7.5）：「解密成功不等于授权把值交给新程序」、本机交互确认、数据仓不能运行插件等。

**合稿时按两版原稿和对比结论采用的默认**。这些没有单独拍板，有异议可以改：

- 收件人变化要本机确认；
- 携带的适配器要每台设备确认安装；
- 导入时密钥默认「加密同步」，可以逐项改成「只留本机」；
- Antigravity 默认写成整包插件，M3 实测后再定；
- 项目补充只写被 git 忽略的本机文件；
- v2 本机目录改用 `~/.config/continuo/`，避开 0.7 的 `~/.continuo`。

**按 Codex 交叉审查补的实现约束**见附录 D，包括：恢复钥匙、名单代数和串行发布、隔离区合并、提交前检查、写前日志、驱动 ID、按物理资源规划。这些都在两轮拍板之下，没有改动任何一条拍板。

### 14.3 2026-12-21 第三轮（三条，原第 16 节的待定问题）

1. **接管：三家一起接。**
   - M1 在 Mini 上一次接管 Claude Code、Codex、Hermes 三家，不分批。
   - 接管前对全部落点做完整备份和预览，一次确认整体切换；任一家失败，整体回到接管前。
   - 接管后停用 my-hub 的 `me sync` 和 my-skills 的 `link-skills`、`link-rules`。旧仓库只停用、不删除（8.2）。
2. **第三方技能：来源和快照都存。**
   - 默认既记来源（仓库、commit、子目录、内容哈希），也把快照存进私有仓 `vendor/<名>/`。新机器优先用快照恢复。
   - 更新时从来源拉新版本、生成差异，确认后替换快照。
   - 许可只做记录和提醒：铲屎官的判断是私有仓仅个人使用；文档只描述产品行为，不下「是否构成再分发」的法律结论，许可不明时显著标记。将来要公开或共享仓库时再拦。
   - 一律来源加快照都存，大快照只警告、不降级（6.9）。
3. **拉到别的设备的改动后怎么应用：按风险分三级。** 这一条铲屎官交给协调方决定。
   - 纯文字变化默认自动应用，每次有记录、可一键撤回、事后通知。
   - 本机手改过或两边都改了，先停下来问。
   - 能执行代码或改变凭据去向的，永远要确认。
   - 每台设备可以调成「关闭」或「仅文字」（默认），不提供「全部自动」。
   - 节奏：App 打开时每 5 分钟 fetch 一次；本地保存后防抖约 30 秒，自动提交并推送；CLI 用 `continuo sync`；不内置守护进程，提供可选的 launchd 模板（7.6）。

---

## 15. 以后加固（不进 M1 / M2）

下面主要是 Codex 版的安全设计，按 12-21 拍板第 4 条放到这里：

1. **签名设备名单 + 单一管理端。**
   - 管理端用独立的 Ed25519 密钥给设备名单签名，名单带「代数」，每次变更加一。只有管理端能批准设备，普通仓库写权限不能增加收件人。
   - 设备签名绑定：库 ID、条目 ID、名单代数、项版本、密文摘要。敏感项删除也要签名。
   - 每台设备在本机钉住：名单签名公钥、已知代数、可信提交。验签失败、代数回退、未经确认的删除或替换，都会冻结敏感项。
   - 可以根治 7.4 里说的「替换密文」问题。
2. **离线恢复包**：包括恢复私钥、名单签名密钥、库 ID、核对用的指纹。用 age 口令模式加密后离线保存，替代简版的「恢复口令」。
3. **PQ 收件人**：等 age 库支持同类的后量子收件人时启用，不自己实现算法。
4. **更严的默认**：默认只同步密钥引用，逐项选择才加密同步。
5. **拆成两个库**：工作库和个人库各自独立，读权限分开。这是真正的保密边界，靠人格隐藏做不到。
6. **本机加密备份和日志**：含原文的备份、恢复日志，用本机设备钥匙加密；撤回不会自动复活已撤销的凭据。
7. **远端回放的外部检查点**：首次恢复时，单靠仓库本身没法发现「远端被回放成旧版本」，需要外部检查点。
8. **受限 WASM 转换器**：不给文件、网络、环境变量、进程访问，给第三方代码型适配器用。
9. **子进程插件的进程隔离**：用 macOS 沙箱等机制，限制子进程插件能读写的范围。简版里子进程插件是完全信任（7.5）。
10. **自动应用的内容提示**：文字里新增了命令行、下载链接或新域名时，在通知里额外提示。这只是提示，不是安全保证；执行语法本身已经按 7.6 要确认。
11. **按许可拦截第三方快照**：将来支持公开或共享仓库时启用。简版里许可只记录和提醒（6.9）。

---

## 16. 原待定问题：已全部决定（2026-12-21 第三轮）

原来的三个待定问题，铲屎官 12-21 都定了，详见 14.3。

| 问题 | 原推荐 | 决定 | 写在哪 |
|---|---|---|---|
| 接管节奏 | 先接 Claude Code 一家，跑一周再接另外两家 | **三家一起接**：一次备份和预览、一次确认、任一家失败整体回到接管前；接管后停用 `me sync`、`link-skills`、`link-rules`，旧仓库只停用不删除 | 8.2、12、13 |
| 拉取后是否自动写原生文件 | 默认只提示，可选 `clean-only` | **按风险分三级**：纯文字默认自动应用、可一键撤回；本机手改过或两边都改了就先问；能执行代码或改变凭据去向的永远要确认。每台设备可调成「关闭 / 仅文字」，没有「全部自动」 | 7.6、6.7 |
| 第三方技能只锁来源还是存快照 | 只锁来源，单项可选快照 | **来源和快照都存**：快照进 `vendor/<名>/`，新机器优先用快照；更新时拉新版本、看差异、确认后替换；许可只记录和提醒 | 6.9、5.1 |

**目前没有待定问题。**

---

## 附录 A：核实记录

**仓库内（`1051d4d`）**

- `crates/continuo-core/src/model.rs`：`ACTIVE_KINDS` 9 类 + `KINDS` 含 `device`
- `api.rs`：操作目录约 122 个（统计字符串字面量里的 `x.y` 方法名）
- `adapters.rs`：`AgentAdapter` trait 有 20 多个方法；`Registry::default()` 固定 ClaudeCode / Codex / Hermes
- `markdown.rs::encode`：Markdown 头部是 JSON 格式的事件（revision / parents / device_id / timestamp_ms）
- `crypto.rs`：32 字节密钥文件 + ChaCha20-Poly1305
- `lib.rs::default_data_dir`：默认 `~/.continuo`，可用 `CONTINUO_DATA_DIR` 覆盖（合稿时新核实）
- `crates/continuo-cli/src/bridge.rs`（146 行）：注释是 “MCP interface adapter backed by a local/SSH execution manager”，依赖 `continuo_client::Manager`；`apps/desktop/src-tauri/src/main.rs` 用 `continuo_client::Manager as ExecutionManager`；`apps/desktop/web/mcp-client.mjs` 用子进程启动 `continuo bridge`（合稿时新核实）
  - **更正**：Claude 初稿把 `bridge.rs` 写成「Web 本机桥接，保留」，不准确。它是建在 `continuo-client` 上的 MCP 适配。终稿改成「重写为只服务本机 Service」，Web 桥接链路本身保留。
- `capability.rs` 第 71 行调用 `crate::task::reference`（合稿时新核实）
- `native.rs` 约 950–990 行：先校验文件没变，再把含前后内容的 `native-journal.json` 落盘，然后才逐个写文件，失败时调 `recover`（修订时核实）
- Claude Code 官方文档（Codex 第二轮审查时用 curl 读）：技能正文的 `` !`命令` `` 会在内容交给模型之前执行；技能 frontmatter 有 `allowed-tools`、`hooks` 等字段；`CLAUDE.md` 支持 `@路径` 导入
- 旧工具入口（只读）：my-hub App 的 `/api/sync` 接口调用 `me sync`；`~/my-skills/sync-all` 依次运行 `link-skills --force` 和 `link-rules --force`；`~/my-skills/scripts/link_rules.py` 的 Hermes 目标是 `memories/USER.md`
- `docs/markdown-source.md`：本机 Markdown 和索引是明文（目录 700、文件 600）；完整迁移需要内容目录、`.continuo/history/`、`history.json`、`working.json`；完整技能包的字节在 `.continuo/skill-blobs`（修订时核实）
- `docs/delivery.md`：Air 开发版 App 在 plist 里记录 `CONTINUO_DATA_DIR`，使用一个固定的数据目录（修订时核实；具体路径不抄进本文）
- git 历史：15 个提交，提交日期只落在 2 天（修订时核实）

**外部规范**

- age 规范 <https://age-encryption.org/v1>：「An scrypt stanza, if present, MUST be the only stanza in the header」（修订时用 curl 读原文核实）
- 0.7 文档：`docs/archive/0.7/sync.md`（原 `docs/sync.md`）描述 `continuo-sync` 分支，`manifest / events / blobs` 全部加密
- 各模块行数：`wc -l`，core src 共 15,299 行，`continuo-client` 1,247 行，`continuo-cli` src 542 行（main 190 / mcp 206 / bridge 146），core tests 6,777 行，前端 TS/TSX 共 18,861 行，`web/mcp-client.mjs` 162 行、`web/server.mjs` 330 行

**本机（Mini，2026-12-21；只看目录结构、键名、字段名）**

- 版本：Claude Code 2.1.341、codex-cli 0.177.4、Hermes v0.22.5、OpenCode 1.14.31、cursor-agent 2026.12.15、agy 1.6.0
- Claude Code：
  - `~/.claude` 目录项
  - `settings.json` 的键：enabledPlugins / hooks（16 类事件）/ statusLine / switchModelsOnFlag / theme
  - `~/.claude.json` 顶层 40 多个键（含 oauthAccount、projects 等）；`mcpServers` 两项，字段 type / url / headers
  - `~/.claude/skills` 和 `~/.claude/rules` 的软链目标；两种链接方式：`me-devices`、`me-agents` 整目录软链到 `~/my-core/refs/{devices,agents}`（各有 `SKILL.md` + `references/`）；`me-code-style`、`me-deliverable`、`me-toolchain`、`me-work-domain`、`me-personal-projects` 是实体目录（带 `.my-hub-generated`），只有 `SKILL.md` 软链到单篇 refs（合稿时新核实）
  - `~/my-core/refs/code-style.md` 自带 `name` / `description` frontmatter（只看了头 4 行）
  - `~/.claude-personal` 的 skills、rules 软链回 `~/.claude`
- Codex：
  - `config.toml` 的键（含 mcp_servers 字段、50 条 projects、plugins、hooks）
  - `work.config.toml` / `personal.config.toml` 只有 `developer_instructions`
  - `AGENTS.md` 里的 my-hub 标记块
  - `skills/`（`.system`、`me-*`）
- `~/.agents`：
  - `skills/` 的软链（指向 my-skills、`.skills-vendor/linked/<名>/codex`）
  - `.skill-lock.json` 的字段名
  - Orca 写入的技能
- Hermes：
  - `SOUL.md` 和 `profiles/mambo/SOUL.md` 里的 my-hub 标记块
  - `config.yaml` 顶层键；`mcp_servers` 字段 url / headers / enabled；`skills.*` 子键（含 external_dirs）
  - `skills/` 的特殊文件（`.bundled_manifest`、`.curator_*`）和 37 个软链
  - `profiles/` 下有 mambo、player-engagement-bot
- OpenCode：
  - `opencode.json` 的键（$schema / mcp / plugin / provider）；mcp 字段 command / enabled / environment / type
  - `AGENTS.md` 里的 my-skills 标记块
  - `rules/` 软链、superpowers 插件
- Cursor：
  - `~/.cursor` 目录项；没有 `mcp.json`；`skills-cursor/` 带 `.sync-manifest.json`
  - `cli-config.json` 的键
  - 没有 `~/Library/Application Support/Cursor`，也就是没装 IDE
- Antigravity：
  - `~/.gemini/config/` 下有 mcp_config.json（0 字节）、config.json（键 plugins / sidecars / userSettings）、projects/、`.migrated`
  - 内置文档 `~/.gemini/antigravity/builtin/skills/agy-customizations/`（含 docs/mcp_servers.md、rules.md、skills.md、plugins.md）和 `migrate-agent-settings/SKILL.md`
- 前辈项目：
  - `~/my-hub` 的 README、PRODUCT 全文，DESIGN 的结构
  - `~/my-core` 的 README 和目录（`refs/` 下有 `code-style.md`、`deliverable.md`、`toolchain.md` 和 `agents/`、`devices/` 两个目录）
  - `~/my-skills` 的 SKILL.md、skills.config.example、references/link-defaults.md、rule-targets.md、bundle/rules/manifest.json、skills.external.json
  - `~/my-profile-work/distribution.yaml`
  - dev-prep 规则（`bundle/rules/blocks/dev-prep.md`）：`task_bind.py` 写项目的 `AGENTS.override.md` 和 `CLAUDE.local.md`，并加进 `info/exclude`
- `~/.task`：`.gitattributes` 里的 merge driver、`.git/config` 里的绝对路径 driver、351 个提交、任务文件 frontmatter 的字段结构
- `~/.continuo`：Mini 上不存在。Air 上的 0.7 数据：任务说明说在 `~/.continuo`，`docs/delivery.md` 说开发版用 `CONTINUO_DATA_DIR` 覆盖了目录；本次没有登录 Air 查看
- 我的 `ls` 都限定在上面这些目录，没有扫描其他目录

**刻意没读的**：任何 `.env`、`auth.json`、`.credentials.json`、OAuth token 文件、会话和历史目录的内容、MCP header 的值、任务正文、Air 上的任何文件。

**未核实**：

- Claude Code 用户级 rules 的 `paths` frontmatter 写法（社区说法不一致）
- `CLAUDE_CONFIG_DIR` 实例里 `.claude.json` 的位置
- Codex 全局 `AGENTS.override.md` 的优先规则；Codex 桌面版是否使用 CLI profile
- Hermes `skills.external_dirs` 的加载优先级，以及 curator 会不会往里写
- OpenCode 本机版本属于新版还是旧版配置结构，`OPENCODE_CONFIG` 多实例
- Cursor 用户级 `~/.cursor/skills` 的官方支持；Cursor IDE 的行为（本机没装）
- Antigravity 全局规则的确切文件名；远端 MCP 字段是 `url` 还是 `serverUrl`
- Codex 同层 `AGENTS.override.md` 遮蔽 `AGENTS.md` 的规则（转引 Codex 审查）；Codex profile 文件里能否单独放 MCP
- Air 上 0.7 数据的实际目录
- my-hub 的 `me sync`、my-skills 的 `link-skills` / `link-rules` 平时怎么触发：手动运行、shell 钩子还是定时任务（第三轮修订时记录，接管前要查清）
- 各家技能 frontmatter 里会影响权限的字段全集（例如 Claude Code 的 `allowed-tools`）
- GitHub 对单个文件的大小限制（50 MiB 警告、100 MiB 拒绝，按记忆写，没有打开官方文档）
- Mini 上有没有定时任务触发 `me sync`、`sync-all`、`link-skills`、`link-rules`：按名字在 LaunchAgents 和 crontab 里没搜到，没做完整核实
- 各家 agent 是否都跟随软链
- 项目级 `CLAUDE.local.md` / `AGENTS.override.md` 是否被各家加载
- Air 上 `~/.continuo` 的数据规模和内容
- 其他 Git 托管商的兼容性；`age` crate 与现有工具链、Keychain 的配合
- Codex 版引用的各家官方文档链接，本次没有逐一打开核实

## 附录 B：参考

- 两版原稿和对比：
  - Claude 版：`docs/proposals/core-model-v2-claude.md`（本工作树）
  - Codex 版：同目录 `core-model-v2-codex.md`
  - 两版对比：mambo-continuo 的 `continuo-v2-compare.md`
- 官方 / 内置文档：
  - [OpenCode Skills](https://opencode.ai/docs/skills)
  - [OpenCode MCP servers](https://opencode.ai/docs/mcp-servers)（[V2](https://opencode.ai/v2/docs/mcp-servers/)）
  - [Cursor MCP](https://cursor.com/docs/mcp)
  - [Claude Code memory](https://code.claude.com/docs/en/memory)
  - Antigravity 内置 `agy-customizations` 和 `migrate-agent-settings` 技能（本机文件）
  - Codex 版另引用了 Codex、Hermes、Cursor、Antigravity 的官方文档页（见该稿第 4 节表格），未逐一核实
- 社区资料（只作参考）：
  - [Cursor 论坛：全局 rules 现状](https://forum.cursor.com/t/support-for-cursor-rules-for-global-mdc-rules/144819/10)
  - [Claude Code issue #17204：rules paths 写法](https://github.com/anthropics/claude-code/issues/17204)
  - [rulesync 的 Cursor 集成](https://deepwiki.com/dyoshikawa/rulesync/8.3-cursor-integration)（同类工具「单一真源生成多家规则」，未深入核实）
- 可借鉴的思路（未在本次核实细节）：chezmoi 一类 dotfiles 管理器，按机器区分数据、用 age 加密、模板渲染。Continuo 和它们的区别在于懂 agent 的格式、能双向回收、有组合模型。
- 加密：age 格式和 Rust `age` crate（采用前要核对许可证并登记 `THIRD_PARTY_NOTICES.md`）；Git：[merge-base](https://git-scm.com/docs/git-merge-base)、[push](https://git-scm.com/docs/git-push)。

## 附录 C：和两版原稿相比的主要取舍

| 点 | Claude 初稿 | Codex 版 | 终稿 | 依据 |
|---|---|---|---|---|
| 内容分类 | 规则 / 技能 / MCP / 密钥，常驻与否由类型决定 | 文字 / 技能 / 连接，装载方式写在引用上 | **Codex**：文字 / 技能 / MCP 连接 + 密钥，常驻 / 按需 / 手动写在引用上；按需文字渲染成技能（my-hub 做法） | 12-21 吸收项 |
| 组合 | 人格 `extends` 继承，技能可通配 | 不嵌套：共用 + 人格 + 项目补充 | **Codex**，去掉 `extends` 和通配；完整引用相同才去重 | 12-21 吸收项 + 审查 14 |
| 设备布局 | `devices/<名>.toml` 进仓，每台一份 | 绑定只在本机 | **都不是**：命名布局 `layouts/<名>.toml` 进仓、可多组、和设备分开，绑定有稳定 ID；纯本机的东西在 `local.toml` | 12-21 拍板 2 + 审查 8 |
| 技能装法 | 软链回仓库 | 只生成副本，禁止可写软链 | **默认软链**，按 agent / 落点切副本；拉取先在隔离区合并，按风险分级放行后才前进软链指向的工作树，要确认的技能先冻结（第三轮 3） | 12-21 拍板 3 + 审查 2 |
| 密钥信任 | 任一已信任设备批准 + 恢复口令 | 单一管理端 + 签名名单 + PQ | **Claude 简版**，补上恢复钥匙（按 age 规范）、收件人变化本机确认、名单代数和串行发布、放行绑定；Codex 的签名名单进第 15 节 | 12-21 拍板 4 + 审查 1、3、5 |
| 工作知识 | 明文默认 + 整文件加密 | 需要边界就拆库 | **明文默认 + 整文件加密例外**，补全加密文件的生命周期；拆库进第 15 节 | 12-21 拍板 5 + 审查 4 |
| M1 形态 | 只做 CLI，App 放 M3 | App / Web 三页 | **App + CLI + MCP**，三页两入口 | 12-21 拍板 1 |
| 同步节奏 | 每操作自动提交、定时 fetch、防抖推送 | 默认手动同步，推送前严格把关 | **Claude 的节奏 + Codex 的把关**：提交前和推送前两道检查、拉取隔离校验、远端倒退检测、污染历史隔离重建 | 12-21 吸收项 + 审查 7 |
| 0.7 旧数据 | 打 tag 归档 | 单向可选迁移器 | **Codex 迁移器**，按 0.7 真实的明文本地库格式读快照；v2 换目录 | 12-21 吸收项 + 审查 11 |
| 插件信任 | 仓库 `adapters/` 里的声明式清单直接可用 | 数据仓不能安装或运行插件 | **Codex**：仓库只放携带副本，每台设备确认安装；宿主先脱敏再交插件；子进程插件写明是完全信任 | 吸收安全边界 + 审查 6 |
| 共享资源上的人格专属内容 | 取并集并标出 | 默认不放进更广的范围 | **按物理资源规划**：扩大可见范围默认不写、要确认；不承诺「另一个人格看不到」 | 审查 9 |
| 按路径触发的规则降级 | 当常驻处理 | 不能升为常驻 | **降成按需**，`when` 写成路径条件 | 合稿判断 |
| 任务 | 附属仓：恢复时克隆、注册 merge driver、显示积压 | 只分发技能和路径提示，不复制任务库 | **Claude**（克隆和注册，不解析、不代推送）；merge driver 只按 ID 本机映射 | 对比结论 + 审查 10 |
| Antigravity | 整包写成自有插件 | 分别写各官方落点 | **Claude 默认**，M3 实测后再定 | 对比结论倾向 Claude |
| 第三方技能 | 只锁来源 | 有许可就存文件 | **来源和快照都存**，新机器优先用快照；许可只记录和提醒，不下法律结论；大快照只警告、不降级 | 12-21 第三轮 2 + 第二轮审查 10、18 |
| 接管节奏 | 按落点逐个接管 | — | **三家一起接**：一次备份和预览、一次确认、任一家失败整体回滚 | 12-21 第三轮 1 |
| 拉取后怎么应用 | 每操作自动提交、拉到后自动应用 | 默认手动同步 | **按风险分三级**：纯文字自动应用可撤回，手改或两边都改先问，代码和凭据去向永远确认；要确认的技能先冻结 | 12-21 第三轮 3 |
| 工作量 | 74 人日 | 56–86 人日 | **约 115 人日（105–128）**，M1 约 72（66–78） | App 进 M1 + 吸收项 + 审查 13 + 第三轮拍板 |

## 附录 D：Codex 交叉审查的处理记录（2026-12-21）

审查原文：同目录 `review-v2-codex.md`。每条都先核实，再决定改不改。

| # | 审查意见 | 核实结果 | 处理 | 改在哪 |
|---|---|---|---|---|
| 1 | 恢复口令不能和设备公钥一起当收件人 | **对。** age 规范原文：「An scrypt stanza, if present, MUST be the only stanza in the header」 | 已改：另生成一对恢复密钥；恢复公钥参与所有密文，恢复私钥单独用口令加密，存 `secrets/recovery-key.age`；M1 验收加「全新 HOME 只凭仓库和口令恢复」 | 7.4、5.1、12、sync.md |
| 2 | 技能软链会绕过拉取后的确认 | **对。** 软链指向的就是合并所在的工作树 | 已改：隔离区合并、校验、预览，批准后才前进活跃工作树；经软链的本地编辑列为待审源文件改动；技能回滚要恢复内容。默认软链不变 | 6.7、7.1–7.3 |
| 3 | 撤销后离线设备可能重新泄露新值 | **对。** 而且 age 密文里看不出收件人，必须另外记录名单代数 | 已改：名单代数、离线密钥草稿只留本机、发布串行、旧代数的未推送提交丢弃重建、配对码绑定库 ID / 请求号 / 公钥。没有引入签名名单 | 7.4、7.2、12 |
| 4 | 整文件加密没覆盖完整生命周期 | **对** | 已改：`secrets/manifest.toml` 枚举全部密文，配对 / 恢复 / 撤销一起重新加密；加密技能展开到 700 目录、不软链；写明钥匙和口令全丢会丢加密知识、`local_only` 新机必须重填、已提交的明文再加密后历史里仍在 | 5.4、7.4、6.7 |
| 5 | 密钥放行绑定要提前到 M1 | **对。** M1 已经加密和恢复真实凭据 | 已改：M1 做；回滚不自动恢复失效的授权；来不及做完就只恢复引用、显示待配置 | 7.5、11.3、12 |
| 6 | 插件输入和密钥隔离有矛盾 | **对。** 原 6.2 写的是「先调 import 再识别密钥」 | 已改：宿主先筛字段、替换敏感值再交插件；没声明为可移植的字段留在原生文件、不进 `x.<agent>`；写明子进程插件是完全信任 | 6.1–6.3、6.6、7.5 |
| 7 | 只在推送前扫描，挡不住密钥进历史 | **对。** 每个操作都会先生成本地提交 | 已改：提交前查确认过的精确字节；推送前查全部外发历史；被污染的未推送历史隔离，从可信基线重建；拉取识别 `local_only`，合并后整树再校验 | 7.2 |
| 8 | 多布局缺稳定的落点 ID；TOML 示例有错 | **对。** 原示例里的 `disabled`、`auto_apply` 写在表后面，会被解析成 `vars.disabled`、`skills.auto_apply` | 已改：绑定加 `id`，写清 `native_profiles` 怎么展开；所有权按实际路径 + 区块 / 键记录；切换布局先预览，最后一个使用者退出才清理；布局删除或改名就暂停；本机临时换人格用 `set_override`；示例改正 | 5.2、5.3 |
| 9 | 共享技能根不能只求并集 | **对** | 已改：按物理资源统一规划；扩大可见范围默认不写、要确认；装法冲突就阻断；删掉「完全看不到」「正文不会加载」；补上 Codex 全局 MCP 的可见范围 | 6.4、6.8 |
| 10 | 布局携带可执行的 merge driver 命令 | **对** | 已改：布局只写驱动 ID，本机映射到受信任程序并确认；程序来自同步技能时记哈希；附属仓先核对目录和远端身份 | 5.2、7.3、9、AGENTS.md |
| 11 | 0.7 迁移器误解了本地存储格式 | **对。** `docs/markdown-source.md` 写明本机 Markdown 和索引是明文；`docs/delivery.md` 记录 Air 用 `CONTINUO_DATA_DIR` 覆盖了数据目录 | 已改：迁移器读快照里的明文库（history.json、working.json、history、skill-blobs），处理没进历史的编辑、并发、删除；默认不需要旧密钥；Air 的实际目录标未核实，由用户指定 | 10、5.1、11.1 |
| 12 | 写入日志的顺序错了；本机状态不是都可以丢 | **对。** `native.rs` 是先写 journal 再写文件 | 已改：先备份、写前日志，再写、回读、回执；备份、日志、可信基线、放行记录、已确认收件人都不是缓存 | 6.2、5.3、AGENTS.md、decisions.md |
| 13 | M1 和全程工期偏乐观 | **基本同意** | 已改：逐项重估，M1 66（60–72），合计 108（98–121）。按审查建议，基本布局选择、口令恢复、放行绑定放进 M1；配对、另存布局、附属仓、第三方拉取放 M2；M1 不要求停掉还依赖后续能力的旧分发 | 11.3、12 |
| 14 | 组合去重应该放在冲突判断之后 | **对** | 已改：完整引用相同才去重；补了「同一服务地址用不同账号」等冲突样例 | 3.2 |
| 15 | 项目补充可能遮蔽原项目指令 | **对**（Codex 官方文档的同层 override 规则，转引审查，本次没有打开核实） | 已改：M3 先查已有规则和 Git 跟踪状态，会遮蔽项目指令或文件已被跟踪就跳过 | 6.6、12、13 |
| 16 | 待定事项和规范文档的语气不一致 | **对** | 已改：规范文档里第三方技能、自动应用都标「推荐默认（待定）」；补上「交接期间每个落点只有一个写入者」 | product.md、sync.md、decisions.md、7.1、8.2 |
| 17 | 措辞 | **对** | 已改：「全是明文」改成「明文为主，敏感项和选定文件加密」 | 0、2.2、product.md |

**没有一条需要推翻两轮拍板。** 默认软链、简版配对、明文工作知识、多组布局、M1 三页 App 都保持原样，审查补的都是在这些拍板之下的实现约束。

> 第三轮拍板（14.3）之后，上表第 13、16 条提到的工期和「推荐默认（待定）」已经更新：工期见 11.3，三个待定问题都已决定。

### 第二轮审查处理记录（2026-12-21）

审查原文：同目录 `review-v2-codex-round2.md`（已收进本仓库留档）。19 条逐条核实，**全部成立，全部采纳**，没有不改的。第 10 条是对拍板的偏离，按协调方要求改回「一律来源加快照都存」。三轮拍板都没动。

| # | 审查意见 | 核实 | 处理 | 改在哪 |
|---|---|---|---|---|
| 1 | 纯文字要按最终交给 agent 的内容判断 | **对。** 用 curl 读了 Claude Code 官方文档：技能正文的 `` !`命令` `` 会在加载前执行，`CLAUDE.md` 支持 `@路径` 导入 | 适配器渲染后报告动态命令、外部引用、权限字段、执行位、可执行内容；新增或改变可执行行为、扩大读取范围都要确认；判断不了就暂停 | 7.6 |
| 2 | 分级看完整效果，删除不能被「引用增减」吞掉 | **对** | 先解析引用、依赖、变量、布局和共享读者，再比较写入计划；移除最后一份在用资源算删除；未知效果不进自动档；先解决手改再确认 | 7.6 |
| 3 | 确认权落在服务层，只对看过的版本有效 | **对。** 原操作目录的星号只标了整操作，没覆盖高风险分支 | `Service::call` 按实际计划统一判定；确认绑定旧内容摘要、目标版本、展开操作和影响范围，变了就重新预览；MCP、后台、非交互 CLI 只能拿到待确认 | 7.6、11.1、2.2、AGENTS.md |
| 4 | 冻结要记住原来的版本，跨多次同步不漂移 | **对。** 原文从「已应用提交」取旧版，B→C 时会复制 B | 引入生效清单（按物理资源 + 条目 + 已批准摘要）；首次冻结存 A，展示 A→C；副本按资源和摘要存；工作树检出的提交不再叫「已应用提交」 | 7.6、5.1、5.3、6.7 |
| 5 | 换掉技能软链，其他入口仍能读到新脚本 | **对。** 本机驱动示例就引用了技能脚本 | 冻结前按真实路径列全部受管读者；MCP 命令和驱动里的 `${skill_dir:}` 解析到已批准的固定副本，使用前核对哈希；隔不开就不推进活跃工作树 | 7.6、5.2 |
| 6 | 写前日志要覆盖工作树切换和最后一笔记录 | **对。** 原文终稿和精简规范对「失败后冻结链接」说法不一 | 共用本机事务锁；第一次换链接前把检出版本、链接、冻结清单、原生文件、基线和预期状态都写进日志；回读通过且回执落盘才算完成；重试读未完成计划 | 7.6、sync.md |
| 7 | 撤回一批不能抹掉后续另一批 | **对** | 按受管片段和引用做逆向变更，再按最新计划渲染；分不开就三方对比；冻结和撤回依赖的版本不按期限清理 | 7.6 |
| 8 | 双改按条目判定，包含防抖期草稿 | **对。** 原文「同条目整批停」和「不同文件自动合并」有矛盾 | 按逻辑 ID 比较（技能整包、快照加锁记录、删除标记归原条目）；算上防抖期草稿和待审源改动；源条目双改整批停，原生手改只停受影响资源 | 7.6、7.2 |
| 9 | 收件人变化要先阻断敏感发布 | **对。** 原文「移除收件人直接接受」和「收件人变化永远确认」矛盾 | 执行顺序第二步就核对名单；发现移除立刻停止向被移除者加密，本机被移除就暂停敏感操作；变更仍要本机确认，暂缓期间停发布；发布条件加上收件人集合摘要；同代不同名单只留草稿 | 7.4、7.6 |
| 10 | 不能用体积上限把「来源加快照」改成「只存来源」 | **对，原文偏离了拍板** | 一律来源加快照都存；大快照只警告；单个文件超过 50 MB 分块存储；仍存不进去就标「未完成导入」，保留旧版，不能算接管通过；缺失或损坏单列修复 | 6.9、5.4、7.1、sync.md、product.md、decisions.md |
| 11 | 快照和锁文件要一起验，按变体链接到具体子目录 | **对** | 锁记录按变体记完整提交 ID、上游子目录、安装根、摘要、许可；摘要覆盖路径、字节、执行位；导入、提交、拉取、合并、恢复都校验一一对应；快照和锁记录算一个条目 | 6.9 |
| 12 | 接管的旧入口和所有权也要进同一份日志 | **对。** 只读核实了 my-hub App 的同步接口、`~/my-skills/sync-all` 强制运行两个链接脚本、旧 `link_rules.py` 的 Hermes 目标在 `memories/USER.md`；Mini 上有没有定时触发：按名字没搜到，未完全核实 | 接管前列出受管资源、链接、入口的原状态；先记日志、暂停入口、等写完、锁定复核，再写；回滚先恢复整批再恢复入口，失败就两边都暂停并报「退回未完成」；不读写自动记忆，共享根不整目录恢复 | 8.2 |
| 13 | 长离线汇总要跨重启保留，`off` 不能被绕开 | **对** | 持久化「待看汇总」；按上次成功核对的时间算离线时长，按逻辑条目去重计数；满 7×24 小时或 31 项及以上触发；`off` 下仍只提示 | 7.6 |
| 14 | 纯文字仍有提示注入风险 | **对** | 保留默认自动；首次启用时说明信任范围和撤回的局限；通知里给差异、来源设备（只作提示）、仅撤本机、暂停自动应用；第 15 节的内容检查改写成「提示，不是安全保证」 | 7.6、15 |
| 15 | 双改积压要让人能脱困 | **对** | 继续本地保存；显示阻塞条目、未推数量、最早积压时间和「还没备份到远端」；本机保全引用、逐项解决、远端再变就重新比较 | 7.6 |
| 16 | 本机保存、应用和提交分开写 | **对** | 待应用 = 期望计划 − 生效清单；只有真源变化才提交；初次恢复先 `git clone --no-checkout`，校验通过再建活跃工作树；隔离区持有 `main`，活跃工作树用分离的 HEAD；回收方向才「只重新算预览」 | 7.6、7.1、8.3、6.6 |
| 17 | 划清业务密文范围，区分正常改口令和疑似泄露 | **对。** `secrets/*.age` 的通配会把 `recovery-key.age` 也算进去 | 业务密文清单排除 `recovery-key.age`；配对不需要恢复口令；怀疑旧口令泄露就换恢复密钥对并重新加密；只换收件人、明文没变时不报成业务编辑 | 7.4、5.1、AGENTS.md |
| 18 | 许可表述限定为产品行为 | **对** | 改成「记录来源、许可和提示，许可不明时显著标记」；删掉「不算再分发」这类法律结论 | 6.9、14.3、decisions.md、product.md |
| 19 | 工期可保留，验收句子收窄 | **对** | 工期数字不变；M1 第⑥项和同步测试改成「需确认的变化在批准前」；M1 加三项演练（回执失败、连续两轮冻结、退回遇外改） | 11.3、12、sync.md |

**没有一条需要推翻三轮拍板。**
