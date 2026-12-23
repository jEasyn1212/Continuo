# Continuo 私有知识仓格式 v1

**样例入口**　从[纸馆样例仓](../fixtures/format-v1/sample-repo/)打开[共用组合](../fixtures/format-v1/sample-repo/sets/common.toml)、[日常布局](../fixtures/format-v1/sample-repo/layouts/mini-daily.toml)，再看仓外的 [local.toml](../fixtures/format-v1/local.toml)。修改一篇共用常驻文字影响 **5 个文件**，工作常驻文字影响 **3 个文件**。下表按源条目列出落点。

本文落实[终稿](proposals/core-model-v2.md)第 3、5、6、7 节和附录 D，运行约束见[产品规范](product.md)与[同步规范](sync.md)。`format = 1` 是数据格式号，和产品 v2、适配器 API、收件人代数各自独立。字段、路径和字节约定见下，文末汇总定稿决定。本文描述完整格式，M0 代码只覆盖第 9 节列出的检查。

## 1. 一处改动会到哪里

纸馆的编号、说明、网址、上游提交、路径和密钥都为虚构。`mini-daily` 的五条绑定展开为七个指令落点。下表按样例本机变量 `studio = "~/paper-demo"` 展示，除单独标出的共享根外，路径均相对该目录。`C` 代表 `cc-desk` 和 `cc-trip`，`H` 代表 `hm` 和 `hm/profiles/postcards`。`S` 是 Codex 适配器单独检测的共享技能根，终稿 6.8 的默认候选为 `~/.agents/skills`，无需在布局写死。

| 改动或引用 | Claude Code | Codex | Hermes |
|---|---|---|---|
| 共用 `notes/labels.md` | `cc-desk/CLAUDE.md`、`cc-trip/CLAUDE.md` | `cx/AGENTS.md` 一次，两个 profile 都读 | `hm/SOUL.md`、`hm/profiles/postcards/SOUL.md` |
| 工作 `notes/catalog.md` | `cc-desk/CLAUDE.md` | `cx/work.config.toml` 的 `developer_instructions` | `hm/SOUL.md` |
| 个人 `notes/scrapbook.md` | `cc-trip/CLAUDE.md` | `cx/personal.config.toml` 的 `developer_instructions` | `hm/profiles/postcards/SOUL.md` |
| 共用按需 `palette` | `C/skills/palette/SKILL.md` | `S/palette/SKILL.md` | `H/skills/palette/SKILL.md` |
| 工作按需 `captions`，个人手动 | 工作 `CLAUDE.md` 一行索引 | 工作 `developer_instructions` 一行索引 | 工作 `SOUL.md` 一行索引 |
| 共用自写 `folio`、第三方 `swatches` | `C/skills/<id>/SKILL.md` | `S/<id>/SKILL.md`，共享根只装一次 | `H/skills/<id>/SKILL.md`，工作副本、个人软链 |
| 工作 MCP `archive` | 工作组合的 `only.mcp` 没列它，`targets.exclude` 也排除，零写入 | `cx/config.toml` 的 `[mcp_servers.archive]`，扩大到个人前先停 | `hm/config.yaml` 的 `mcp_servers.archive`，个人无此项 |

- 这是预期计划。未探明的版本、路径与软链能力要在 M1 临时 HOME 实测。Hermes 以技能目录方案示例，若改用 `skills.external_dirs` 则在预览里列实际目录。Claude 未被排除时仅合并原生 `/mcpServers` 子树，独立配置根的 JSON 路径须先核实。
- 常驻 Markdown 只换 `<!-- continuo:start -->` 到 `<!-- continuo:end -->`。共用按需技能由 `out/` 生成，描述取 `palette` 的 `description`。人格专属按需默认索引指向本机 `out/` 正文，个人组合将同一篇留给 App 或 CLI 手动复制，个人指令不注入。人格不能隔离文件或工具权限。
- MCP 是新增连接，写入须本机确认。Codex 的全局配置会扩大读者，默认不写，允许明确接受、分根或跳过。密钥另行核对放行指纹。`air-light` 只展开 `codex` 和 `codex/personal`，没有工作连接。
- 五处和三处按单独修改正文、其他输入与生效基线一致计数。重跑零写入。导入、校验样例均不接触真实原生文件。

## 2. 文件树、字节与版本

```text
<私有仓根>/
  continuo.toml
  notes/<id>.md                     或 <id>.md.age
  skills/<id>/SKILL.md              同目录资源和脚本，或 skills/<id>.tar.age
  skills.d/<id>.toml               每个技能可选一份安装元数据
  vendor/<id>/lock.toml            每个第三方技能必有一份来源锁
  vendor/<id>/<variant>/SKILL.md    同目录资源，超大文件拆成 <file>.part-NN
  mcp/<id>.toml
  sets/<id>.toml
  layouts/<id>.toml
  secrets/
    recipients.toml
    manifest.toml
    recovery-key.age
    <id>.age
    pending/<device>.toml
  deleted/<kind>/<id>.toml
  adapters/<agent>.toml
  .gitattributes
  README.md
```

