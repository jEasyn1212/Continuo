# C2 接线说明

## D1 服务和 CLI

- 服务注册表可以先查 `v2::secrets::publish::handler(method)`，有值就返回对应的 `Handler`。正式入口继续用 `Service::call`。测试用 `call_with` 走同一套权限、参数、两次预览、本机确认、锁和恢复流程。C2 没有改注册表或操作目录。
- CLI 在 `src/v2/mod.rs` 声明 `mod encrypt;`，把 `encrypt` 之后的参数切片给 `encrypt::parse`，用返回的 method 和 params 构造现有 `Command`。支持 `continuo encrypt notes/work-domain.md` 和 `continuo encrypt skills/paper`。知识库调用相同的 `library.encrypt`，传 `kind` 和 `id`。解析器不打开命令行路径。没有跳过确认或输入口令的参数。
- `library.encrypt`、`recovery.create`、`secret.forget` 的事务会访问网络和设备密钥，建议将 catalog 权限统一为 WNA。处理器已在发布前检查两项权限。需要接入的其他操作是 `secret.list / set / publish`、`device.list / confirm_recipient`。按简版配对规则也实现了目录中原列 M2 的 `device.request / approve / revoke`，由 D1 决定入口可见性。所有修改都要求绑定到真实计划的本机确认。
- `LocalConfirmer` 目前只能接收确认请求。建议为本机交互宿主增加安全输入回调。现阶段由 App 或 TTY 实现 `secrets::envelope::LocalInput`，在同一线程用 `publish::with_local_input(input, || service.call(...))` 包住一次同步调用。手动录入关闭回显。仅在本机显示生成的六组口令一次，提醒分开保管，再回输整串。任何口令、私钥或真实密钥值都不能写入普通确认框、JSON、日志、参数、SQLite 或浏览器响应。Web、MCP 和后台不能提供该回调。输入回调不代替授权。
- `recovery.create` 首次建立独立恢复身份。在新 HOME 已加入库且没有批准记录时，已有名单触发口令恢复，需新的设备 ID。已批准设备再次调用会更换恢复密钥对并重加密全部业务文件。确认界面要区分恢复和轮换。旧口令仍可能解开历史版本。撤销前先收回 Git 访问权，再轮换对方见过的业务凭据。

## 本机存储和同步

首次选择密钥库可在本机执行 `continuo device setup --backend file` 或 `--backend keychain`。服务操作 `device.setup` 要求在本机交互确认。已有设备不允许自动换库。默认使用 macOS Keychain，先禁用交互，锁定或不可访问时暂停。明确选 `identity::Backend::File` 后，文件为当前配置根下的 `keys/device.key`，权限 0600。首次生成设备钥匙时会通过 A3 将 A6 的 `keychain:continuo` 占位符换成实际引用，保留其他配置。尚无布局时不创建残缺的 local.toml。A6 以后首次写入 local.toml 时可沿用已选后端的 `reference()`。

首次加入库，C1 接收和整合时可传 `&|r| publish::review_join(&staging, r)`。这个回调只准许校验隔离的初始树，不会批准名单。仍须通过 C1 的远端确认和首次检出审批。平常同步在事务锁下打开 `Vault`，将 `&|r| vault.check(&lock, r)` 传给 C1 的 `fetch_incoming`、`integrate` 和普通 `push_checked`。暂停后重新打开 Vault，`device.list` 的 `review` 显示待审名单。核对批准设备和指纹后本机调用 `device.confirm_recipient`，再重新拉取。相同代数但名单不同、名单倒退或本机已被移除时禁止确认。遇到普通内容冲突，先处理名单，再回到 C1 的逐项冲突处理。

