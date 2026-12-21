# Continuo 核心模型 v2 方案（Claude 版）

> 起草：Claude（Orca worker），2026-12-21。基于分支 `jEasyn1212/continuo-v2-claude` @ `1051d4d`（0.7.0 原型）。
> 现状事实在 Mini（`EasyndeMac-mini.local`）上用代码和本机文件核实过，核实清单见附录 A；没核实的地方都标了「未核实」。
> 只出方案，没改代码、没提交。

---

## 0. 结论先行

1. **一句话定位**：Continuo 把你写给 agent 的东西（规则、技能、MCP）放进**你自己的私有 Git 仓库**，翻译成每家 agent 认识的格式装进去，各家里改了也能收回来；换电脑时克隆仓库、配对设备，一键装好。
2. **产品本体是那个仓库，不是 App。** 仓库里是人能直接读、能在 GitHub 上看 diff 的明文文件。Continuo 只是读写这个仓库的翻译器加同步器。可以理解成「懂 agent 的 dotfiles 管理器」。
3. **概念收敛成：4 种内容 + 1 种组合 + 本机落点。** 内容是规则、技能、MCP、密钥；组合是人格（Profile）；落点是「哪家 agent 的哪个实例用哪个人格」。原来九类里，身份和预设并成人格，提示词变规则，References 变技能，工作区、会话删掉，任务移出核心。
4. **适配器只翻译、不动手。** 适配器读原生配置、输出「要写什么」，由核心统一写入、备份、回滚、查漂移。插件以声明式 TOML 清单为主，配一套内置变换函数；真需要写代码的走子进程协议，而且要每台设备显式信任。
5. **同步就是普通 Git**，用 merge 不用 rebase，永不 force push。只有 `secrets/*.age` 用 age 多收件人加密：每台设备一把钥匙，另配一个恢复口令。**钥匙全丢只丢 token，知识一个字都不丢。**
6. **会话删除；任务移出核心**，`~/.task` 用「附属仓」挂接：恢复时一起克隆、注册 merge driver、显示积压，不解析任务内容。
7. **现有代码大约一半删除**：core 15,299 行里约 8,300 行（事件存储、加密事件同步、托管进程、受管 home、会话、任务、虚拟工作区、旧身份/能力），外加整个 `continuo-client`（SSH，1,247 行）。保留改造的是 MCP 原生编解码、标记区块写入、journal/回滚、Skill 精确拉取、`Service::call` 接口目录、Web 本机桥接。
8. **第一个能真用的里程碑是 M1，只做 CLI**：在 Mini 上替代 my-hub 的 `me sync` 和 my-skills 的 `link-skills` / `link-rules`，覆盖 Claude Code、Codex、Hermes 三家 × 工作、个人两个人格，七个注入落点一处改、全对齐。约 4 周。
9. **对 12-18 四条拍板没有反对意见。** 有两点补充：敏感项要能扩展到整文件加密；插件默认走声明式。详见第 14 节。

---

## 1. 现状诊断：为什么说概念不清、壳子不对、同步不行

| 症状 | 现状（已核实） | 根因 |
|---|---|---|
| 概念多、边界糊 | `model.rs` 的 `ACTIVE_KINDS` 有 9 类（identity/task/capability/mcp/session/prompt/reference/preset/workspace），另有兼容用的 `device`。身份、预设、提示词、References 四个概念说的其实是一件事：**拼一段给 agent 的上下文** | 按「表单」建模，没按「agent 实际吃什么」建模 |
| 接口膨胀 | `api.rs` 的操作目录约 **122 个操作**：`identity.scope_*`、`identity.bundle_*`、`configuration.*`、`target.*`、`deployment.*`、`process.*` 等多组接口做的是相近的事 | 每加一个领域就加一套 preview/apply/rollback |
| 真源人读不了 | Markdown 文件名是 UUID，头部是 JSON，带 `revision / parents / device_id / timestamp_ms`（`markdown.rs::encode`）；历史放在 `.continuo/history/`，旁边还有 SQLite 索引 | 自建了一套事件溯源，Markdown 只是事件的序列化格式 |
| 同步不行 | Git 里只有 `manifest.json + events/<rev>.json + blobs/` 加密事件（`docs/sync.md`）。GitHub 上什么都看不懂，不能 diff，不能用普通 Git 工具；每轮读全历史；32 字节密钥文件要「通过独立渠道转交」，没有配对、恢复、撤销；**钥匙丢了全丢** | 把「整个知识库」当成机密，导致 Git 只剩传输功能 |
| 壳子偏成 harness | 大量代码花在：`process.rs`（模拟程序生命周期）、`deployment.rs`（受管 home）、`continuo-client`（SSH 执行主机）、`agent.prepare`（启动参数）、`session.resume_plan`（原生恢复）、`workspace*`（生成带源码软链的工作目录，1,704 行） | 产品边界没守住：「帮 agent 干活」和「帮人管知识」混在了一起 |
| 适配器写死 | `Registry::default()` 固定三家；`AgentAdapter` trait 有 20 多个方法，把启动、恢复、MCP、skill、受管配置混在一起；加一家要改 Rust 重编译；`AGENTS.md` 明写「新增 agent 需产品决策」 | 适配器被当成「功能开关」，没当成「格式翻译器」 |
| 实际没被用起来 | Mini 上**没有 `~/.continuo`**。真正在跑的是 my-hub、my-skills、Orca、`npx skills` 四套工具交叉软链：`~/.claude/skills` 里同时有指向 `~/my-skills/.skills`、`~/my-core/refs`、`~/.agents/skills` 的链接；Hermes 的 skills 里还有指向业务项目仓 `.claude/skills` 的链接 | 0.7 没解决铲屎官每天真实遇到的问题 |

最后一行最能说明问题：**v2 要解决的就是 Mini 磁盘上这张交叉软链网。**

---

## 2. 定位与边界

### 2.1 一句话

> **Continuo 把你写给 agent 的东西（规则、技能、MCP）放进你自己的私有 Git 仓库，翻译成每家 agent 认识的格式装进去，各家里改了也能收回来；换电脑时克隆仓库、配对设备，一键装好。**

「超级个人 agent 终端」我理解为「一个入口管所有 agent 的个人配置」，不是终端模拟器，也不是又一个 agent。

### 2.2 壳子长什么样

- **本体**：一个私有 Git 仓库（建议命名 `continuo-home`），全是明文文件，离开 Continuo 也能读、能改、能用 Git 管。
- **CLI**：第一入口。人可以用，agent 也可以调（agent 天然会跑命令）。
- **MCP stdio**：保留，给 agent 结构化地调用（列技能、加规则、查状态、应用）。
- **App / Web**：M3 再做，定位成「状态面板 + 导入向导 + 冲突解决」，不再是六个领域表单。

### 2.3 不做什么

- **不当 harness**：不启动、不停止 agent，不生成启动参数，不托管进程，不做 SSH 远程执行，不做模拟运行。
- **不碰会话和自动记忆**：不读会话历史、transcript，也不读 agent 自动写的记忆（Hermes `memories/`、Codex `memories_1.sqlite`、Claude `projects/` 等）。
- **不管账号**：不迁移 `auth.json`、`.credentials.json`、OAuth token。新机器上各家 agent 自己登录。
- **不管 harness 设置**：模型、主题、权限白名单、hooks、沙箱、项目信任列表，v2.0 都不管。这些字段各家不通用，也常常是别的工具写进去的，比如本机 Claude `settings.json` 里有 16 类 hooks。以后如果要管，走「原生透传」扩展点（第 11 节 M4 之后）。
- **不做项目级配置**：项目仓里的 `AGENTS.md`、`.claude/`、`.mcp.json` 归项目自己管。Continuo 只管用户级。
- **不做**：技能市场、托管后端、实时同步、任务管理、MCP server 软件安装（不跑 npx / pip / uv）。

---

## 3. 核心概念模型

### 3.1 实体

| 实体 | 中文名 | 是什么 | 放哪 | 进同步？ |
|---|---|---|---|---|
| Rule | **规则** | 常驻指令片段，每轮都进系统提示 | `rules/<名>.md` | 是（明文） |
| Skill | **技能** | 按需加载的知识或流程包，Agent Skills 标准目录（`SKILL.md` + 资源）。References 并入这里 | `skills/<名>/`；第三方技能记在 `vendor.lock` | 是（自有技能明文；第三方只记来源） |
| MCP Server | **MCP 连接** | 一个 MCP 定义：可移植字段、密钥引用、各家专属扩展字段 | `mcp/<名>.toml` | 是（明文，密钥只存引用） |
| Secret | **密钥** | 被引用的敏感值 | `secrets/<名>.age` | 是（加密） |
| Profile | **人格** | 组合：有序规则 + 技能集合 + MCP 集合，可以 `extends` | `profiles/<名>.toml` | 是 |
| Device | **设备** | 一台机器 = 一把加密钥匙（收件人）+ 一份落点布局 | `devices/<名>.toml`；私钥在本机 Keychain | 布局进，私钥不进 |
| Target | **落点** | (适配器, 实例目录, 原生 profile) → 用哪个人格 | 写在设备布局里 | 随设备布局 |
| Adapter | **适配器** | 一家 agent 的格式翻译规则（插件） | 内置；或 `~/.continuo/adapters/`；或仓库 `adapters/` | 自写的可以进 |

