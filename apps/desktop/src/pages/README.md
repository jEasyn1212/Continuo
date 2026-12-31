# 新页面怎么写

规范是 `docs/interface-design.md`，样稿和它是同一份 css。照着「提示词」写（`src/pages/prompts/`，做好以前先看样稿）。

## 一人一个目录

| 目录           | 放什么                             | 顶替的旧页面                                                                                  |
| -------------- | ---------------------------------- | --------------------------------------------------------------------------------------------- |
| `prompts/`     | 提示词                             | `library/` 里文字类的                                                                         |
| `skills/`      | 技能                               | `library/` 里技能类的、从链接添加、第三方更新                                                 |
| `connections/` | MCP 连接、用密钥                   | `library/` 里连接类的、`sync/Devices.tsx` 里放行的部分                                        |
| `agents/`      | 每份配置读到什么、写成什么样、历史 | `machine/`、`library/Reads.tsx`                                                               |
| `todo/`        | 等你处理                           | `sync/Waiting.tsx`、`machine/LocalEdit.tsx`、`machine/Interrupted.tsx` 等                     |
| `sync/`        | 同步和记录                         | `sync/Overview.tsx`、`sync/Records.tsx`                                                       |
| `settings/`    | 设置六项                           | `sync/Devices.tsx`、`machine/Layouts.tsx`、`machine/Variables.tsx`、`machine/Takeover.tsx` 等 |
| `start/`       | 第一次打开、再收一批、从仓库恢复   | `onboarding/`                                                                                 |

每个目录的 `index.tsx` 交出两样：`Page` 和 `ready`。页面做好、旧页面里的功能都对上了，把 `ready` 改成
`true`：⌘K、「去处理」这类按钮就会带到新页面，不再去旧界面。样式写在同目录的 css 里，外面包
`:where(.ui) { … }`，颜色、字号、圆角、间距只用变量（`src/design/design.test.ts` 会查）。

目录里的东西自己随便改。**下面这些是共用的，要改告诉做地基的人，不要自己动。**

## 共用的文件，不要改

| 文件                                                                                   | 管什么                                                     |
| -------------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| `src/design/**`                                                                        | 变量、组件、版式。页面只从 `../../design` 拿               |
| `src/data/**`                                                                          | 几页都要读的东西。页面只从 `../../data` 拿                 |
| `src/shell/**`                                                                         | 侧栏、地址、⌘K、旧界面入口、假后端 `fake.testing.ts`       |
| `src/pages/entry/**`                                                                   | 三类条目共用的，见下面「条目页共用的」                     |
| `src/api.ts`、`src/operations.ts`、`src/common/**`                                     | 确认、没保存就离开、出错说明、存到哪一步、等决定的怎么分组 |
| `src/App.tsx`、`src/Navigation.tsx`、`src/style.css`、`old-pages.ts`、`vite.config.ts` | 旧界面还要用                                               |
| `src/library/**`、`src/machine/**`、`src/sync/**`、`src/onboarding/**`                 | 旧页面。里面算东西的函数可以引，页面和组件不动             |
| `package.json`、`src/main.tsx`、`docs/interface-design.md`                             |                                                            |

`src/pages/<目录>/*.css` 里已经有样稿同名的样式，是照着样稿来的，可以直接用、也可以改。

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

自己独有的（一次预览、一份历史）用 `useLoad` 或 `library/reading.ts` 的 `useKept`。改东西一律
`useLocalAction()`：它负责弹核对、到 App 里确认、作废以后重来，一步都不要自己绕开。

## 条目页共用的

从 `../entry` 拿。用法看 `prompts/Prompt.tsx`（看和写）和 `prompts/New.tsx`（新建）。

| 用                                                                | 做什么                                                                                                         |
| ----------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `<Who row locked editable onSaved>`                               | 名字下面那句「给谁用」，点开改。`locked`：正文没存，先不让改                                                   |
| `<WhoDraft kind value onChange>` `placedNew()` `changesOf()`      | 新建时选给谁用；存的时候用 `placing(kind, id, changesOf(grid, { kind, sets: [] }, placed))`                    |
| `useEditing({ draft, edit, before, gone, label })` `<EditorBar>`  | 改一段内容从写到存：影响算好才能存、确认、存完到哪了、撤销、放弃先问。`draft` 是 `library/Editor` 的 `useText` |
| `<Choose draft>`                                                  | 两边都改了（`editing.torn`），并排选一份                                                                       |
| `<Rename>` `<Remove>` `<Encrypt>` `<Locked>`                      | 改英文名、删掉、加密的弹窗，加密过的条目页                                                                     |
| `useSaving(about)`                                                | 上面都不合用时：`save([步骤])` 一步一步存，`act(方法, 参数)` 做别的。没做成的话画 `<Trouble saving>`           |
| `<EntryBar after busy …>`                                         | 只有「存完到哪了」、没有编辑器的页。`After` 就是 `{ what, saved, head, undo }`                                 |
| `<ImpactState>` `<ImpactOf>` `reachText()` `refusal()`            | 影响：算不出或填错、展开的全部、一句话、本机服务不收的原因                                                     |
| `<Marks grid outline row>` 和 `data` 的 `groupsOf(outline, rows)` | 列表里「谁在用」那几格（没读到时留着位置），按给谁用分组                                                       |
| `<WhoFields kind value onChange>` `placing()`                     | 弹窗和整页里直接摆出来的格子；几条一起放进去                                                                   |
| `<Settings meta note onChange>` `valueIn()` `withValue()`         | 开头 `---` 里的设置：原文，和其中一项（标题、什么时候用）                                                      |
| `useView(can)` `<ViewSwitch>`                                     | 看还是写，记着上次的，⌘E                                                                                       |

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

`src/shell/fake.testing.ts` 是假后端，记得住写进去的东西，整个新外壳跑在上面（看 `shell.test.tsx`）。
新页面的用例重点看行为：保存、确认、出错、没保存就离开。旧页面的用例先留着，旧页面删的时候一起删。
