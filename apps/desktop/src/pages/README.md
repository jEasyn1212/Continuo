# 页面怎么写

规范是 `docs/interface-design.md`。样板是「提示词」（`src/pages/prompts/`），新写一页先照着它。

## 一页一个目录

| 目录           | 放什么                                                         |
| -------------- | -------------------------------------------------------------- |
| `todo/`        | 等你处理的全部：改动、手改、密钥、写到一半停下的、留下的旧内容 |
| `prompts/`     | 提示词                                                         |
| `skills/`      | 技能：自己的、别人写的，从 GitHub 添加、更新                   |
| `connections/` | MCP 连接，允许和收回密钥                                       |
| `agents/`      | 每份配置读到什么、写成什么样、写入预览、历史和退回             |
| `sync/`        | 同步和记录                                                     |
| `settings/`    | 用哪一套、本机文件夹、仓库、能打开密钥的电脑、密钥、交接和还原 |
| `start/`       | 第一次打开、再收一批、从仓库恢复                               |
| `entry/`       | 提示词、技能、连接三页共用的，见下面「条目页共用的」           |

每个目录的 `index.tsx` 交出 `Page`，侧栏和 ⌘K 从 `src/shell/pages.tsx` 拿。样式写在同目录的 css 里，外面包
`:where(.ui) { … }`，颜色、字号、圆角、间距只用变量（`src/design/design.test.ts` 会查）。

目录里的东西自己随便改。**下面这些几页都在用，改之前先看谁在用，改完跑全部用例。**

## 共用的文件

| 文件                                             | 管什么                                                     |
| ------------------------------------------------ | ---------------------------------------------------------- |
| `src/design/**`                                  | 变量、组件、版式。页面只从 `../../design` 拿               |
| `src/data/**`                                    | 几页都要读的东西。页面只从 `../../data` 拿                 |
| `src/shell/**`                                   | 侧栏、地址、⌘K、深浅色                                     |
| `src/api.ts`、`src/operations.ts`                | 怎么问本机服务，有哪些操作                                 |
| `src/common/**`                                  | 确认、没保存就离开、出错说明、存到哪一步、等决定的怎么分组 |
| `src/common/entry/**`                            | 一条内容的正文、影响、连接的字段，和没加密的提醒           |
| `src/common/machine/**`                          | 一份配置的状态、写入预览、手改、移除旧内容                 |
| `src/common/sync/**`                             | 等决定的一处改动怎么画，一轮同步的结果怎么说               |
| `package.json`、`src/main.tsx`、`vite.config.ts` | 起步和构建                                                 |

确认的流程一步都不能绕、不能少：什么要本机确认、确认绑定什么、作废以后怎么办，都在
`common/confirm.tsx` 和 `common/requests.ts`，由核心按真实计划决定。

## 数据从哪来

不要自己读下面这些，几页读的是同一份，保存以后一起更新。

| 用                                                       | 得到                                                                                                           |
| -------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `useLibrary()`                                           | `notes` `skills` `connections` `sets`，`ready` 以前不要当成空的                                                |
| `useConfigs()`                                           | `configs`（一份配置一行）、`grid`（给谁用的格子，`null`：这台电脑还没选用哪一套）、`known` `outline`（见下面） |
| `useConfigName()`                                        | 一份配置叫什么：「Claude Code · 工作」                                                                         |
| `useTodos()`                                             | `items`、`count`（没读全时是 `null`）、`unread`（哪几样没读到）                                                |
| `useMachine()` `useHeld()` `useDevices()` `useSecrets()` | `local.status` `sync.held` `device.list` `secret.list`                                                         |
| `useComposition()`                                       | 每份配置读到哪些，用到才读                                                                                     |
| `useEntry(kind, id)`                                     | 一条的全部内容                                                                                                 |
| `useTexts(rows, wanted)`                                 | 搜正文时才逐条读                                                                                               |
| `useRefresh()`                                           | `refresh()` 全部重读；`when` 交给 `useKept`、`useImpact`                                                       |
| `useShell()`                                             | `sync`（`sync.status`）和它的错误                                                                              |

**先画快的，慢的后补。** 列表和打开的那一条先读（`library.list`、`library.read`），`local.status`
`sync.held` `adapter.list` `device.list` `secret.list` 排在后面，上面这些读法已经排好，页面只要做到：

- 列表 `useLibrary().ready` 就画，不等配置。要按给谁用分组的，用 `groupsOf(outline, rows)`；`outline` 是
  `undefined` 时（只有第一次打开）先画灰条。读到配置以后组和行的先后不变。
- `known` 以前 `grid` 是 `null` 不代表没有：不说「没给」，改给谁用的按钮先不能点。
- 后到的（谁在用的图标、数字、状态）给它留好位置，补上时行高不变。
- 自己独有的慢请求用 `data/order` 的 `readLater(() => call(…))` 包一层。