关系（文字示意）：

```text
┌──────────────────────── 私有 Git 仓库（同步真源，明文） ────────────────────────┐
│  规则 rules/*.md ──┐                                                            │
│  技能 skills/*/  ──┼──►  人格 profiles/*.toml（有序组合，可 extends）            │
│  MCP  mcp/*.toml ──┘            ▲                                               │
│        │ 引用 ${secret:x}        │ 绑定                                          │
│  密钥 secrets/*.age（加密）   设备布局 devices/<名>.toml：落点 → 人格             │
└────────────────────────────────────────────────────────────────────────────────┘
                     │ 适配器 render（翻译下去）         ▲ import / reverse（收回来）
                     ▼                                  │
   各家原生配置：CLAUDE.md / AGENTS.md / SOUL.md / skills 目录 / MCP 配置文件 / 插件目录
```

**为什么叫「人格」不叫「身份」**：「身份」容易和账号身份、权限混在一起（0.7 文档花了很多篇幅解释「身份不是权限」）；「人格」是 my-hub 里铲屎官已经在用的词（工作人格、个人人格），而且本身就表示「一组组合起来的上下文」。

### 3.2 九类怎么收敛

| 0.7 的类型 | v2 去向 | 理由 |
|---|---|---|
| 身份 identity | → **人格** | 身份本质就是组合，没有独有内容；`identity.instructions` 变成一条规则 |
| 预设 preset | → 合并进**人格** | 预设是「身份 + 额外资源」，用 `extends` 就能表达 |
| 提示词 prompt | → **规则** | 常驻正文 |
| References | → **技能** | my-hub 已经验证过「refs 就是 skill」：name + description 常驻（约 120 字符），正文按需加载。工作人格常驻部分因此省了 59% |
| 工作区 workspace | → **删除** | 项目上下文属于项目仓自己；「生成带源码软链的目录」是 harness 行为 |
| Skill | → **技能** | 不变，但第三方技能改成「锁定来源」，不再整包加密进仓库 |
| MCP | → **MCP 连接** | 不变；本机映射改用变量和密钥引用 |
| 任务 task | → **移出核心**，以附属仓挂接 `~/.task` | 见第 9 节 |
| 会话 session | → **删除** | 见第 9 节 |
| （设备 device，已退役） | → **设备**，含义变了 | 不再是「设备资料」，而是加密收件人 + 落点布局 |

### 3.3 三条判据（来自 my-hub，直接沿用）

1. **常驻还是按需**：agent 不知道会不会做错事、事后会不会主动去查？会做错又不会去查 → 规则；知道去哪查就够 → 技能。
2. **放哪个人格**：换个人格还成立吗？成立 → `base`；不成立 → 对应人格。
3. **进不进 Continuo**：你明确沉淀的（profile）→ 进；agent 自动沉淀的（memory）→ 不进，想要就手动提升。

---

## 4. 从 my-hub / my-skills / ~/.task 吸收的教训

| 教训 | 出处（已核实） | v2 怎么用 |
|---|---|---|
| 标记区块，标记外原样保留 | my-hub `<!-- my-hub:identity:start/end -->`、my-skills `<!-- my-skills:rules:start/end -->` | 用 `<!-- continuo:start -->` / `<!-- continuo:end -->`；能识别并接管前两家的旧块 |
| 共享根先取并集再落盘 | my-hub README：按目标逐个同步，后跑的人格会删掉先跑的人格的专属参考（真实 bug） | 核心先算「物理目录 → 所有读它的落点」，求并集后写一次（6.4） |
| Codex 的 `~/.codex/AGENTS.md` 是真全局 | my-hub 实测：人格写进去后，`codex -p personal` 自称工作人格 | Codex 用「覆盖式人格」：共享部分写 AGENTS.md，差异写 profile 文件 |
| Hermes 写 `SOUL.md`，不写 `memories/USER.md` | my-skills 的 `link_rules.py` 把规则写进 USER.md，被自动记忆冲掉 | Hermes 适配器禁止写 memories |
| 只清理自己的生成物 | my-hub 的 `.my-hub-generated` / `.my-hub-refs` 标记 | 每个落点都有所有权清单，只动清单里的东西 |
| 多跳软链断了，目录看着还在，`SKILL.md` 已读不到 | my-hub doctor：`rglob` 不跟随软链，第一版误报「零断链」 | `status` 逐跳跟随软链检查每个技能的 `SKILL.md` 是否可读 |
| 仓库积压没人盯 | my-hub doctor：`~/.task` 积压 216 个提交一个月 | `status` 显示真源仓库和附属仓的未推送数、积压天数，先 fetch 再判断 |
| 幂等：第一次写入后输出就要稳定 | my-hub 测试抓出重跑报假 `updated` 的缺陷 | apply 幂等是每个适配器契约测试的必测项 |
| merge driver 写死绝对路径 | `~/.task/.git/config` 的 merge driver 指向 `/Users/easyn/my-skills/.skills/task-manager/...`，换机器就断 | 注册 merge driver 用 PATH 上的命令名，或者恢复时按本机路径重写 |
| 工具自己不能成为负担 | my-hub PRODUCT：零依赖、不强制常驻服务 | M1 只有一个 CLI 二进制；不装守护进程，用户想常驻自己装 launchd |
| 任务界面不另开写入路径 | my-hub PRODUCT：任务由 agent 写，界面再写一份，Markdown 就不是唯一真源 | 附属仓只读挂接 |

---

## 5. 真源文件布局

### 5.1 仓库目录树（示例）

```text
continuo-home/                         ← 私有 Git 仓库（同步真源）
├── continuo.toml                      仓库格式版本、默认人格
├── rules/                             常驻规则（纯 Markdown，可带可选 frontmatter）
│   ├── identity.md
│   ├── guardrails.md
│   ├── routing.md
│   ├── soul-work.md
│   └── soul-personal.md
├── skills/                            自有技能，Agent Skills 标准目录，原样保存
│   ├── me-devices/
│   │   ├── SKILL.md
│   │   └── references/network-state.yaml
│   ├── me-code-style/SKILL.md
│   └── task-manager/ …
├── skills.toml                        （可选）单个技能的元数据：排除某些 agent、按 agent 的变体目录
├── vendor.lock                        第三方技能：仓库 URL + commit + 子目录 + 内容哈希（+ 可选按 agent 变体）
├── mcp/                               一个连接一个文件
│   ├── tianshu-online.toml
│   └── gigaops.toml
├── profiles/                          人格
│   ├── base.toml
│   ├── work.toml
│   └── personal.toml
├── devices/                           每台设备的布局，每台只写自己那份
│   ├── mini.toml
│   └── air.toml
├── secrets/
│   ├── recipients.toml                设备公钥 + 恢复收件人
│   ├── tianshu-online-token.age
│   └── gigaops-token.age
├── adapters/                          （可选）自己写的声明式适配器，跟着仓库走
├── .gitattributes                     *.age 按二进制处理；merge driver 声明
└── README.md                          自动生成：人格 → 落点 一览
```

本机目录（不进仓库）：

```text
~/.continuo/
├── local.toml          仓库位置、本机设备名、临时停用、变量覆盖、自动应用策略
├── repo/               真源仓库的工作区（也可以放别处，在 local.toml 里指定）
├── state/<落点>/       上次应用的所有权清单 + 内容哈希、备份、journal（漂移比较的基线）
├── out/<落点>/         需要改写格式的渲染产物（例如 Antigravity 插件目录的暂存）
├── cache/vendor/       第三方技能下载缓存
└── adapters/           本机安装的适配器插件
设备私钥：macOS Keychain（退路：~/.continuo/keys/device.key，权限 600）
```

### 5.2 文件格式示例

**规则** `rules/guardrails.md`：就是 Markdown，frontmatter 可选。

```markdown
---
title: 行为红线
# 可选：支持按路径触发的 agent（Claude rules 的 paths、Cursor/Antigravity 的 glob）才用；
# 不支持的 agent 按常驻处理，并在预览里标「≈ 模拟」
# paths: ["**/*.go"]
---
# 行为红线
……
```

**MCP 连接** `mcp/tianshu-online.toml`：

```toml
description = "天枢控制面"
transport = "http"
url = "https://<host>/mcp"

[headers]
Authorization = "Bearer ${secret:tianshu-online-token}"   # 值在 secrets/ 里，加密

[targets]
exclude = ["cursor"]          # 可选：不装给某些 agent

[x.codex]                     # 某家专属字段：原样回写给那一家，别家忽略
startup_timeout_sec = 30
```

stdio 连接用 `command`、`args`、`env`、`cwd`。路径类的值用变量，例如 `cwd = "${var:code_root}/tools"`。

