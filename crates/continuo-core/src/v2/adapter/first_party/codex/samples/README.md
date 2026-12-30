# Codex CLI 契约样本

所有内容均为虚构。运行 `cargo test --test v2_b5_codex` 时，测试把纸馆样例复制到临时 HOME，按原样例的文件摘要交给 B1，分别生成共用、工作和个人落点。测试通过 B3 宿主装载本清单，D1 负责登记到 `first_party::BUILTIN`。

| 原生样本 | 导入与渲染预期 |
|---|---|
| `AGENTS.md` | 共用正文只写一次，受管块外原文不动 |
| `work.config.toml`、`personal.config.toml` | 顶层 `developer_instructions` 按 profile 分开导入。工作图注只生成索引，个人手动项不注入 |
| `config.toml` | 保留项目、插件、钩子、注释与馆员维护的 stdio 打印服务。导入时只传可移植字段 |
| `archive.toml` | 独立来源的 HTTP 连接。导入后只让工作组合引用，写入全局前列出个人等读者并要求本机确认 |

原生格式依据 [Profile 配置](https://developers.openai.com/codex/config-advanced/)、[指令发现顺序](https://developers.openai.com/codex/guides/agents-md/)、[用户技能与软链](https://developers.openai.com/codex/skills/) 和 [MCP 字段](https://developers.openai.com/codex/mcp/)。版本取自终稿 §6.8。未验证桌面端读取 profile 的行为。宿主若发现非空的全局 `AGENTS.override.md`，需提示共用指令被遮蔽，暂停该落点。

## 回归测试

运行 `cargo test --test v2_b5_codex --test v2_b5_structured` 可复验下列行为。

- B1 从纸馆连接的 `x.codex` 取出本家选项，交给 B3 的 `fields.x.startup_timeout_sec` 为 30。Hermes 也会收到该连接，但收不到 Codex 的选项。
- 在 `config.toml` 上添加 `archive.toml` 的两个请求头子表，已有表保持原顺序，第二次应用零写入。修改 URL 和嵌套请求头时，保留行尾注释、空白与原有子表位置。JSON、TOML、YAML 同值更新或删除缺失键均保留原字节。
- 清单支持 `>=0.177.4, <1.0`，实际试过的是 `0.177.4`。`0.177.4-rc.1` 不能命中 `=0.177.4`，也不能被覆盖正式版的宽泛范围放行。预发布版须在清单中明确匹配。宿主对无法核实的构建或能力设置 `read_only`。

## 集成时需复验的边界

- 两个人格导入候选共用 `codex-persona`，B7 应按来源文件和 profile 区分。按需索引含本机路径，收回时先拆出正文，禁止原样提交。密钥句柄只供预览，C3 仍需按目标核对放行。