`secret.set` 离线只保存设备密钥加密的草稿。通常发布要求远端与隔离区 main 一致。新设备有未推送的普通提交时，`recovery.create` 或 `device.request` 会仅在已核验的远端基线上发布入名单所需的变更，本机 main 和活跃树均保留。配对时先在可信设备上核对并批准，再在申请设备核对新名单。入名单后执行 `sync.run`，原提交按正常规则合并推送，内容冲突仍需本机处理。生成一个子提交，整树扫描后立刻推送。普通同步不能夹带未发布的敏感历史。竞推后保留草稿，复核远端，丢弃确定未发出的本机子提交。推送结果未知时停止安装和其他修改。`sync.run` 的第一步用 `Vault::settle(&lock)` 了结它：复核远端、父提交和实际变更的每个文件，已经推上就收尾，远端没动就把同一个提交再推一次，远端已经往前走就退回。无法判定时继续暂停，下一轮再核对。`Vault::reconcile(&lock)` 只看不推。人的那一半在 `give_up.rs`（放弃，或在远端被退回后再推一次）和 `record.rs`（`device.json` 坏了时重建），入口都是 `sync.repair`。扫描发现污染历史走 C1 已实现的隔离引用、`rebuild_binding` 和 `rebuild`，不能重放旧名单的密文。

设备私钥和受保护的状态文件不进原生写入器的明文备份。前者通过选定的密钥库保存，后者在锁下私有临时文件写入、同步、原子替换并回读。Git 写入全走 C1 的 Staging，原生副本和本机配置写入全走 A3。清单记录代数和落盘摘要，无法独立证明实际收件人。名单未签名，仍须现场核对指纹。

## B7、C3、C4 和知识库

- B7 复用 `secrets::encrypt::preview(first)`。首次导入把加密选择放在提交之前。当前 `library.encrypt` 读取活跃库里已审核的源或尚未跟踪的首次源。原生导入根里的候选不要先提交明文。若 B7 直接从导入计划发布，需由集成人把已审候选字节和摘要接进同一事务，不能把本机路径作为请求参数传给 Git。后加密在预览和结果中都提示历史仍可见。
- C3 继续独占 `secret.grant`。没有向外提供按 ID 读密钥明文的接口。待授权指纹类型落定后，在 `secrets` 内以验证过的放行凭证限制一次性解密和写入。密钥目标、程序与参数、远端和字段发生变化必须重新放行。
- C4 决定生效版本。发布只推进隔离区，保留原活跃树。加密技能用 `Vault::copy_binding` 绑定已审密文和新安装目录，本机确认后调用 `install_copy`。先校验完整 tar，再由 A3 创建 out 下 0700 的版本目录和独立副本，回读字节及模式。目标必须是全新的目录，现有版本和手改不会被覆盖。不要给密文创建技能软链。


## 收件人核对和首次加密

设备名单确认按本机上次确认的提交和名单摘要比较。确认页列出新增、移除、换钥、批准方变化和恢复公钥变化。仓库的批准方标注未经签名，不能用它证明本机批准过某个设备。本机只在核实已发布的准确子提交后记录本机批准条目的指纹，移除时一并删除。旧版本若没有对应签发记录，不能靠重新点一次确认补写。新设备 ID 要避开保留标记 `init` 和 `recovery`。配对码为八组各四位十六进制数，请完整核对。新设备同步不会因未加入名单留下永久暂停，加入操作需重新核对远端才能清理旧版暂停。

首次加密未跟踪的文件或技能时，确认页列出将从活跃树移除的明文。只有核实密文已推至批准的远端，才按本机待决事务中绑定的工作树身份、检出版本和原节点摘要通过 A3 删除。结果未知时原文留在原处，先通过 A3 恢复写入日志，再由下一轮同步了结。已核实发布后若原文件被手改或本机清理失败，结束发布事务并返回 `external_change` 和 `published: true`。清理报错时另附 `cleanup_error` 原因码。提示用户核对本机明文，后续恢复不重复清理或推送。A3 的本机私有备份仍可能含原文，不能把这类清理回执当作普通原生配置回滚。已经提交的明文仍按原流程在同一 Git 提交中删除，历史可见，活跃树切换由 C4 负责。