**人格** `profiles/*.toml`：

```toml
# profiles/base.toml —— 两个人格共享（相当于 my-core/core）
rules  = ["identity", "guardrails", "routing"]
skills = { include = ["*"] }        # 默认全部技能；新增技能不用改人格
mcp    = []

# profiles/work.toml
extends     = "base"
description = "工作人格：聊天/邮件/敏感词/客服"
rules       = ["soul-work"]                          # 接在 base 规则后面，顺序即拼接顺序
skills      = { exclude = ["me-personal-projects"] }
mcp         = ["tianshu-online", "gigaops"]
```

**设备布局** `devices/mini.toml`：

```toml
[vars]
code_root = "~/Desktop/CodeHouse"

[[targets]]
adapter = "claude-code"
home    = "~/.claude"
profile = "work"

[[targets]]
adapter = "claude-code"
home    = "~/.claude-personal"          # CLAUDE_CONFIG_DIR 实例
profile = "personal"

[[targets]]
adapter  = "codex"
home     = "~/.codex"
profiles = { work = "work", personal = "personal" }   # codex -p work / -p personal
# AGENTS.md 只放两个人格共有的部分；技能目录取并集

[[targets]]
adapter = "hermes"
home    = "~/.hermes"
profile = "work"

[[targets]]
adapter        = "hermes"
home           = "~/.hermes"
native_profile = "mambo"
profile        = "personal"

[[local_skills]]       # 本机链接、内容不进仓库的技能（来自业务项目仓）
path = "${var:code_root}/Code/chatmail-meta-doc/.claude/skills/aliyunlog-sls-search"

[[companions]]         # 附属仓：恢复时一起克隆
path   = "~/.task"
remote = "git@github.com:<you>/my-tasks.git"
merge_drivers = [{ name = "taskmd", command = "python3 ${skill_dir:task-manager}/scripts/task_merge.py %O %A %B %L %P" }]
```

### 5.3 本机差异怎么表达，又不污染同步

分三层：

1. **仓库里的 `devices/<设备名>.toml`**：只写「布局」，也就是启用哪些 agent、哪个落点用哪个人格、本机变量。路径一律写成 `~` 相对路径，不放密钥。每台设备只改自己的文件，所以不会冲突。好处是新电脑可以选「照 Mini 的布局恢复」（第 8 节）。
2. **本机 `~/.continuo/local.toml`**：永远不进仓库。放仓库位置、私钥位置、临时停用某个落点、覆盖变量、自动应用策略。
3. **本机 `~/.continuo/state/`**：纯派生数据（所有权清单、备份、基线），丢了可以重新导入、重新生成。

内容里的机器差异一律用变量表达：`${home}`、`${var:名}`、`${secret:名}`、`${env:名}`、`${skill_dir:名}`。缺变量的落点标「待设置」，不写入。

**这些东西不允许进仓库**，导入和提交前由扫描器拦截：

- `/Users/<名>/` 开头的绝对路径（导入时自动改写成 `~`）
- 明文密钥
- 会话、缓存、auth 文件
- SQLite

---

## 6. 适配器

### 6.1 职责划分：适配器只翻译，核心负责写

0.7 的适配器既生成内容又自己写文件，每个领域还各有一套 preview/apply/rollback。v2 改成：

- **适配器**是纯函数：读到的原生内容 → 规范模型（import）；规范模型 → 写入意图（render）。不写盘、不联网、拿不到密钥明文。
- **核心**负责：读文件（有大小上限）、渲染 diff 给人看、备份、原子写入、记 journal、回滚、三方比较查漂移、提交 Git。

这样只有一套写入器要做对、要审计，第三方适配器也没法乱写。

### 6.2 接口

```rust
trait Adapter {
    fn manifest(&self) -> &Manifest;                          // id、支持的版本范围、能力声明
    fn detect(&self, host: &HostEnv) -> Vec<Instance>;        // 找已安装的实例、原生 profile、版本
    fn capabilities(&self, inst: &Instance) -> Caps;          // 按检测到的版本给出能力
    fn import(&self, inst: &Instance, fs: &ReadOnlyView) -> ImportSet;   // 原生 → 规范（带来源、是否受管、疑似密钥）
    fn render(&self, inst: &Instance, view: &ResolvedProfile) -> Plan;   // 规范 → 写入意图 + 降级报告
    fn read_owned(&self, inst: &Instance, fs: &ReadOnlyView, receipt: &Receipt) -> OwnedState; // 读回自己管的区域
}
```

`Plan` 里包含：

- `ops`：写入意图列表，类型有 `WholeFile`、`Dir`、`Symlink`、`MarkedBlock{start,end}`、`StructKey{format: json|toml|yaml, pointer}`、`PluginBundle`。
- `degradations`：每项是「原生 / 模拟 / 跳过」加原因。
- `budget`：常驻字符数、估算 token，延续 my-hub 的预算表。
- `manual_steps`：要用户手动做的事，例如「Cursor User Rules 需要手动粘贴」。

核心在适配器之上提供四个动作，覆盖任务要求的导入、生成、写入并可回滚、发现漂移：

| 动作 | 做什么 |
|---|---|
| `import` | 调适配器的 import → 去重 → 识别密钥 → 预览 → 确认后写仓库并提交 |
| `apply` | render → diff 预览 → 备份 → 原子写（同目录临时文件 + rename）→ 记 Receipt（所有权清单 + 哈希）。幂等 |
| `rollback` | 按 Receipt 恢复备份。如果当前文件哈希和上次写入时不一致（被外部改过），拒绝覆盖，除非用户明确强制 |
| `drift` | 三方比较（见 6.6），找出「本机改了」「仓库改了」「两边都改了」「出现新东西」 |

### 6.3 插件机制：声明式为主，内置变换补位，子进程兜底

**第一层：声明式清单**（`adapters/<id>.toml`）。大多数 agent 的形状都差不多：一个指令文件、一个或几个 skills 目录、一个 JSON/TOML/YAML 里的 MCP 表。写个清单就能接入，不用重编译。

```toml
# adapters/codex.toml（内置，示意）
id     = "codex"
name   = "Codex"
detect = { binary = "codex", version = ["codex", "--version"], home_env = "CODEX_HOME", home = "~/.codex" }

[rules]
file      = "{home}/AGENTS.md"
transform = "marked_block"                 # <!-- continuo:start --> … <!-- continuo:end -->

[profiles]
mode      = "overlay"                      # 共享部分写 rules.file，人格差异写下面
file      = "{home}/{native_profile}.config.toml"
transform = "toml_string_key"
key       = "developer_instructions"

[skills]
writes = ["~/.agents/skills"]
reads  = ["~/.agents/skills", "{home}/skills"]
layout = "symlink"
ignore = [".system"]                       # Codex 自带技能，不碰

[mcp]
file         = "{home}/config.toml"
transform    = "toml_table_merge"          # toml_edit，保留注释和无关字段
table        = "mcp_servers"
stdio        = { command = "command", args = "args", env = "env", cwd = "cwd" }
http         = { url = "url", bearer_env = "bearer_token_env_var", headers_env = "env_http_headers" }
secret_style = "literal"                   # 或 env_ref

[[variants]]                               # 版本差异在这里分支（版本号仅示意）
version = "<0.150"
skills.writes = ["{home}/skills"]
```

**第二层：内置变换函数库**（Rust，清单按名字引用）：

- `marked_block`、`import_lines`（Claude 的 `@import` 模式）、`inline_concat`
- `toml_string_key`、`toml_table_merge`、`json_pointer_merge`、`yaml_block_merge`
- `mdc_rule`（Cursor 的 .mdc frontmatter）、`plugin_bundle`（Antigravity 的插件目录）
- `skill_symlink`、`skill_copy_fix_frontmatter`（目录名必须等于 name 的 agent 用）
- `env_ref_syntax`：`${X}`、`{env:X}`、`${env:X}`、`env_vars=[…]` 这几种写法互转

**第三层：子进程适配器**（逃生口）。可执行文件 `continuo-adapter-<id>`，stdin/stdout 走 JSON-RPC，方法有 `describe / detect / import / render`。它要读的文件由核心代读、按清单声明的路径限定；返回的仍然是写入意图，由核心执行；密钥一律替换成不透明占位符。子进程适配器需要在 `local.toml` 里**按哈希显式信任**，从仓库同步过来的也要每台设备各自信任一次。

WASM 沙箱更安全，但要引入 wasmtime 这种重依赖，和「工具不能成为负担」冲突，推迟到确实有第三方代码适配器需求时再议。

**适配器放在哪**：

| 位置 | 用途 |
|---|---|
| 内置 | 第一方维护的 6 家清单 |
| `~/.continuo/adapters/` | 本机自己装的 |
| 仓库 `adapters/` | 跟着仓库走，换机自动有；声明式直接可用，子进程式要本机信任 |

