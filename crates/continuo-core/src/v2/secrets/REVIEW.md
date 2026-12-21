# C2 和 C3 交叉审查修复

基线为批次分支的 `e429fd1`。审查员的 8 个 C2 和 4 个 C3 用例复用现有试验环境，改成验证安全结果的断言。伪造批准的测试要求拒绝确认和发布，脚本测试使用两个无副作用的版本。未使用真实配置、登录钥匙串或真实密钥。

## 合并前五项

| 项 | 处理 | 主要回归用例 |
|---|---|---|
| 1 | 对照本地已确认提交逐项列出变化。只接受与本机实际批准、发布成功的设备记录完全相符的本机归属 | `review_forged_local_approval_blocks_confirmation_and_publication`、`confirmation_highlights_changed_device_and_recovery_keys_before_approval`、`review_offline_third_device_never_encrypts_to_revoked_device` |
| 2 | 未入会时允许核验同步。配对或恢复先核对最新远端，再清理旧版非成员暂停 | `review_sync_before_pairing_or_recovery_does_not_stick`、`review_legacy_nonmember_pause_is_cleared_after_fresh_fetch` |
| 3 | 首次加密把明文清理纳入确认、待决事务和 A3 写入。仅在核实已发布后清理，遇到手改保留原件 | `review_first_encrypt_removes_untracked_plaintext_from_active_tree`、`first_encrypt_does_not_remove_an_unrelated_grant`、`cleanup_rechecks_edits_before_removing_any_file_and_is_replayable` |
| 4 | 绑定库内脚本字节、执行位、相关历史及本机程序绝对路径和摘要。解析不了就暂停 | `review_program_content_in_library_requires_fresh_grant`、`local_executable_must_be_pinned_and_unchanged` |
| 5 | 配对码扩展为 128 位，绑定库 ID、请求号、公钥 | `pairing_code_binds_repo_request_and_key_with_128_bits` |

## 后续项处理

| 项 | 本分支处理 |
|---|---|
| 6 | 本地未推、工作树落后、无关未跟踪文件只暂停，不清除指纹。三项分别测试，仍拒绝实际手改 |
| 7 | 分开提示交互受限、认证失败和默认钥匙串不可用。测试覆盖错误分类与独立模拟密钥库 |
| 8 | 区分包装格式、口令或包装验证、无法解密的业务路径。保留整批失败保护，不自动丢条目 |
| 9 | 按已知长度预分配解密和读取缓冲，在退出时清理宿主持有的临时 JSON、写入前后内容及查询编码。A3 仍保留私有备份，第三方库和序列化器的内部副本不在清理保证内 |
| 10 | 引入全部 12 个反例，补测原设备能读重加密结果、口令回输错误码和重试、确认摘要、清理重放 |
| 11 | 在预览前拒绝缺少网络或管理权限的发布。目录权限需 D1 调整 |
| 12 | 有密钥的 HTTP 请求只接受 HTTPS，覆盖请求头及查询参数 |
| 13 | 绑定相关路径完整历史的去重、排序提交集合，取消按时间取首项 |
| 14 | 报错指明落后草稿的 ID，保持草稿和仓库不变。丢弃单条草稿需独立授权操作 |
| 15 | 保留重名和目录冲突检查，NFC 归一化待集成人批准依赖 |
| 16 | 解密前和写入前双重复核。正式服务及 CLI 注册和二进制端到端用例归 D1 |

## 供集成人写入 docs/m1-interfaces.md §6 的待办

| 来源 | 内容 | 谁、什么时候之前 |
|---|---|---|
| C2 审查 7 | 在独立 macOS 测试用户中注入临时钥匙串，覆盖锁定、拒绝交互、签名 ACL 和读回，不能打开登录钥匙串 | C2、打包方，签名构建验收前 |
| C2 审查 8、14 | 单独设计本机确认的部分恢复、丢失条目标记和 `secret.discard_draft` 操作。不能静默跳过损坏条目 | C2、D1，开放对应操作前 |
| C2 审查 11、16 | 将 `library.encrypt`、`secret.forget`、`recovery.create` 改为 WNA，注册 C2/C3 服务与 CLI，增加实际二进制用例。首次加密的清理回执不得用于普通回滚 | D1，合并前 |
| C2 审查 15 | 审批并登记 Unicode 归一化依赖，tar 路径分量按 NFC 和大小写折叠判重，覆盖 APFS 等价路径 | C2、D1，跨文件系统验收前 |
| C3 审查 4、6、16 | 本机提供 `Host::programs` 可信程序映射。C4 在切换前冻结受影响的连接及脚本，调用 `inspect`，回滚走 `grants::rollback_plan` | D1、C4，接线前 |