**这是同步白名单。** 最小空库需要 `continuo.toml` 和它指定的共用组合，其余目录按需创建。每个被引用的条目、第三方锁和快照、启用密钥管理后的三份管理文件必须齐全。Git 只存实体文件，模式 `100644`，技能包内执行文件可为 `100755`。拒绝软链、子模块、特殊文件、嵌套 Git 元数据、未知路径，拒绝凭据、绝对本机路径、会话、自动记忆、认证文件、缓存、SQLite、未审核二进制。文件名、关系和历史对仓库读者可见。

仓根的 `.git` 是本机 Git 管理区，不参与扫描或同步。根下只有第 7 节的 `.gitattributes` 可作 Git 配置。任何子目录（含自写技能和快照）出现 `.git`、`.gitignore`、`.gitattributes`、`.gitmodules` 或 `.lfsconfig`，忽略大小写，整项拒绝导入并报告路径。外部来源标为未完成，保留原目录和旧链接，禁止删掉这些文件后宣称快照完整。

- 默认 UTF-8，生成文本用 LF，TOML 键区分大小写，数组有序。技能原字节、密文和分块不做换行转换。目录分隔符 `/`，相对路径无空段、`.`、`..`、反斜杠或盘符，拒绝目标文件系统上会重名的路径。上游子目录单独允许 `.` 表示根。
- 仓库路径各段必须是 NFC，在 NFC 归一化、转小写后不得重名。收取时先核对 Git 树的原始路径，拒绝非 NFC 路径和同名变体。旧版已收取或远端误传的自有技能可以在本机确认 `sync.repair` 的 `normalize_paths` 操作，以保留文件字节和执行位的后继提交修复。冲突副本另起文件名，两份都保留。
- `ID` 是 1–64 个 ASCII 字符，必须按 `[a-z][a-z0-9]*(-[a-z0-9]+)*` 全串匹配。同类型内唯一，文件名去掉完整扩展名或包目录名就是 ID。自有和第三方技能共用命名空间。显示名可变，改 ID 要显式预览并在同一提交改全库引用、相关锁和清单，提示各机核对本机覆盖。
- 下表用 **必填** 表示无默认，其余列出省略值。`—` 表示省略时无该能力或无值。`[T]` 为数组，`A → B` 为表，`str` 为字符串，标题、说明和触发语如出现须非空。`OID` 为完整小写 Git 提交 ID（40 或 64 位十六进制），`SHA` 为原始字节 SHA-256 的 64 位小写十六进制串。结构化文件拒绝重复键和未定义字段，扩展区、独立 API 定义的清单正文与原样保留的技能内容除外。
- 一般文件大于 5 MB 提醒，大于 50 MB 拒绝，第三方快照按第 5 节单独处理。本文按 1 MB = 1,000,000 字节计算。

### 仓库头 `continuo.toml`

| 字段 | 类型 | 要求或默认 | 检查 |
|---|---|---|---|
| `format` | 正整数 | 必填 | 本版只接受 `1` |
| `repo_id` | str | 必填 | 初始化生成 UUIDv4，小写带连字符，终身不变，拉取与已信任库核对 |
| `common` | ID | 必填 | 唯一共用组合，指向 `sets/<id>.toml`，新库创建 `common` |

**升级**　先只取整数 `format`，未知版本直接报不支持并提示升级，只有命中版本才严格检查该版字段。缺头、未知格式或库 ID 不符就停，保留原树和生效版本。纯说明澄清、样例修订不升号。改变可接受字段、默认含义或摘要算法时递增整数，各机先更新读写器。升级在隔离区从可信基线逐版转换，预览所有变化，本机确认后整树复验、扫描，一次提交头和数据，保留 `repo_id`。旧客户端遇到新头暂停，失败丢弃候选，已发布的回退用兼容工具和新的后继提交。0.7 的事件仓没有 v1 的头，另走 M2 只读快照导入，不在原地升级。

**另一台设备有旧格式积压时**　立即停推，保留原来的可信基线、未推送提交和防抖期草稿。升级客户端后把本机未推历史保存在仅本机可见的 `refs/continuo/quarantine/`，草稿另行保全。在隔离区对原共同基线、本机未推版本以及草稿分别逐版转换，按转换后的基线与远端新版本三方比较，草稿也参与双改判断。走正常冲突预览、审核和整树校验，从可信新基线重建已确认的本地改动，草稿还原为待审状态。重新扫描全部外发历史，禁止推旧格式分叉、隔离引用或未审草稿。转换失败保留原件和生效版，已共享的历史始终不改写。

## 3. 文字与组合

`notes/<id>.md` 是完整 Markdown。可选 YAML 头的首尾两行均为 `---`，从文件第一行开始，正文从闭合行后开始。没有头时全文是正文。装载方式只出现在引用处。