**版本漂移**：清单里用 `[[variants]]` 按版本区分。例如 OpenCode 新版文档把 MCP 放在 `mcp.servers.<名>`，本机配置还是旧结构 `mcp.<名>`。检测到未知版本时进入**只读模式**：可以导入，不写入。

**契约测试**：每个清单附带样例（原生样本 → 期望的规范模型，规范模型 → 期望的原生文件），CI 跑，外加幂等检查。

### 6.4 共享落点：先取并集再落盘

有些目录会被多家同时读取：

- `~/.agents/skills`：Codex 读（本机实测），OpenCode 也读（官方文档）
- `~/.claude/skills`：Claude Code 读，OpenCode 也读（官方文档）
- `~/.claude-personal/skills` 在本机是指向 `~/.claude/skills` 的软链，两个 Claude 实例实际共用一个目录

核心先根据各适配器声明的 `reads` / `writes` 建一张「物理目录 → 读它的落点」表，按真实路径解析软链，对每个物理目录求所有相关落点的技能**并集**，只写一次。已经被共享目录覆盖的 agent（比如 OpenCode）就不再往自己的目录写重复内容，避免同一个技能被加载两遍。代价是某个人格会在索引里看到别的人格的技能描述（约 120 字符），正文不会加载。预览会明确标出来。

### 6.5 能力不对等时怎么降级

降级按阶梯走：能原生就原生，不能就模拟，再不行就跳过并告诉用户。预览里每一项都标 ✔ 原生 / ≈ 模拟 / ✗ 跳过。

| 概念 | ✔ 原生 | ≈ 模拟 | ✗ 跳过并提示 |
|---|---|---|---|
| 常驻规则 | 用户级指令文件或规则目录 | 没有全局规则文件的（Cursor 的 User Rules 存在应用数据库里）：生成可粘贴文本并复制到剪贴板 | — |
| 按路径触发的规则 | Claude rules `paths`、Antigravity / Cursor glob | 当常驻规则处理 | — |
| 技能 | 原生 skills 目录 | 在规则里写「技能索引」（名称 + 描述 + 文件路径），让 agent 自己去读 | agent 读不了本地文件时 |
| 人格隔离 | 原生 profile 或独立配置根 | 共享根取并集；Codex 用覆盖式（共享写 AGENTS.md，差异写 profile） | 只能单人格：落点只能绑一个人格 |
| MCP http | 原生 http | 经 stdio 桥（`mcp-remote`，需用户确认） | 两样都不行时 |
| MCP 密钥 | 原生环境变量引用语法 | 本机明文写入原生配置（权限 600，和导入前一样） | — |
| 某家专属字段 | `x.<agent>` 原样回写 | 别家忽略 | — |
| 常驻预算超限（如 Antigravity 规则总预算 2 万 token、单文件 24KB） | — | 警告，并建议把内容挪进技能 | 超过单文件上限的不截断，直接报错 |

### 6.6 双向：导入与回收

**导入时，每个找到的东西都会被归成四类之一**：

| 分类 | 含义 | 本机实例 |
|---|---|---|
| 受管 | Continuo 自己写的 | — |
| 外部 · 可导入 | 你自己的东西 | `~/.claude/CLAUDE.md` 里的规则、`~/.claude.json` 里的 MCP |
| 外部 · 别人管 | 其他工具管理的，只读，不导入 | Orca 写的 `~/.agents/skills/orca-*`、`npx skills` 的 `.skill-lock.json`、Hermes `.bundled_manifest` 里的内置技能、Cursor `skills-cursor/`（有 `.sync-manifest.json`）、Codex `skills/.system` |
| 不读 | 账号、会话、记忆、缓存 | `auth.json`、`sessions/`、`memories/`、`history.jsonl` 等 |

**去重顺序**：先看软链指向的真实路径，再看内容哈希，最后看名字。所以四家 agent 里同一个技能只会导入一次。

**认得前辈工具的痕迹**：my-hub 和 my-skills 的标记块、`.my-hub-refs`、Claude 的 `@import` 行（顺着引用读到 `~/my-core/core/*.md` 源文件），Hermes `SOUL.md` 里的内联块（按内容和 Claude 那份对上，不会重复）。

**来源不同，处理方式不同**：

- 软链到 `~/my-skills/.skills/*`（自己 org 的技能仓）或 `~/my-core/refs/*` → 推荐导入成自有技能。
- 软链到 `.skills-vendor`（第三方）→ 推荐记进 `vendor.lock`。my-skills 的 `skills.external.json` 里已经有 repo、branch、按 agent 区分的 path，可以直接转换。
- 软链到业务项目仓 → 推荐记成本机链接（`devices/<名>.toml` 的 `local_skills`）。

**回收（三方比较）**：base = 上次应用时写入的内容，current = 本机现在的内容，desired = 仓库现在渲染出来的内容。

| 情况 | 判定 | 处理 |
|---|---|---|
| current == base | 本机没动过 | 可以直接写入新的 desired |
| current ≠ base，desired == base | 你在 agent 里直接改了 | 提示「收回仓库」（显示 diff，确认后提交）或「丢弃本机改动」 |
| 两边都改了 | 冲突 | 并排对比，用户选或手改 |
| 受管目录里冒出新东西 | 例如 Hermes curator 自己生成的技能 | 「发现新技能，收进仓库？」 |

**技能默认用软链指向仓库工作区**，沿用 my-skills 跑了半年的做法。好处是在 agent 目录里改技能就是在改真源，`git status` 立刻能看到。Continuo **从不自动提交外部改动**，只提示。agent 要求改写格式时，才复制一份到 `~/.continuo/out/` 再链接。

**无损往返**：原生配置里不认识的字段放进 `x.<agent>`，回写同一家时原样带上。

### 6.7 六家 agent 对照表

本机版本：Claude Code 2.1.341、Codex 0.177.4、Hermes v0.22.5、OpenCode 1.14.31、cursor-agent 2026.12.15、Antigravity（agy）1.6.0。

