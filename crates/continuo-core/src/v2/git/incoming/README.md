# C1 接线说明

所有接口由 `v2::git::publish` 导出。代码分在 `incoming/`、`conflict/`、`history/` 和 `publish/`，共享 `Staging` 的私有索引和校验逻辑，不需要改 `git/mod.rs`。下面各步都在服务层的同一套 `LocalPaths` 和 `PathGuard` 下运行。用 `with_host` 传入本机目录和已知的库 ID。每个修改阶段重新拿 `TxLock`，用户看预览时不持锁。

## D1 的服务入口

- `repo.join` 先用 `Staging::init` 建空 bare 仓，再用 `preview_remote` 取得远端审批计划。首次加入只把对象取入隔离引用。服务显示地址、库 ID 和可见性，按 `RemotePlan::binding()` 在本机确认。若 `needs_privacy_attestation()` 给出了原因，把原因写出来，并明确要求确认这是私有仓。调用 `approve_remote` 后按下文接收，首次建活跃树需再按 `Incoming::join_binding` 核准目标和版本，执行 `finish_join`，最后由服务写 `repo.toml`。中断后重新取计划并复核，已有工作树必须指向同一版本且没有手改。
- `repo.init` 在 `repo.toml` 缺失且隔离区已存在时，先读 `staged_repo_id`，复核或重新确认设备、目录、库 ID 和远端。空隔离区可以用新生成的 ID，已有提交仅接受完全一致的空库初始树。调用 `resume_init`，核对返回的提交和工作树后补写服务记录。若在设置远端之前中断，先按无远端恢复初始树，再走远端审批。
- 更换远端也走 `preview_remote` 和 `approve_remote`。建议登记本机管理操作 `repo.remote`。A6 的 `set_remote` 仅保留首次本地 bare 仓初始化和同一批准的重试。旧的 `state/remote.toml` 缺少仓库身份，不能据此自动补批。Git 层在 `state/git/remote.json` 分别保存目的地批准和各地址的可信提交，换回旧地址仍检查原有基线。
- 建议为 `sync.resolve`、`sync.repair`、`sync.rebuild` 登记本机确认操作。确认凭证由服务用计划自身的 binding 授权。涉及高风险效果时仍需 C4 的逐资源审批。客户端只提交选择或摘要，不能提交 `Confirmation`、函数或自行构造的计划。

## 接收、合并与生效

1. 从本机保存记录取得 `Drafts`，键为仓内路径，值为当前版本摘要，包含防抖期草稿和待审源改动。调用 `fetch_incoming`。空远端首次发布走已批准的推送路径，不对缺失的既有分支做初始化。
2. 若 `overlapping_drafts()` 非空，先在原基线上保全和处理草稿，再重新取计划。若 `conflicts()` 非空，根据 `base()`、`local()`、`remote()` 和 `logical_entry` 列出三方内容及引用者。展示前脱敏。每个冲突选择一个 `Side`，按 `resolution_binding` 取得本机授权。决议以完整逻辑条目为单位。
3. 锁内重新读取当前草稿版本，调用 `integrate`。无冲突传空选择和空凭证。成功仅推进隔离区的 `main`。用返回的提交和生效清单生成真实渲染计划。C4 决定哪些资源继续冻结以及何时切换工作树，原生写入走 A3。常规同步不调用 `finish_join`。
   `sync.run` 走拆开的版本，联网时不持 `TxLock`：`observe`（取到 `refs/continuo/fetched`）→ 锁内 `receive`、`integrate_fetched`、`outgoing` → `send`（没有回应时 `arrived` 查结果）→ 锁内 `record_sent`。顺序和理由见 `service/round_ops.rs`。
4. `push_exact` 的默认名单策略阻止名单变化及任何未发布敏感历史。C2 可通过 `push_checked` 提供同一份宿主回调。发生竞推先重新取远端，发布结果未知时由 C3 复检。

## C2 回调

A0 尚无名单检查类型。建议 D1 将包内 `RecipientCheck`、`RecipientReview` 和 `RecipientVersion` 提升到 `contract/`。接收、合并复核、发布都应传同一检查器。暂用 `pause_on_recipient_change`。回调拿到本机和远端的提交 ID、名单代数和原始名单字节的 SHA-256，发布还带有外发历史是否动过敏感项的标志。C2 用提交 ID 读取名单对象，核对实际成员集合、本机批准指纹、撤销和串行发布状态。原始文件摘要不能证明授权。

## 异常恢复

- `preview_repair` 和 `repair` 复核主分支、工作树、待续记录及可信历史。选择 `ResumeImport` 时，只允许退回核实过的本机未完成导入，再按原请求走 A6 的续做。选择 `Abandon` 时，隔离未推送分支并退回工作树所在提交，服务仅可清除与 `abandoned_record()` 摘要仍相同的待续记录。无记录的 `ReviewMain` 仅返回复验后的候选，交 C4 处理。已发布历史不允许回退。
- 推送扫描拒绝污染历史时，旧头保存在本机 `refs/continuo/quarantine/<oid>`。用可信远端为父提交生成经审核的精确 `RepoChangeset`，按 `rebuild_binding` 核准后调用 `rebuild`。没有可信基线或远端已经变化时暂停。重建不会直接切换工作树或发布。