自己独有的（一次预览、一份历史）用 `useLoad` 或 `common/entry/reading.ts` 的 `useKept`。改东西一律
`useLocalAction()`：它负责弹核对、到 App 里确认、作废以后重来，一步都不要自己绕开。

## 条目页共用的

从 `../entry` 拿。用法看 `prompts/Prompt.tsx`（看和写）和 `prompts/New.tsx`（新建）。

| 用                                                                | 做什么                                                                                                               |
| ----------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| `<Who row locked editable onSaved>`                               | 名字下面那句「给谁用」，点开改。`locked`：正文没存，先不让改                                                         |
| `<WhoDraft kind value onChange>` `placedNew()` `changesOf()`      | 新建时选给谁用；存的时候用 `placing(kind, id, changesOf(grid, { kind, sets: [] }, placed))`                          |
| `useEditing({ draft, edit, before, gone, label })` `<EditorBar>`  | 改一段内容从写到存：影响算好才能存、确认、存完到哪了、撤销、放弃先问。`draft` 是 `common/entry/text.ts` 的 `useText` |
| `<Choose draft>`                                                  | 两边都改了（`editing.torn`），并排选一份                                                                             |
| `<Rename>` `<Remove>` `<Encrypt>` `<Locked>`                      | 改英文名、删掉、加密的弹窗，加密过的条目页                                                                           |
| `useSaving(about)`                                                | 上面都不合用时：`save([步骤])` 一步一步存，`act(方法, 参数)` 做别的。没做成的话画 `<Trouble saving>`                 |
| `<EntryBar after busy …>`                                         | 只有「存完到哪了」、没有编辑器的页。`After` 就是 `{ what, saved, head, undo }`                                       |
| `<ImpactState>` `<ImpactOf>` `reachText()` `refusal()`            | 影响：算不出或填错、展开的全部、一句话、本机服务不收的原因                                                           |
| `<Marks grid outline row>` 和 `data` 的 `groupsOf(outline, rows)` | 列表里「谁在用」那几格（没读到时留着位置），按给谁用分组                                                             |
| `<WhoFields kind value onChange>` `placing()`                     | 弹窗和整页里直接摆出来的格子；几条一起放进去                                                                         |
| `<Settings meta note onChange>` `valueIn()` `withValue()`         | 开头 `---` 里的设置：原文，和其中一项（标题、什么时候用）                                                            |
| `useView(can)` `<ViewSwitch>`                                     | 看还是写，记着上次的，⌘E                                                                                             |

## 换页

- 地址：`<a className="link" href={to("skills", id)}>`，点了由外壳接管。代码里换页用 `useGo()`。
- 当前地址：`useRoute()` 给 `{ page, path }`。二级页面写在 `path` 里，这样能前进后退、能直接打开。
- 有没保存的内容：`useDraft(dirty, "「名字」")`。离开时自动会问，不用自己弹。编辑器要用 `key={id}`，换一条就是新的。
- 刚存好马上要换页：`go(address, { asked: true })`。

## 样子

- 五种版式：`Split`、`Page`、`settings`（设置）、`start`（引导）、`with-tree`（技能里的文件）。
- 列表行写 `data-row`，搜索框用 `Search`，上下键和 `/` 就都有了。
- 直接用 `src/common` 里的组件（放行清单、变量表单、出错提示）时外面包 `<Reused>`。
- 三种状态都要有：读取中 `Bones`、空 `Empty`、出错 `<Reused><ErrorNotice …/></Reused>`。读到一半失败时，旧的内容留在屏幕上。

## 用例

写在被测文件旁边，重点看行为：保存、确认、出错、没保存就离开。三种，按要查的东西挑：

| 文件名            | 后面是谁                                             | 用来查                                       |
| ----------------- | ---------------------------------------------------- | -------------------------------------------- |
| `*.test.tsx`      | `src/shell/fake.testing.ts` 的假后端，记得住写进去的 | 一页自己的行为，要什么情况就造什么情况       |
| `*.web.test.tsx`  | 真的 CLI 和网页桥，临时 HOME                         | 浏览器里能看不能批，权限不够时怎么说         |
| `*.real.test.tsx` | 真的 CLI 走 App 那条路，终端顶替系统弹窗             | 从点按钮到文件落地的整条路，要带机主验证替身 |

- 还有 `src/pages/scripted.testing.tsx`：回答全写死，适合状态多、和写入无关的。
- 后两种用 `src/common/lab.testing.ts` 的 `Lab` 搭库、改文件，用 `real.testing.tsx` 里的 `open`
  （打开一个地址）、`browse`（在浏览器里打开）、`pick`（待处理里挑一件）、`menu`（「⋯」里挑一项）、
  `fill`、`choose`、`click`、`answer`（页面上那个「去确认」）、`says`、`holds` 操作页面。
- 带密钥的用 `src/common/secrets.testing.ts` 搭：两条连接、一张桌子、几个要启动的程序。
- 只用临时文件夹和虚构内容，不碰真的 agent 目录和库。