| Agent | 常驻指令 | Skill | MCP 配置 | 人格 | 适配思路 |
|---|---|---|---|---|---|
| **Claude Code** | `~/.claude/CLAUDE.md`（支持 `@import`；本机由 my-hub / my-skills 写入）；用户级 `~/.claude/rules/*.md`（官方文档；本机目录存在，内容是指向 my-skills 的软链）。【本机核实】 | `~/.claude/skills/<名>/SKILL.md`，本机约 30 项，大多是软链。【本机核实】 | `~/.claude.json` 顶层 `mcpServers`（JSON）。本机 2 个 http 连接，字段 `type/url/headers`。**同一文件还有 `oauthAccount`、缓存、`projects` 等 40 多个键**。`${VAR}` 会展开。【本机核实键名】 | `CLAUDE_CONFIG_DIR` 独立配置根。本机 `~/.claude-personal` 的 skills、rules 都软链回 `~/.claude`。【本机核实】 | 规则内联写进各配置根 `CLAUDE.md` 的标记块（各实例独立，且常驻字符数和 `@import` 一样，my-hub 实测 `@import` 不省 token）；可选「live 模式」用 `@import`。MCP 只按 JSON 指针改 `mcpServers`，整个文件绝不同步。识别两个实例的共享软链，按共享根处理。独立配置根里 `.claude.json` 的位置：仓库现有文档说在配置根内，本机 `~/.claude-personal` 没有这个文件，**未核实** |
| **Codex** | `~/.codex/AGENTS.md`，对所有 `-p` 都生效（my-hub 实测）；人格专属内容放在 `~/.codex/<人格>.config.toml` 的 `developer_instructions`（本机 work / personal 两个文件里只有这一个键）。【本机核实】 | 官方用户级 `~/.agents/skills`（本机约 20 项，Orca 和 my-skills 都往里写）；旧目录 `~/.codex/skills`（本机还有 my-hub 生成的 `me-*`）；`skills/.system` 是内置的。【本机核实】 | `~/.codex/config.toml` 的 `[mcp_servers.<名>]`：本机字段 `command/args/env/cwd/enabled/startup_timeout_sec`；http 字段 `url/bearer_token_env_var/env_http_headers` 取自仓库现有文档和官方文档。**同一文件有 50 条 projects 信任、plugins、hooks**。【本机核实键名】 | 原生 `-p`，但 AGENTS.md 和 skills 是共享的 | 覆盖式人格：各人格的交集写进 AGENTS.md 标记块，差异部分整键接管 `developer_instructions`；技能写 `~/.agents/skills`，取各人格并集。MCP 用 `toml_edit` 局部改（复用现有 `adapters/mcp.rs`）。接管时清理旧 `~/.codex/skills/me-*`（带 `.my-hub-refs` 标记） |
| **Hermes** | `~/.hermes/SOUL.md`；具名 profile 是 `~/.hermes/profiles/<名>/SOUL.md`（本机有 `mambo`、`player-engagement-bot`）。没有 include 机制，只能内联。**禁止写 `memories/USER.md`**。【本机核实】 | `~/.hermes/skills/`：本机有分类子目录、`.bundled_manifest` 内置清单、`.curator_*`（agent 自己生成和归档技能）、37 个软链（部分指向业务项目仓）。config.yaml 里有 `skills.external_dirs`。【本机核实】 | `config.yaml` 顶层 `mcp_servers.<名>`，本机字段 `url/headers/enabled`；stdio 字段 `command/args/env` 取自仓库现有文档；`${VAR}` 由 profile 的 `.env` 解析。文件有 70 多个顶层键。【本机核实键名】 | 原生 profile 目录，隔离最好 | SOUL.md 标记块内联；MCP 只改 `mcp_servers` 块（复用现有 YAML 块合并）。技能优先试用 `skills.external_dirs` 指向 Continuo 的输出目录，一处配置代替 N 个软链（**加载优先级、curator 是否会往里写，未核实**），不行就回退成软链。curator 自己生成的技能是「回收」的主要来源 |
| **OpenCode** | `~/.config/opencode/AGENTS.md`，本机里有 my-skills 规则块。【本机核实】 | 官方路径 `~/.config/opencode/skills/<名>/SKILL.md`，**同时也读 `~/.claude/skills` 和 `~/.agents/skills`**（官方文档）。本机自己的 skills 目录不存在，技能来自 superpowers 插件。 | `~/.config/opencode/opencode.json` 的 `mcp.<名>`：`{type:"local", command:[数组], environment, enabled}` 或 `{type:"remote", url, headers}`；用 `{env:NAME}` 替换。新版文档改成 `mcp.servers.<名>`，本机还是旧结构。【本机核实键名 + 官方文档】 | 没有对应概念 | 默认**不写**自己的 skills 目录，因为共享根已经覆盖，避免重复加载；只写 AGENTS.md 标记块和 opencode.json 的 mcp。按版本分支 MCP 结构。用 `OPENCODE_CONFIG` 做多实例：**未核实** |
| **Cursor** | 全局 User Rules 存在应用数据库里，不是文件（社区核对，Antigravity 内置迁移文档也这么写）；项目级才有 `.cursor/rules/*.mdc`。Mini 上**没装 Cursor IDE**，只有 cursor-agent CLI，`~/.cursor/cli-config.json` 里没有规则。【本机核实 + 未核实】 | `~/.cursor/skills-cursor/` 是 Cursor 自带的（带 `.sync-manifest.json`，不碰）；用户级 `~/.cursor/skills/` 来自 my-skills 默认目标和第三方文档，**官方未核实**；本机不存在。 | `~/.cursor/mcp.json` 的 `mcpServers`（官方文档）；本机不存在。插值写法 `${env:NAME}`。 | 无 | 最弱的一家：MCP 和技能可以写，全局规则降级成「生成可粘贴文本 + 复制到剪贴板」。铲屎官的 dev-prep 规则写明 Cursor 已停用，排在最后 |
| **Antigravity** | `GEMINI.md` / `AGENTS.md` 层级发现；全局根是 `~/.gemini/config/`（内置文档）。单文件上限 24KB，常驻规则总预算 2 万 token。本机没有 `~/.gemini/GEMINI.md`。全局规则文件的确切文件名**未核实**。 | `skills/<名>/SKILL.md`，`name` 必须等于目录名（内置文档） | `~/.gemini/config/mcp_config.json` 的 `mcpServers`（本机存在、内容为空），字段 `command/args/env/cwd/url/headers/disabled/variables`；插件里的 MCP 不展开系统环境变量。【本机核实 + 内置文档】 | 无 | **整包写成一个自有插件** `~/.gemini/config/plugins/continuo/`：`plugin.json` + `rules/AGENTS.md` + `skills/` + `mcp_config.json`。应用 = 原子替换整个目录，回滚 = 换回旧目录，卸载 = 删目录。Antigravity 自带的 `migrate-agent-settings` 技能就是这么做的。密钥写本机明文，因为声明 `variables` 会让插件默认停用，不利于一键 |

---

## 7. 同步

### 7.1 Git 怎么用

- **普通 Git 仓库**。远端随便：GitHub 私有仓、自建 Gitea、NAS 上的 bare 仓、本地路径都行。**后端只做 Git**，不做 Continuo 服务端。想用 iCloud / 网盘的，就在网盘里放一个 bare 仓。
- **一个 Continuo 操作一个提交**，提交信息带机器可读的前缀，例如 `import: claude-code (12 skills, 2 mcp)`、`edit: rules/guardrails`、`device: approve air`。
- **什么时候同步**：
  - 本地每次操作自动提交。
  - CLI 用 `continuo sync`：fetch → merge → push。
  - App 打开时 fetch 一次，之后每 N 分钟 fetch 一次；有本地提交就防抖后推送。
  - 不装常驻守护进程。想常驻，用户自己装 launchd（和 my-hub 一样让用户决定）。
- **拉下来以后**：对本机每个落点重新渲染。落点没有本机改动就按策略自动写入；有改动就先问。
- **合并用 merge 不用 rebase，永不 force push**，保留完整历史。这延续了现在 `AGENTS.md` 的原则。
- **冲突**：
  - 一项一个文件，冲突本来就少。
  - 文本冲突：CLI / App 显示三方对比，用户选或手改。**不按时间戳自动裁决**。
  - 密钥文件：没法按文本合并，二选一。界面显示是哪台设备写的，时间只显示、不用来裁决。
  - `devices/` 每台只写自己的文件，不会冲突。
- **merge driver**：在 `.git/config` 里注册成 `continuo merge-driver %O %A %B %P`，用 PATH 上的命令名，不写绝对路径。这是吸取 `~/.task` 的教训。
- **历史**：就是 `git log`。App 的「历史」就是 `git log --follow <文件>`；恢复旧版就是取旧内容做一个新提交；删掉的东西用 `git log --diff-filter=D` 能找回来。
- **体积**：技能里单个文件超过 5MB 警告，超过 50MB 拒绝。第三方技能默认只记来源（`vendor.lock`），不提交内容。
- **Git 认证交给系统**：SSH key、`gh`、Keychain 都行。后台 git 调用一律带 `GIT_TERMINAL_PROMPT=0` 和 `GIT_ASKPASS`，否则 Keychain 弹窗会卡死（这是铲屎官的环境红线）。git 子进程的输出上限、超时、进程组清理，复用 `sync/control.rs` 里现成的实现。

### 7.2 敏感项加密

**什么算敏感**：

- MCP 的 header 值：`Authorization`、`*-Key`、`*Token` 等
- 名字像 `TOKEN / KEY / SECRET / PASSWORD / AUTH` 的环境变量值
- 带用户名密码或 token 查询参数的 URL

导入时自动识别，预览时人工确认；任何值都可以手动标成密钥。

**怎么存**：`secrets/<名>.age`，一项一个文件。内容文件里用 `${secret:名}` 引用。

**算法和工具**：age 格式（X25519 + ChaCha20-Poly1305，支持多收件人）。Rust 用 `age` crate（MIT / Apache-2.0，要登记进 `THIRD_PARTY_NOTICES.md`）。

- 不用 git-crypt：整文件对称密钥 + GPG，难轮换。
- 不依赖外部 sops 二进制：多一个要装的东西。
- 不用现在的单把 ChaCha20 密钥文件：没法区分设备，也就没法单独撤销某台。

**设备钥匙**：每台设备第一次运行时生成自己的 age 身份。私钥存 macOS Keychain（退路是 `~/.continuo/keys/device.key`，权限 600）；公钥写进仓库的 `secrets/recipients.toml`（设备名、公钥、加入时间）。

**恢复钥匙**：初始化时额外生成一个「恢复收件人」，用 age 的口令（scrypt）模式。口令由 Continuo 生成，6 组单词，只显示一次；要求抄进密码管理器，并回输其中两组验证。

**新设备配对**：

```mermaid
sequenceDiagram
    participant N as 新设备（Air）
    participant G as 私有 Git 仓库
    participant O as 已信任设备（Mini）
    N->>G: clone（用系统 Git 认证）
    N->>N: 生成设备钥匙，私钥进 Keychain
    N->>G: 推送 secrets/pending/air.pub（只有公钥）
    N-->>N: 屏幕显示配对码 7F3K-92QD（公钥指纹）
    O->>G: fetch，发现配对请求
    O-->>O: 提示「air 请求加入，配对码 7F3K-92QD」
    O->>O: 铲屎官核对两边配对码一致，点批准
    O->>O: 用自己的钥匙解密全部 secrets，加上 air 的公钥重新加密
    O->>G: 提交 recipients.toml 和 secrets/*.age，删除 pending/air.pub
    N->>G: pull
    N->>N: 解密成功，渲染并写入各 agent
```

手边没有旧设备时：在新设备上输入恢复口令，本机解密后把自己的公钥加进收件人，重新加密并提交。

能往仓库推送的人可以伪造配对请求，但批准必须由已信任的设备核对配对码，加收件人这一步也必须先能解密，所以伪造请求没有用。

**全丢以后怎么恢复**：

