# Codex CLI 契约样本

所有内容均为虚构。运行 `cargo test --test v2_b5_codex` 时，测试把纸馆样例复制到临时 HOME，按原样例的文件摘要交给 B1，分别生成共用、工作和个人落点。测试通过 B3 宿主装载本清单，D1 负责登记到 `first_party::BUILTIN`。

| 原生样本 | 导入与渲染预期 |
|---|---|
| `AGENTS.md` | 共用正文只写一次，受管块外原文不动 |
| `work.config.toml`、`personal.config.toml` | 顶层 `developer_instructions` 按 profile 分开导入。工作图注只生成索引，个人手动项不注入 |
| `config.toml` | 保留项目、插件、钩子、注释与馆员维护的 stdio 打印服务。导入时只传可移植字段 |
| `archive.toml` | 独立来源的 HTTP 连接。导入后只让工作组合引用，写入全局前列出个人等读者并要求本机确认 |

原生格式依据 [Profile 配置](https://developers.openai.com/codex/config-advanced/)、[指令发现顺序](https://developers.openai.com/codex/guides/agents-md/)、[用户技能与软链](https://developers.openai.com/codex/skills/) 和 [MCP 字段](https://developers.openai.com/codex/mcp/)。版本取自终稿 §6.8。未验证桌面端读取 profile 的行为。宿主若发现非空的全局 `AGENTS.override.md`，需提示共用指令被遮蔽，暂停该落点。

## 集成时需复验的边界

- B1 的纸馆连接返回 `fields.x.codex.startup_timeout_sec`。直接传给 B3 会丢掉超时设置。测试显式选择并校验本家扩展。D1 应在宿主过滤前统一选取 `x[agent]` 并校验，导入时反向包回 `x.<agent>`。
- 在 `config.toml` 上添加 `archive.toml` 的两个请求头子表，第二次规划会移动子表，内容等价但仍有字节差异。仅用 Bearer 环境变量时实测零写入。B3 的 `structured::apply_toml` 可在目标值相同时直接返回原字节。修改值时需保留已有表位置、键和值的注释，避免整表替换。当前同值重写会去掉受管表内 URL 行尾的注释。未接管的同名表和手工新增的原生键分别由所有权和漂移检查阻断。
- B3 版本解析会剥离预发布后缀，`0.177.4-rc.1` 会命中 `=0.177.4`。建议 B3 保留预发布标识做精确匹配，宿主对无法核实的构建或能力设置 `read_only`。
- 两个人格导入候选共用 `codex-persona`，B7 应按来源文件和 profile 区分。按需索引含本机路径，收回时先拆出正文，禁止原样提交。密钥句柄只供预览，C3 仍需按目标核对放行。