| 文件 | 字段 | 类型 | 要求或默认 | 检查或含义 |
|---|---|---|---|---|
| 文字头 | `name` | ID | — | 可保留导入的名称，出现时必须与文件 ID 一致 |
| 文字头 | `title` | str | ID | 显示名 |
| 文字头 | `description` | str | — | 省略 `when` 时的触发语 |
| 文字头 | `paths` | [str] | `[]` | 仅 `on_demand` 生效，`always` 和 `manual` 忽略。相对项目的 glob，禁止越界，不支持时把条件降成按需提示，禁止擅自常驻 |
| 组合 `sets/<id>.toml` | `title` | str | ID | 显示名，组合角色由引用位置决定 |
| 组合 | `always` | [ID] | `[]` | 文字全文常驻 |
| 组合 | `on_demand` | [表] | `[]` | 各项有 `note`（ID，必填）和 `when`（str，默认取文字 `description`），两处都缺则报错。引用 `.md.age` 必须显式给非空 `when`，无需解密即可判定 |
| 组合 | `manual` | [ID] | `[]` | 仅手动复制，不生成原生内容 |
| 组合 | `skills` | [ID] | `[]` | 技能，必须能找到自有包或第三方锁及快照 |
| 组合 | `mcp` | [ID] | `[]` | 连接，必须有对应 TOML |
| 组合 | `only.notes`、`only.skills`、`only.mcp` | 条目 ID → [agent ID] | `{}` | 该条目在本组合里只给列出的 agent，不写就是全都给。键必须是本组合引用的同类条目，列表非空、不重复。本机没有适配器的 agent 不算错 |

```toml
# sets/work.toml
title = "工作"
always = [
  "catalog",
]
on_demand = [
  { note = "captions", when = "给馆内展签补图注时" },
]
mcp = [
  "archive",
]
only = { mcp = { archive = ["codex", "hermes"] } }
```

**`only` 是白名单**　以后接入新的 agent，不会自动拿到这些条目。规则如下：

- 同一条目经共用和人格两个组合都能到达时，任一组合允许就装。所有组合都不许、却被另一个技能依赖的技能，停下该落点并说明，不经依赖绕进去。
- 技能清单的 `exclude` 和连接的 `targets.exclude` 原意不变：先按 `only` 取，再减去它们。
- 条目从组合移走时，它的键一起去掉；改 ID 时，键跟着改。
- 写成单独的 `[only.mcp]` 表也能读，程序写出来的是上面这种一行的样子。

[个人组合](../fixtures/format-v1/sample-repo/sets/personal.toml)里用 `manual` 引用同一文件。无嵌套、继承、通配或隐式全选。按共用 → 最多一份人格 → 可选项目补充解析，各类保持数组顺序。项目补充只生成项目增量。先解依赖、变体、变量和有效触发语，再比较完整引用，完全相同保留第一次。相同文字的模式或触发语不同、同名技能内容不同、同名连接参数不同、同一服务地址的密钥引用不同都要人选，暂停受影响落点。引用失效或指向删除项则整树校验不通过。

### 组合和技能清单的生成与合并

- `sets/<id>.toml`、`skills.d/<id>.toml` 以 ID 分文件。手写的合法紧凑数组可读，生成器统一按上例换行、缩进两格、一项一行、末项留逗号，空数组省略。按需引用用单行内联表。
- `merge=continuo` 对数组按项三方合并。文字按 ID 跨三种装载方式匹配，方式和 `when` 一起比较。其他数组按各自字段和 ID 匹配。一个引用的 `only` 和它的引用本身算同一项，一起比较：一端移走、另一端改范围，或两端改成不同范围，都交给人选，不会留下引用却丢了范围。agent 列表按 ID 升序书写。两端新增取并集，同一项相同改动只留一份，只有一端有改动就采纳它，包括删除。删改并发、两端给同一项不同装载方式或触发语，交给人选。映射按键、标量按字段做三方比较。
- 保留双方改过的序列中仍存在的项的相对顺序，未改的一侧不否决另一侧调序。没有先后约束时按 ID 升序打破平局，出现循环才算顺序冲突。例如同时在 `a` 与 `z` 之间插入 `b` 和 `c`，结果为 `a, b, c, z`。只有一边要求 `b` 在 `c` 前、另一边又要求相反等无法共存的顺序才问人。
- 上述按项判断先于整文件双改判断。合并后仍复验引用、依赖和完整渲染效果，删除最后一个引用等高风险变化照常冻结。技能包本体、第三方锁和快照不走数组合并。

## 4. 布局与本机选择

### `layouts/<id>.toml`

| 字段 | 类型 | 要求或默认 | 检查或含义 |
|---|---|---|---|
| `title`、`description` | str 各一 | ID、— | 显示名和用途 |
| `vars` | 变量名 → str | `{}` | 非敏感默认值，本机同名覆盖，路径写 `~/…` 或 `${var:名}/…` |
| `skills.install` | 装法 | `symlink` | 装法只取 `symlink` 或 `copy` |
| `skills.per_agent` | agent ID → 装法 | `{}` | 按适配器覆盖 |
| `targets` | [表] | 必填 | 至少一条绑定，字段见下 |
| `linked_skills` | [表] | `[]` | 每项只有 `path`（str，必填），指向本机技能目录，内容不入库，缺目录则提示，首次接入须确认 |
| `companions` | [表] | `[]` | M2，每项 `id`（ID，必填且唯一）、`path`（可移植路径，必填）、`remote`（无凭据 Git 地址，必填）、`merge_drivers`（[ID]，默认 `[]`） |