- 还有 Git 仓库 + 恢复口令 → 全部恢复。
- 口令也丢了 → **明文知识（规则、技能、MCP 定义、人格、设备布局）照样全在**，只丢 token 的值。到各个服务重新申请、填进去就行。这是「明文为主」最大的好处；0.7 的设计下，丢钥匙等于丢掉全部知识。

**撤销设备**：从 `recipients.toml` 删掉 → 用剩下的收件人重新加密全部 secrets → 提交。

要说清楚的是：旧密文还在 Git 历史里，被撤销的设备本地也已经有明文。真正止血要到服务方轮换 token。App 会列出「这台设备见过的密钥」逐个提醒，同时提醒去撤掉那台设备的 Git 访问权（deploy key / PAT）。

**防泄漏**：提交前扫描所有明文文件（规则、技能里的脚本、MCP 文件），用正则加熵值找疑似密钥，命中就拦截，并建议改成 `${secret:}` 引用。铲屎官有「脚本里写明文密钥」的交付习惯（GUARDRAILS），所以技能脚本是重点区域。

**本机侧**：渲染到 agent 原生配置时解密成明文，和导入前一样，文件权限 600。Continuo 不承诺本机静态加密。

### 7.3 后端只做 Git 吗

只做 Git。理由：

- diff、历史、合并都是现成的。
- 所有托管商都支持，用户已经有 Git 认证。
- 铲屎官的 my-core、my-skills、`~/.task` 本来就都在 Git 上，这套用法已经验证过。

---

## 8. 两条主流程（用户看到什么）

### 8.1 老电脑第一次导入（Mini）

1. **装 Continuo**，一个 CLI 二进制；M3 以后有 App。
2. **`continuo init`**：创建或指定私有仓库（可以先建本地仓库，以后再加远端）。生成本机设备钥匙；生成恢复口令并显示一次，要求抄下并回输两组验证。
3. **`continuo scan`**：列出检测到的 agent 和实例。在 Mini 上应该是：
   - Claude Code：`~/.claude`、`~/.claude-personal`
   - Codex：带 work / personal 两个 profile
   - Hermes：default、mambo、player-engagement-bot
   - OpenCode、cursor-agent、Antigravity

   每个都显示版本。用户勾选要启用的。
4. **`continuo import --preview`**：按规则 / 技能 / MCP 分组显示要导入的东西。
   - 跨 agent 自动去重，例如同一个 `git-workflow` 出现在四家，只导入一次。
   - 识别 my-hub / my-skills 的标记块和 `@import`，还原成 `rules/*.md`。
   - 按来源给出推荐：my-core / my-skills 的技能导入成自有，`.skills-vendor` 的记进 `vendor.lock`，业务项目仓的记成本机链接。
   - 密钥字段高亮，例如「tianshu-online：`headers.Authorization` → 将加密」。
   - 根据 my-hub 的注入目标，推断出「落点 → 人格」：`~/.claude` 和 Hermes default 对应 work，`~/.claude-personal` 和 mambo 对应 personal。用户确认人格名。
   - 明确列出「不导入」的东西和原因：会话、记忆、auth、插件、hooks。
5. **确认导入**：写仓库文件，加密密钥，提交（`import: from mini`），推送。
6. **接管**（单独一步，可以分批）：`continuo apply --dry-run` 显示每个落点的 diff，逐个选「接管」或「只观察」。接管时移除 my-hub / my-skills 的旧标记块和旧软链。写入前备份，随时可以 `continuo rollback <落点>`。
7. **完成**：`continuo status` 每个落点一行：✔ 一致 / ↓ 有更新待应用 / ✎ 本机有改动 / ○ 未接管。同时显示常驻字符数和 token 估算、断链技能、仓库积压。

### 8.2 新电脑一键恢复（Air）

1. **装 Continuo**，执行 `continuo join <仓库地址>`（Git 认证用系统的）。
2. **配对**：屏幕显示配对码。二选一：
   - 在 Mini 上执行 `continuo device approve air`（M3 以后 App 会弹提示）；
   - 或者在 Air 上直接输入恢复口令。
3. **选布局**：「照哪台恢复？」选项有 `mini`、`air`（旧 Air 的布局）、全新。Continuo 把选中的布局对到本机检测到的 agent 上；没装的标「未安装：Hermes（跳过，装好后 `continuo apply` 即可）」。缺的变量（例如 `code_root`）会问一次。
4. **准备**：按 `vendor.lock` 拉第三方技能；克隆附属仓（`~/.task`），并按本机路径注册它的 merge driver；检查 MCP 的命令是否在 PATH 上（只检查，不执行）。
5. **一键应用**：`continuo apply --all`，预览后确认写入。最后给出要手动做的事：
   - 「Claude Code 需要 `/login`（账号不迁移）」
   - 「Cursor User Rules 已复制到剪贴板，请粘贴」
   - 「Antigravity 插件请在设置页确认已启用」
6. 打开各家 agent，开新会话就能用。

目标：除了各家 agent 的登录，10 分钟内完成。

---

## 9. 任务和会话的去向

| 模块 | 去向 | 理由 |
|---|---|---|
| **会话** | **删除**（代码、接口、界面都删） | ① 拍板第 3 条不读会话历史。会话模块剩下的只有「人工登记一个原生 ID + 摘要」，价值很低。② 原生恢复参数（`session.resume_plan`）是 harness 行为，拍板第 1 条要砍。③ 跨 agent 接续，靠项目里的任务和交接文件比靠登记会话更实在 |
| **任务** | **移出核心，用附属仓挂接 `~/.task`** | ① `~/.task` 已经是一套能用的方案：Markdown + Git（351 个提交）+ 可丢的 SQLite FTS 索引 + 自定义 merge driver，由 `task-manager` 技能驱动，agent 在干活时自己维护。Continuo 再造一个任务领域，就是第二个真源（my-hub PRODUCT 明确反对）。② Continuo 能做的是让它跟着人走：`task-manager` 技能本身由 Continuo 管理和分发；`~/.task` 登记成设备布局里的附属仓，恢复时自动克隆、按本机路径注册 merge driver；`status` 显示附属仓的未推送数和积压天数。Continuo **不解析任务内容**，不提供任务编辑 |

附属仓机制是通用的，不只给任务用：以后 `my-profile-*` 这类还没迁进来的仓库，也可以先挂成附属仓过渡。

关于前辈项目怎么收尾：

- my-core、my-profile-work、my-profile-personal 的内容在 M1 导入后成为 `continuo-home` 的一部分。
- my-hub 退役。
- my-skills 的 `link-skills` / `link-rules` 退役；org 技能仓按「自有 / vendor」导入。
- 所有旧仓库只停用、不删除，过一段时间再归档。

---

## 10. 现有代码改造清单

行数用 `wc -l` 统计。工作量按「铲屎官指挥 agent 开发、单人」估算，单位是人日，只是量级参考。

### 10.1 `crates/continuo-core/src`（共 15,299 行）

| 文件 / 模块 | 行数 | 处理 | 说明 | 工作量 |
|---|---|---|---|---|
| `adapters/mcp.rs` | 271 | **保留改造** | Claude JSON / Codex TOML / Hermes YAML 的 MCP 编解码，并进变换库（`json_pointer_merge` / `toml_table_merge` / `yaml_block_merge`） | 1 |
| `mcp/install.rs` | 738 | **保留改造** | 有价值的部分并进统一写入器：保留未知字段、`toml_edit` 保格式、拒绝软链和硬链、同目录临时文件 + fsync + rename、外部修改检测。实例 / 所有权状态机删掉 | 2 |
| `native.rs` | 1,565 | **保留改造** | 有价值的部分并进统一写入器：标记区块替换、journal、备份、回滚、外部修改拒绝覆盖。target / bundle / refresh / reconcile 逻辑删掉，预计剩 500 行左右 | 3 |
| `skill.rs` | 1,156 | **保留改造** | 留下精确 ref 浅 fetch + `git archive`、包校验上限、ZIP 防穿越，作为 `vendor` 模块。blob 存储、加密包同步、版本管理删掉 | 2 |
| `composition.rs` | 226 | **重写** | 「常驻 + 按需索引」的概念保留，改写成人格解析器（`extends`、include / exclude、按顺序拼接、预算统计） | 2 |
| `api.rs` | 1,329 | **重写**（模式保留） | 保留 `Service::call`、操作目录、读 / 写 / 网络 / 管理权限标记、`{api_version, ok, data|error}` 包裹格式；操作从约 122 个收到约 25 个 | 2 |
| `mcp/mod.rs` | 514 | **重写** | 新的 MCP 规范模型（`x.<agent>`、密钥引用、变量），部分字段校验可以沿用 | 1.5 |
| `adapters.rs` | 858 | **重写** | 换成 `adapter/` 框架：trait、清单加载、`[[variants]]`、`Plan/FileOp`、共享根规划 | 5 |
| `model.rs` | 219 | **重写** | 新实体（Rule / Skill / Mcp / Profile / Device / Secret） | 1 |
| `crypto.rs` | 199 | **重写** | 换成 age 多收件人和口令收件人 | 1.5 |
| `sync/control.rs` | 346 | **部分保留** | 受限 git 子进程（输出上限、超时、取消、进程组清理）留给新的 Git 同步用；作业状态机删掉 | 0.5 |
| `lib.rs`、`filesystem.rs` | 129 | 保留 | 错误类型、只读目录浏览 | — |
| `store.rs`、`markdown.rs`、`sync.rs` | 1,835 | **删除** | 事件存储、JSON 头部 Markdown、加密事件同步，全部由「明文文件树 + Git」代替 | 0.5 |
| `process.rs`、`deployment.rs` | 964 | **删除** | 模拟程序生命周期、受管 home，属于 harness | 0.2 |
| `session.rs`、`task.rs` | 999 | **删除** | 见第 9 节 | 0.2 |
| `workspace.rs`、`workspace/projects.rs` | 1,704 | **删除** | 虚拟工作区、源码查找和克隆，属于 harness | 0.2 |
| `identity.rs`、`identity_scope.rs`、`capability.rs` | 955 | **删除** | 由人格和技能代替 | 0.2 |
| `skill_scope.rs`、`mcp/scope.rs` | 951 | **删除** | 安装视图的逻辑并入适配器的 import / drift。Hermes 分类目录、扫描上限这些规则可以参考 | 0.2 |
| `mcp/probe.rs` | 341 | **删除** | 会执行外部命令，属于 harness 边界。以后做 doctor 只做静态检查 | 0.1 |

合计：删除约 **8,300 行（54%）**；保留改造的约 7,000 行，改造完预计剩 3,000 行左右。

### 10.2 其他 crate 和应用

| 位置 | 行数 | 处理 | 说明 |
|---|---|---|---|
| `crates/continuo-client`（SSH 执行主机 + 探测） | 1,247 | **删除整个 crate** | harness |
| `crates/continuo-cli/src/main.rs` | — | **重写命令面** | `init / join / scan / import / apply / rollback / status / sync / secret / device / adapter` |
| `crates/continuo-cli/src/mcp.rs` | — | **保留** | 换行分隔 JSON-RPC stdio、stdout 只放协议消息；工具列表换成新的操作目录 |
| `crates/continuo-cli/src/bridge.rs` | — | **保留** | Web 本机桥接 |
| `crates/continuo-core/tests`（6,777 行） | 6,777 | **大部分删除** | 已删模块的测试一并删掉；保留「临时目录 + 临时 bare Git」的测试方式；新写适配器契约测试、写入器幂等 / 回滚测试、age 配对测试 |
| `apps/desktop/web/server.mjs`（+ 测试） | — | **保留** | 只监听 127.0.0.1、一次性 token、Origin / Host 检查、不开 CORS |
| `apps/desktop/src-tauri`、Vite / tsconfig | — | **保留** | 壳子不变 |
| `apps/desktop/src` 的 `ui.tsx`、`useUnsavedChanges`、`useDiscardConfirmation`、`SourceFile`、`AgentBrand` | — | **保留** | 通用组件 |
| `apps/desktop/src` 的 `TaskWorkspace`（含 3,327 行测试）、`SessionWorkspace`、`ManagedWorkspace`、`VirtualWorkspace`、`ProjectSetup`、`ExecutionHosts`（含测试）、`SyncWorkspace`、`Identity*`、`CapabilityWorkspace`、`AgentSettings` | 约 1 万 | **删除** | — |
| `apps/desktop/src` 的 `McpWorkspace`、`McpInstallations`、`SkillScopes` | 约 2,600 | **重写**（组件可借用） | — |
| `main.tsx`、`Navigation.tsx`、`api.ts` | — | **重写** | 新信息架构：总览 / 内容（规则·技能·MCP）/ 人格 / 同步与历史 / 设备与密钥 / 导入 |
| `docs/` | — | **归档 + 重写** | 0.7 文档挪到 `docs/archive/0.7/`；新写 `product.md`、`format.md`（仓库格式规范）、`adapters.md`（清单规范）、`sync.md`（Git + age）；`decisions.md` 追加 12-18 的拍板 |
| `AGENTS.md` | — | **改** | 删掉「只支持三家、新增需产品决策」；「保留因果历史」改成 Git 语义；增加「适配器不写盘」「明文仓库不允许出现密钥和绝对路径」 |

### 10.3 工作量汇总

| 阶段 | 内容 | 人日 |
|---|---|---|
| M0 | 冻结 0.7（打 tag `v0.7-archive`），定稿仓库格式规范 | 2 |
| M1 | 仓库格式和人格解析 4、Git 同步 4、age 单设备 + 恢复口令 3、适配器框架 5、统一写入器 3、三家清单 5、导入流水线 5、vendor 锁定 2、CLI 2 | ~33 |
| M2 | 配对 / 撤销 3、恢复流程 3、附属仓 2、双机验证 2 | ~10 |
| M3 | 漂移三方比较和回收 5、App 重写 10、MCP 接口 2 | ~17 |
| M4 | OpenCode / Antigravity / Cursor 清单 4、子进程协议 3、契约测试工具 2 | ~9 |
| 清理 | 删代码、归档文档 | 3 |
| **合计** | — | **约 74 人日** |

---

## 11. 分阶段路线图

| 里程碑 | 目标 | 退出标准 | 估时 |
|---|---|---|---|
| **M0 定格式** | 冻结 0.7；仓库格式规范 v1 定稿 | 铲屎官认可格式样例（第 5 节） | 2–3 天 |
| **M1 Mini 自用：一处改、七个落点生效**（第一个真能用的里程碑） | 只做 CLI：`init / scan / import / apply / rollback / status / sync / secret`。适配 Claude Code、Codex、Hermes，**三家都用声明式清单 + 内置变换实现**，先吃自己的插件机制。人格 base / work / personal；密钥 age 加密（单设备 + 恢复口令）；推送到私有 GitHub | ① my-hub 的 7 个注入落点和 my-skills 的链接目标都由 Continuo 生成，`me sync`、`link-skills`、`link-rules` 不再需要；② 重跑 `apply` 零变化（幂等）；③ 每个落点回滚都验证过；④ GitHub 上能直接读到明文规则和技能，扫不到任何 token | ~4 周 |
| **M2 Air 一键恢复** | `join`、设备配对、恢复口令、按某台布局恢复、vendor 拉取、附属仓（`~/.task`） | 在 Air 上用临时 HOME 或新用户账号，从零恢复到可用，10 分钟以内；Mini 和 Air 互改互同步各一轮，冲突能处理 | ~2 周 |
| **M3 双向 + App** | 三方漂移和回收（Hermes curator 生成的技能、agent 里直接改的内容）；App / Web 新界面；MCP stdio 给 agent 调用 | Hermes 新生成的技能能被发现并收回仓库；App 里改一条规则，所有落点同步到位 | ~4 周 |
| **M4 插件生态** | OpenCode、Antigravity、Cursor 三份清单；本机 / 仓库适配器目录；子进程适配器协议；契约测试工具 | 不重编译就能接入一家新 agent；6 家都有契约测试 | ~2–3 周 |
| 之后 | 子 agent / 命令类内容（Claude `agents/`、OpenCode `agent/`、Antigravity `agents/`）；「原生透传」（按家原样同步 hooks 片段等）；Windows | — | — |

**为什么 M1 不做界面**：

1. 先证明模型对，再补壳子，避免 0.7「壳子先行」的问题再来一次。
2. CLI 能直接交给 agent 用：Claude Code 跑 `continuo status` 就能报告漂移，铲屎官本来就习惯让 agent 干活。
3. 「工具自己不能成为负担」。

---

## 12. 风险