布局不携带命令、私钥、密钥值或密钥引用。Git 地址可用不带用户信息的 HTTPS，或 SSH（如 `ssh://git@paper.invalid/tools.git`、`git@paper.invalid:tools.git`，仅允许空用户或传输账户 `git`）。禁口令、查询串、片段和占位符，诊断不回显原地址。附属仓只读挂接，已有目录先核对远端身份。驱动 ID 必须在本机另行映射并确认。

| `[[targets]]` 字段 | 类型 | 要求或默认 | 检查或含义 |
|---|---|---|---|
| `id` | ID | 必填 | 布局内稳定且唯一 |
| `agent` | ID | 必填 | 适配器 ID，缺失或版本未知暂停相关写入 |
| `home` | str | 必填 | 可移植配置根，展开后必须在本机允许范围内 |
| `set` | ID | — | 人格组合，省略只用共用，不能再选共用 |
| `native_profile` | ID | 原生默认 | 单一原生 profile，仍以绑定 ID 为落点 ID |
| `native_profiles` | profile ID → 人格组合 ID | — | 非空，与 `native_profile` 和 `set` 互斥，要求适配器支持 |
| `install` | 装法 | 继承 | 覆盖同家默认装法 |
| `x.<agent>` | 清单声明的字段表 | `{}` | 仅允许与本条 `agent` 同名的子表，受布局的路径和密钥规则约束 |

```toml
# mini-daily 的一条绑定
[[targets]]
id = "codex"
agent = "codex"
home = "${var:studio}/cx"
native_profiles = { work = "work", personal = "personal" }

[targets.x.codex]
# 可选。仅填写本机受信 Codex 清单声明的可移植落点字段。
```

展开为共用 `codex` 与两个增量 `codex/work`、`codex/personal`。斜杠分隔绑定 ID 和原生 profile，不进文件名。其他四个绑定各一个落点。所有权按真实路径和区块标记或结构键记录，合并共享读者后写一次。同一物理目录装法不一致就阻断，移除资源须有所有权且最后一个读者退出。切布局、改人格先预览新增、保留、移除，布局失效停用并重选，不自动套用其他布局。

`agent` 是开放 ID。`[targets.x.<agent>]` 从属于最近的 `[[targets]]`。宿主用本机已确认的该家清单校验键、类型、默认值和可选范围，仅交给对应适配器。缺清单、未知选项或校验失败就停该落点，保留原文。扩展区无权增加执行命令、授予权限或改变本机信任。

### 本机 `~/.config/continuo/local.toml`，绝不推送

顶层键在第一个表头之前。样例[完整文件](../fixtures/format-v1/local.toml)把 `studio` 覆盖到 `~/paper-demo`，给 `hermes-personal` 单独选软链。

| 字段 | 类型 | 要求或默认 | 检查或含义 |
|---|---|---|---|
| `repo` | str | 必填 | 活跃工作树本机路径，可为绝对路径或 `~/…` |
| `device` | ID | 必填 | 本机设备名，未列为收件人时禁止敏感发布 |
| `layout` | ID | 必填 | 所选布局须存在 |
| `key` | str | 必填 | `keychain:<服务名>` 或设备私钥文件位置，禁止直接填私钥 |
| `disabled` | [落点 ID] | `[]` | 本机暂停的落点 |
| `auto_apply` | str | `text` | 仅普通文字可自动，`off` 全部只提示，禁止 `all` |
| `vars` | 变量名 → str | `{}` | 可用本机路径，禁止放凭据 |
| `set_override` | 落点 ID → 人格组合 ID | `{}` | 临时替换该人格，不覆盖多 profile 共用段 |
| `skills.per_target` | 落点 ID → 装法 | `{}` | 最高优先级 |
| `merge_drivers` | 驱动 ID → 表 | `{}` | 每项 `command`（非空 [str]，必填，固定程序和逐项参数）、`sha256`（SHA，必填，被批准程序或脚本的摘要），每次使用前复核 |
| `projects` | [表] | `[]` | M3，每项 `path`（本机项目路径，必填）、`set`（补充组合 ID，必填），只写未跟踪、已忽略且不遮蔽已有指令的文件 |
| `trusted_adapters` | agent ID → str | `{}` | `sha256:<SHA>`，仅本机确认过的安装版本，改变后重新确认 |