| 风险 | 说明 | 应对 |
|---|---|---|
| 各家配置格式变得快 | 本机就看到三次迁移：OpenCode 的 MCP 从 `mcp.<名>` 变成 `mcp.servers.<名>`；Codex 的 skills 从 `~/.codex/skills` 变成 `~/.agents/skills`；Antigravity 迁到 `~/.gemini/config/`（目录里有 `.migrated` 标记） | 清单里按版本分支；检测到未知版本进只读模式；每家附契约样例，CI 跑；格式变了只改清单 |
| 和其他管理者抢同一个目录 | Orca 往 `~/.agents/skills` 写，`npx skills` 有 `.skill-lock.json`，Hermes curator 会自己生成和归档技能，Cursor 和 Codex 有内置技能目录，Claude 插件有自己的缓存 | 所有权清单，不在清单里的一律不碰；导入时标「别人管」；遇到同名冲突就停下来问，不覆盖 |
| 共享目录导致重复加载 | OpenCode 会同时读 `~/.claude/skills`、`~/.agents/skills` 和自己的目录 | 共享根规划（6.4）；`status` 报告同名重复 |
| 密钥漏进明文仓库 | 规则里随手写的 token、技能脚本里的明文密钥（铲屎官的交付习惯） | 提交前扫描拦截；私有仓仍然是硬要求；扫描器不能保证 100%，文档里说清楚 |
| 工作知识明文进个人 GitHub | `me-work-domain` 这类技能里有公司内部系统架构、内网信息 | 提供整文件加密开关；是否合规由铲屎官判断（待拍板问题 1） |
| 软链有坑 | 有的 agent 可能不跟随软链（未核实）；Hermes curator 改到软链技能等于直接改仓库 | 按适配器切换成复制模式；外部改动只提示、不自动提交 |
| 后台 git 卡在认证弹窗 | macOS Keychain 弹窗 | 统一注入 `GIT_ASKPASS` 和 `GIT_TERMINAL_PROMPT=0`；认证失败就报错退出，不等待 |
| 重写成本和 0.7 的沉没成本 | 0.7 投入很大 | M1 范围压小、只做 CLI；编解码、写入器、Skill 拉取尽量复用；0.7 打 tag 保留 |
| 常驻上下文膨胀 | 人格拼接后常驻内容可能超预算（Antigravity 规则总预算 2 万 token） | 每个落点显示常驻字符数和 token 估算；超了给出「移到技能」的建议 |
| 撤销设备不彻底 | Git 历史里还有旧密文，被撤设备本地有明文 | 撤销时引导用户去服务方轮换 token，列出这台设备见过的密钥清单 |

---

## 13. 需要铲屎官拍板的问题（5 个）

1. **工作人格里的业务知识，要不要明文进个人 GitHub 私有仓？**
   涉及公司内部系统架构、内网信息，例如 `me-work-domain`。
   **推荐**：默认明文，这是拍板第 2 条的本意，方便 diff 和合并。同时提供「整文件加密」开关，把这类技能整个加密。代价是这些文件不能 diff、不能自动合并。合规与否要你自己判断。

2. **设备布局 `devices/<名>.toml` 进不进同步仓库？**
   **推荐**：进。里面只有 `~` 相对路径、启用了哪些 agent、哪个落点用哪个人格，不含密钥。这样新电脑可以「照 Mini 的布局恢复」，每台只写自己的文件，不冲突。

3. **第三方技能（impeccable、ui-ux-pro-max 等）只锁来源，还是把快照提交进仓库？**
   **推荐**：默认只锁来源（仓库 + commit + 内容哈希），新机器从上游拉。担心上游消失的，单独「固定快照」提交进仓库。

4. **接管节奏怎么定？**
   **推荐**：M1 先在 Mini 上只接管 Claude Code 一家，跑一周，期间 my-hub 继续管其余几家；没问题再接管 Codex 和 Hermes。接管时移除 my-hub / my-skills 的旧标记块和软链，停用 `me sync`、`link-skills`、`link-rules`，仓库保留不删。

5. **M1 要不要 App 界面？**
   **推荐**：不要，只做 CLI（agent 也能调），App 放到 M3。先证明模型对，再做壳子。

---

## 14. 对 12-18 四条拍板的意见

**四条都同意，没有反对意见。** 有两点补充，不影响正文：

1. **第 2 条「只有敏感项加密」**：建议把「敏感项」定义成「值级为主 + 可选文件级」。值级覆盖 token、密钥、MCP 认证；文件级留给涉及公司内部信息的整篇知识（对应问题 1）。文件级加密的东西不能 diff、不能合并，所以只能是少数例外，不能变成默认。
2. **第 4 条「插件化、不限家数」**：建议「不限家数」主要靠**声明式清单**实现。代码型插件要每台设备显式信任，避免「插件化」变成「任何仓库里的代码都能在我机器上跑」。第一方只维护 6 家清单，其余靠开放的清单格式。另外，仓库 `AGENTS.md` 里「新增 agent 需产品决策」那一条要同步删掉。

两点顺带的确认：

- 第 1 条：MCP「连接检查」（`mcp.probe`）会执行外部命令，我把它归进删除。以后做 doctor，只做不执行命令的静态检查（命令在不在 PATH、URL 格式对不对）。
- 第 3 条：我把「不读会话历史」扩展成「也不读 agent 自动记忆」（Hermes `memories/`、Codex 记忆库等），和 my-hub「profile 是明确沉淀，memory 是自动沉淀」的原则一致。

---

## 附录 A：核实记录

**仓库内（`1051d4d`）**

- `crates/continuo-core/src/model.rs`：`ACTIVE_KINDS` 9 类 + `KINDS` 含 `device`
- `api.rs`：操作目录约 122 个（统计字符串字面量里的 `x.y` 方法名）
- `adapters.rs`：`AgentAdapter` trait 有 20 多个方法；`Registry::default()` 固定 ClaudeCode / Codex / Hermes
- `markdown.rs::encode`：Markdown 头部是 JSON 格式的事件（revision / parents / device_id / timestamp_ms）
- `crypto.rs`：32 字节密钥文件 + ChaCha20-Poly1305
- `docs/sync.md`：`continuo-sync` 分支，`manifest / events / blobs` 全部加密
- 各模块行数：`wc -l`，core src 共 15,299 行，`continuo-client` 1,247 行，core tests 6,777 行，前端 TS/TSX 共 18,861 行

**本机（Mini，2026-12-21；只看目录结构、键名、字段名）**

- 版本：Claude Code 2.1.341、codex-cli 0.177.4、Hermes v0.22.5、OpenCode 1.14.31、cursor-agent 2026.12.15、agy 1.6.0
- Claude Code：
  - `~/.claude` 目录项
  - `settings.json` 的键：enabledPlugins / hooks（16 类事件）/ statusLine / switchModelsOnFlag / theme
  - `~/.claude.json` 顶层 40 多个键（含 oauthAccount、projects 等）；`mcpServers` 两项，字段 type / url / headers
  - `~/.claude/skills` 和 `~/.claude/rules` 的软链目标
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
  - `~/.gemini/config/` 下有 mcp_config.json（空）、config.json（键 plugins / sidecars / userSettings）、projects/、`.migrated`
  - 内置文档 `~/.gemini/antigravity/builtin/skills/agy-customizations/`（含 docs/mcp_servers.md、rules.md、skills.md、plugins.md）和 `migrate-agent-settings/SKILL.md`
- 前辈项目：
  - `~/my-hub` 的 README、PRODUCT 全文，DESIGN 的结构
  - `~/my-core` 的 README 和目录
  - `~/my-skills` 的 SKILL.md、skills.config.example、references/link-defaults.md、rule-targets.md、bundle/rules/manifest.json、skills.external.json
  - `~/my-profile-work/distribution.yaml`
- `~/.task`：`.gitattributes` 里的 merge driver、`.git/config` 里的绝对路径 driver、351 个提交、任务文件 frontmatter 的字段结构
- `~/.continuo`：Mini 上不存在
- 我的 `ls` 都限定在上面这些目录，没有扫描其他目录

**刻意没读的**：任何 `.env`、`auth.json`、`.credentials.json`、OAuth token 文件、会话和历史目录的内容、MCP header 的值、任务正文。

**未核实**：

- Claude Code 用户级 rules 的 `paths` frontmatter 写法（社区说法不一致）
- `CLAUDE_CONFIG_DIR` 实例里 `.claude.json` 的位置
- Hermes `skills.external_dirs` 的加载优先级，以及 curator 会不会往里写
- OpenCode 本机版本属于新版还是旧版配置结构，`OPENCODE_CONFIG` 多实例
- Cursor 用户级 `~/.cursor/skills` 的官方支持；Cursor IDE 的行为（本机没装）
- Antigravity 全局规则的确切文件名
- 各家 agent 是否都跟随软链

## 附录 B：参考

- 官方 / 内置文档：
  - [OpenCode Skills](https://opencode.ai/docs/skills)
  - [OpenCode MCP servers](https://opencode.ai/docs/mcp-servers)（[V2](https://opencode.ai/v2/docs/mcp-servers/)）
  - [Cursor MCP](https://cursor.com/docs/mcp)
  - [Claude Code memory](https://code.claude.com/docs/en/memory)
  - Antigravity 内置 `agy-customizations` 和 `migrate-agent-settings` 技能（本机文件）
- 社区资料（只作参考）：
  - [Cursor 论坛：全局 rules 现状](https://forum.cursor.com/t/support-for-cursor-rules-for-global-mdc-rules/144819/10)
  - [Claude Code issue #17204：rules paths 写法](https://github.com/anthropics/claude-code/issues/17204)
  - [rulesync 的 Cursor 集成](https://deepwiki.com/dyoshikawa/rulesync/8.3-cursor-integration)（同类工具「单一真源生成多家规则」，未深入核实）
- 可借鉴的思路（未在本次核实细节）：chezmoi 一类 dotfiles 管理器，按机器区分数据、用 age 加密、模板渲染。Continuo 和它们的区别在于懂 agent 的格式、能双向回收、有人格组合。
- 加密：age 格式和 Rust `age` crate（采用前要核对许可证并登记 `THIRD_PARTY_NOTICES.md`）。