本机覆盖按展开 ID 匹配，找不到时报告。技能装法依次取本机落点覆盖、布局落点 `install`、`per_agent`、布局默认。共享根仍要复核。变量名必须匹配 `[A-Za-z_][A-Za-z0-9_]*`。`${home}` 表示用户主目录，`${var:名}` 取合并后的变量，`${env:名}` 保留环境引用，`${secret:ID}` 是敏感值句柄，`${skill_dir:ID}` 在执行入口解析到已批准的固定副本。仅在声明支持的字段替换，禁止 shell 求值、递归环和路径越界。缺变量的落点标「待设置」，不写入。

## 5. 技能、来源锁与分块

`skills/<id>/` 是一个自有技能包。安装根必须有 `SKILL.md`，YAML 头的 `name`（str，必填，技能名）和 `description`（str，必填，使用说明）均非空。资源、脚本、其他头字段原样保留，适配器要求目录名与 `name` 一致时只改输出副本。新增或改变脚本、二进制、执行位、动态命令及这两个字段之外的头字段，都要按完整效果确认。

### 可选 `skills.d/<id>.toml`

| 顶层字段 | 类型 | 默认 | 检查 |
|---|---|---|---|
| `requires` | [技能 ID] | `[]` | 依赖先于使用者，稳定拓扑排序，缺失、被排除、循环或删除时阻断相应落点 |
| `variants` | agent ID → str | `{}` | 自有技能取包内含 `SKILL.md` 的相对目录，第三方取本技能锁定的变体 ID |
| `exclude` | [agent ID] | `[]` | 这些 agent 不安装 |
| `binary_sha256` | 相对路径 → SHA | `{}` | 自有包中逐个已审二进制，以包根为基准，原字节变化重新审核 |

文件 ID 必须指向实际技能，顶层拒绝未知字段。每份文件只描述一个技能，新增不同技能不会改同一份清单。见[自写技能清单](../fixtures/format-v1/sample-repo/skills.d/folio.toml)。无变体映射时自有技能取包根，第三方取 `default`，缺少适用变体就提示。未列元数据的技能也按这些默认值处理。

### `vendor/<id>/lock.toml` 与 `vendor/<id>/<variant>/`

每个第三方技能在自己的目录内放一份 TOML 锁，每个变体有一条 `[[snapshot]]`，同一技能所有变体和锁记录作为一个逻辑条目。上游仓、锁定版本、快照三者由导入流程核对，离线恢复只需后两者。示例见[来源锁](../fixtures/format-v1/sample-repo/vendor/swatches/lock.toml)和[实体快照](../fixtures/format-v1/sample-repo/vendor/swatches/default/SKILL.md)。

| 字段 | 类型 | 要求或默认 | 检查 |
|---|---|---|---|
| `id`、`variant` | ID 各一 | 均必填 | `id` 等于父目录名，至少一个变体，变体 ID 在锁内唯一，禁止与自有同名 |
| `repo` | str | 必填 | 上游 Git 地址，无凭据 |
| `commit` | OID | 必填 | 完整提交，分支名或短哈希无效 |
| `subdir` | str | 必填 | 上游提交内的相对安装根 |
| `root` | str | 必填 | 恰为 `vendor/<id>/<variant>`，内有 `SKILL.md` |
| `sha256` | SHA | 必填 | 整棵逻辑快照，算法见下 |
| `license` | str | 必填 | 上游许可标识或描述，未知写 `UNKNOWN` 并显著提醒 |
| `binary_sha256` | 相对路径 → SHA | `{}` | 相对安装根，只记已审核的二进制原文件摘要 |
| `chunks` | [表] | `[]` | 每个超限文件一项，清单内嵌在本锁记录 |

**摘要约定**　先展开上游子树内软链，拒绝外指和循环。按相对安装根的 UTF-8 路径字节升序排序，用 `/` 分隔，不改大小写和原字节。每个实体文件按下式更新同一个 SHA-256，最后输出小写十六进制。`00` 和 `01` 各表示一个字节，内层摘要是 32 字节。空目录不计，锁文件、存储分片不另计。

```text
record = path_utf8 || 00 || (可执行 ? 01 : 00) || SHA256(完整文件原字节)
snapshot.sha256 = hex(SHA256(record_1 || ... || record_n))
```

[纸馆快照](../fixtures/format-v1/sample-repo/vendor/swatches/default/)的两个文件均不可执行，顺序为 `SKILL.md`、`references/pairs.md`。锁中可复算的摘要为 `e2ceb778acde8448a83e278e6fa455219568c785638ba5ce8dab993861123b08`。这是虚构来源，无法联网还原该提交。

**分块清单**　单快照超过 10 MB、合计超过 200 MB 提醒。单文件超过 50 MB，按原字节每 50 MB 顺序切片，末片为剩余正数，禁止同时存原文件和分片。编号从 1 开始，至少两位，按清单顺序拼接，不按文件名字典序。`[[snapshot.chunks]]` 字段如下。

| 字段 | 类型 | 要求 | 检查 |
|---|---|---|---|
| `path` | str | 必填 | 原文件相对安装根路径，同一快照内唯一 |
| `size` | 正整数 | 必填 | 原文件总字节数，等于分片总和 |
| `executable` | bool | 必填 | 原执行位，所有存储分片为普通文件 |
| `sha256` | SHA | 必填 | 拼接后的原文件摘要 |
| `parts` | [表] | 必填 | 至少两片，每片 `path`（str，`<原路径>.part-01` 起）、`size`（正整数字节）、`sha256`（SHA）均必填 |

例如 `plates/map.bin` 有 50,000,001 字节，存 `plates/map.bin.part-01` 和 `plates/map.bin.part-02`，分别 50,000,000 和 1 字节。片名碰撞、缺片、多片或摘要不符都拒绝。逐片校验后重建原文件及执行位，再校验文件和快照。完整未分块快照默认软链到活跃工作树的具体变体根。分块后工作树没有可用原文件，在本机 `out/` 重建已校验的完整副本并按副本安装，预览明确标注。

导入、提交、拉取、合并、离线恢复均核对锁与目录双向一一对应和摘要。导入先报告上游检出版本和未提交改动。二进制逐个核对已审核摘要，缺失或不符拒绝入仓。能推送的人也能改审核记录，记录只表示准许入仓。任何设备执行仍需独立的本机确认。存不下标「未完成导入」，保留旧版和链接，阻止整体接管。缺失或损坏单列修复，联网前说明原因。更新上游与确认替换放 M2。

## 6. MCP 与密钥

### `mcp/<id>.toml`

| 字段 | 类型 | 要求或默认 | 检查 |
|---|---|---|---|
| `description` | str | — | 用途 |
| `transport` | str | 必填 | `http` 或 `stdio`，两组字段互斥 |
| `url` | str | HTTP 必填 | HTTP(S) 地址，禁用户信息和片段。普通查询参数可保留，敏感参数值必须完整引用密钥 |
| `headers` | 请求头名 → str | HTTP `{}` | 名称忽略大小写去重，禁换行，认证值只留引用 |
| `command` | str | stdio 必填 | 单个程序名或变量化路径，不拼接 shell |
| `args` | [str] | stdio `[]` | 逐项字面量或引用，禁止把敏感值展开进命令行 |
| `env` | 环境变量名 → str | stdio `{}` | 敏感值只留引用 |
| `cwd` | str | stdio 不指定 | 可移植路径，缺变量不执行 |
| `targets.exclude` | [agent ID] | `[]` | 排除指定适配器 |
| `x.<agent>` | 清单声明的字段表 | `{}` | 每个键和值类型由该家清单限定，仅向原家回写，未声明字段留在原生文件 |

```toml
# mcp/archive.toml 摘录
[headers]
Authorization = "Bearer ${secret:archive-pass}"
```

例如 `https://catalog.paper.invalid/mcp?locale=zh&api_key=${secret:archive-pass}`。按解码后的参数名识别 `token`、`key`、`secret`、`password`、`auth` 等敏感项（忽略大小写），值必须整体为 `${secret:id}`，禁止拼接、明文或未声明 ID。引用不可放在 URL 的主机、路径或参数名。其他疑似认证参数和片段转人工处理。宿主在本机放行后才按单个参数值编码填入，禁止把展开后的地址传给插件或写进日志。

引用只能指向 `secrets/archive-pass.age` 或清单中同名的 `local_only` 标记，两者互斥。宿主对导入和渲染均先筛字段再换句柄。密钥明文不进入插件、Git、日志、SQLite、浏览器响应、参数或预览。放行按密钥、落点、程序和参数或远端地址、字段（含查询参数名）的组合指纹在本机保存，任一变化必须重认。优先原生环境引用，否则本机受限文件 600，回滚不恢复失效放行。

### `secrets/`

| 文件 | 字段 | 类型 | 要求或默认 | 检查 |
|---|---|---|---|---|
| `recipients.toml` | `generation` | 正整数 | 必填 | 初值 1，名单每次变更加一 |
| 同上 | `recovery` | str | 必填 | 独立的 age X25519 恢复公钥，不能与设备重复 |
| 同上 | `devices` | [表] | 必填 | 每台一个 `[[devices]]`，`id`（设备 ID）、`public_key`（age X25519 公钥）、`joined_at`（UTC RFC 3339 字符串）、`approved_by`（批准设备 ID 或保留字 `init`、`recovery`）都必填，设备 ID 与公钥分别唯一，时间只展示 |
| `pending/<device>.toml` | `public_key`、`request_id` | str 各一 | 均必填 | M2，申请设备公钥及随机一次性 UUIDv4，请求号、库 ID、公钥共同绑定配对码，批准后同提交移除 |
| `manifest.toml` | `local_only` | [密钥 ID] | `[]` | 去重，无对应密文，值只在本机 Keychain，换机重填 |
| 同上 | `files` | [表] | `[]` | 每个业务密文一条 `[[files]]`，`path`（仓内相对路径）、`generation`（正整数，等于当前名单代数）、`sha256`（SHA，磁盘上密文原字节）均必填，路径不重复、不漏项、无多余项 |

**密文形状**　采用 [age v1](https://age-encryption.org/v1)，可存二进制或 ASCII armor。前者以 `age-encryption.org/v1` 开头，后者用 `-----BEGIN AGE ENCRYPTED FILE-----` 和对应 END 包裹。示例为[装甲密文](../fixtures/format-v1/sample-repo/secrets/archive-pass.age)和[清单](../fixtures/format-v1/sample-repo/secrets/manifest.toml)。摘要包含磁盘表示的全部换行。检测到文件头不能替代 age 的解密与完整性校验。

| 路径 | 解密后 | 收件人 | 进 `files` |
|---|---|---|---|
| `secrets/<id>.age` | 单个值的原字节，不自动补换行 | 全部已确认设备公钥与恢复公钥 | 是 |
| `notes/<id>.md.age` | 包含头的完整 Markdown | 同上 | 是 |
| `skills/<id>.tar.age` | 相对包根的未压缩 tar，保留执行位，禁绝对路径、穿越、重复项、链接与特殊文件 | 同上 | 是 |
| `secrets/recovery-key.age` | 恢复私钥的 age 身份字符串 | 仅恢复口令，一个 scrypt 收件人 | **否** |

`recovery-key` 为保留名。明文和整文件密文不能同 ID 并存。加密技能只展开到本机权限 700 目录，必须副本安装。密文不能自动合并。首次提交前决定是否加密，后加密保留历史明文。设备钥匙和恢复口令全丢时，加密项无法恢复。样例使用一次性身份，已验证假值可分别由设备和口令恢复，未保存设备私钥、恢复私钥明文或口令。M1 的恢复演练需当场生成全新测试身份。

新增设备、恢复、撤销或更换恢复密钥对时，按新名单重加密全部业务密文。日常更换口令只重包恢复私钥，疑似泄露时要换恢复密钥对。名单检查先于内容合并，发现移除立即停向它加密。代数、集合摘要、可信远端与本机批准记录全部匹配才串行发布，竞推失败重新核对和加密。离线仅存设备加密草稿，普通推送不夹带旧代数密文。清单未签名，摘要不能证明授权或实际收件人。

## 7. 删除、插件副本和 Git 辅助文件

- `deleted/<kind>/<id>.toml` 的 `id`（ID，必填）须与文件名相同，`previous`（SHA，必填）记录删除前的逻辑条目内容摘要，重建未推历史后仍可比较。`kind` 取 `notes / skills / mcp / sets / layouts / secrets / adapters`，第三方并入 `skills`。移除内容、锁记录和引用、写标记在同一提交完成，标记和活条目互斥。删改并发须人选，恢复时移除标记并新建后继提交。配对请求完成由名单事务表达。时间不参与裁决。
  - `previous` 复用第 5 节 `record` 编码，路径改用仓根相对路径，按路径字节升序串联求 SHA-256。单文件也按一条记录计算。技能包含自有包或全部第三方变体及锁，并纳入同 ID 的 `skills.d` 文件（如有），分块按重建后的原文件和执行位计算。
  - 加密条目用落盘密文字节。仅本机的密钥标记用虚拟路径 `secrets/<id>.age`、非可执行位和固定 UTF-8 字节 `local_only` 计算，不读取本机值。共享密文清单、引用方、删除标记自身和生成的 README 不计入条目摘要。
- `adapters/<agent>.toml` 仅携带声明式副本。格式 v1 只检查外层 `id`（ID，与文件名相同）、`name`（非空 str）、`api`（正整数），三项均必填。正文由独立的清单规范按 `api` 校验，未知版本暂停相关写入。随仓内容无安装、更新、执行或注册权限。只有本机确认并固定哈希的插件可翻译，子进程插件被信任后拥有完整进程权限。
- `.gitattributes` 新库默认生成，含技能、快照或密文时必需。只允许下列固定模板（顺序固定，末行带换行），禁止 `filter=` 或任意驱动。`-text` 保护技能原字节，`vendor/**` 下锁和快照还用 `-merge` 关闭逐文件文本合并。`binary` 禁止文本转换与文本合并。`continuo` 驱动的实际注册由本机确认，未注册也必须在核心检查逻辑条目冲突。
- `README.md` 为可再生成的 Markdown 列表，按布局列组合和落点，不存本机展开值，不参与引用解析或逻辑条目双改判断。合并时丢弃两端生成结果，按合并后的真源重新生成，不要求用户裁决。

```gitattributes
*.md merge=continuo
*.toml merge=continuo
skills/** -text
vendor/** -text -merge
*.age binary
*.part-[0-9]* binary
```

**Git 边界**　Continuo 调用 Git 固定 `-c core.autocrlf=false`，禁用钩子，设置 `GIT_ASKPASS` 和 `GIT_TERMINAL_PROMPT=0`。首次发布确认私有性。只暂存白名单内预览确认的精确字节，提交前扫描，推送前再扫全部外发历史。未推污染历史移至本机 `refs/continuo/quarantine/` 下，从可信远端基线重建。拉取到隔离引用，核对远端祖先关系、名单、含草稿的逻辑条目双改，合并后整树复验。分叉用 merge，不改写共享历史、不强推，冲突标记不进活跃树或原生文件。扫描仍可能漏报。完整流程见[同步规范](sync.md)。

## 8. 本机文件与保留策略

本机配置根为 `~/.config/continuo/`，下表相对它列出，全部不进同步仓。v2 不探测、打开或复用 0.7 数据目录，也不从 `CONTINUO_DATA_DIR` 选路径。`local.toml` 指定的活跃工作树在本表之外，只有其白名单内的真源进 Git。

| 路径 | 内容和保留规则 |
|---|---|
| `local.toml`、`adapters/`、`keys/device.key` | 本机选择与信任、安装的插件。私钥优先 Keychain，退路文件权限 600 |
| `staging/` | 隔离区持有 `main`，保全未推送提交、冲突候选和待审字节。活跃树为分离 HEAD，放行前不前进 |
| `state/` | 必保留的可信远端提交、已确认收件人、放行指纹、加密草稿、所有权、备份、写前日志、回执、生效清单、冻结与自动应用记录、撤回钉住关系和离线汇总。丢失后重新核对或认领 |
| `state/takeover/<时间>/` | 接管前的受管片段、链接、旧入口状态与所有权，永久排除轮换 |
| `out/held/<资源>/<摘要>/`、已批准执行副本 | 必保留、用前复核。基线取生效清单，待批 B 又来 C 仍展示 A→C，每个受管读者留在 A，隔不开则活跃树不前进 |
| 其余 `out/`、`cache/vendor/`、搜索索引 | 可从已核验的来源重建，清理前保护手改。加密包展开目录 700 |

这些本机内部记录无需跨设备交换，序列化格式由 M1 实现管理。生效清单至少定位物理资源或片段、逻辑条目、已批准摘要、读者和状态。备份与自动应用记录至少保留最近 50 次且覆盖至少 30 天，冻结和撤回依赖不受期限限制。只有源变化产生提交。合并成功、检出某提交、原生文件回读成功三者分开记录。

## 9. 机器校验的范围

在源码仓根运行 `cargo test -p continuo-core --test format_v1`。[校验器](../crates/continuo-core/src/format_v1/mod.rs)只接收显式提供的隔离目录和可选本机配置文本，返回各布局展开后的落点 ID。测试复制[假仓](../fixtures/format-v1/sample-repo/)再改坏，错误带相对文件名和原因。

- 已覆盖仓头、基本路径和软链、组合引用、按需触发语、技能入口与直接依赖、布局展开与本机覆盖、常用 MCP 字段和密钥引用、未分块快照与锁摘要、业务密文路径、代数和磁盘摘要。另校验 Git 元数据、固定属性模板、删除标记形状、插件外层、申请路径、附属仓地址和落点扩展命名空间。测试用临时 Git 仓开启换行转换，核对索引字节和快照合并属性。 M0 将含 NUL 字节或非 UTF-8 的技能资源视作二进制，核对审核摘要。完整入仓扫描在 M1。
- [组合和技能清单的生成与三方合并](../crates/continuo-core/src/format_v1/lists.rs)是纯函数，Git 驱动接入和冲突界面在 M1。M0 不解密、不加载插件、不展开本机变量、不写入。分块还原、完整 frontmatter 与依赖图、跨组合冲突、扩展字段和适配器 API、收件人真实性、删除历史以及 Git 扫描和执行效果分级留给后续里程碑。该入口只供受控样例使用。

## 已定

以下九项合入格式 v1，沿用三轮产品决定。

1. **兼容与命名**　ID 必须符合第 2 节，库标识用 UUIDv4。先读整数格式号再严格解析，落点预留 `x.<agent>`，积压先隔离转换再合并。
2. **引用与布局**　明文按需引用可回退到 `description`，加密文字按需引用必写 `when`。多 profile 与单人格字段互斥，本机按展开 ID 覆盖。
3. **技能与来源**　技能元数据和来源锁均按技能拆分。采用 `[[snapshot]]`、`default` 变体和第 5 节摘要编码。二进制审核记录仅决定是否准许入仓。
4. **大文件**　MB 取十进制，每片最多 50,000,000 字节，分片清单随技能锁保存，重建后安装本机副本。
5. **MCP 地址**　敏感查询参数整体引用密钥，参数名纳入放行指纹。其他疑似认证参数和片段转人工处理。
6. **密钥管理**　`local_only` 位于清单顶层。业务密文和恢复包装可用二进制或装甲，摘要取落盘字节。
7. **删除与辅助文件**　`previous` 取逻辑条目摘要。固定 Git 属性模板，随仓清单只校验外层，README 合并后重建。
8. **只给某几家**　组合里用 `only` 白名单，按文字、技能、连接分表，和引用一起按条目合并。格式号不变，v2 尚未发布，没有旧读写器。
9. **提交时机**　只提交真源变化。导入、收回、删除和设备操作产生真源变化时立即提交，纯应用与本机撤回均不提交。

**仍需铲屎官拍板的产品问题**　没有。
