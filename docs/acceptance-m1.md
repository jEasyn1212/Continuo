# M1 发布验收对照表

对照的代码：起初是 `jEasyn1212/m1-ui` 4bf14ec，标了「已过」的行对照 `m1-ui` b81bb21、`m1-files-fixes` c045c67 加上本分支（2026-12-24）。之后合进来的改动哪些要重验，见 §10。退出项 ①–⑪ 的措辞以 `docs/proposals/core-model-v2.md` §12 的 M1 一行为准，失败矩阵和接管演练以 `docs/plan-m1.md` 为准。

## 1. 怎么读这张表

**算「证明了」的条件**：用例走 `Service::call`（或 CLI、Web 桥接、App 的两个命令），读写真实的临时文件，用真实的 git 和临时 bare 仓。只驱动内部部件（`Takeover`、`Engine`、`Writer`、`Staging`）的用例标「内层」，不算。拿不准的算缺。

有一处要知道：不少服务层用例改知识库内容时，用的是测试辅助函数（`reviewed…`，直接提交并移动暂存区的 `main`），没有走 `library.write`。它们证明的是后半段：同步、分级、写入。从编辑到推送的整条线要靠 G1。

**谁来验**

| 类 | 含义 | 现在做不做 |
|---|---|---|
| 甲 | 自动能验 | 第二步补 |
| 乙 | 要真 App 窗口或系统验证框，铲屎官得在场 | 步骤在 `docs/acceptance-m1-owner.md` |
| 丙 | 要真实的 GitHub 私有仓 | 同上 |

**用例名写法**：`v2_c4_wiring::名字` 在 `crates/continuo-core/tests/v2_c4_wiring.rs`，其余类推；`v2_smoke` 在 `crates/continuo-cli/tests/`；`machine/takeover.real`、`sync/service` 这类在 `apps/desktop/src/` 下的同名 `.test.tsx`；`web/server` 是 `apps/desktop/web/server.test.mjs`。

## 2. 总览

| 编号 | 结论 | 最要紧的缺口 | 补的编号 | 乙 / 丙 |
|---|---|---|---|---|
| ① 三家一次接管 | 自动能验的已证明 | | G4 G5 G23 已过 | 乙 7.7 |
| ② 5 处和 3 处 | 已证明 | | G3 已过 | |
| ③ 二次零写入 | 已证明 | | | |
| ④ 手改能收回 | 已证明 | | G13 已过 | |
| ⑤ 每个落点可回滚，中断可恢复 | 已证明 | | G6 G7 已过 | |
| ⑥ 两台电脑 | 自动能验的已证明 | 真实 GitHub | G1 G8 G20 已过 | 丙 8.4 |
| ⑦ GitHub 可读，假密钥不外泄 | 自动能验的已证明 | 真实 GitHub | G10 已过 | 丙 8.1–8.6 |
| ⑧ 换地址前不给密钥 | 已证明 | | G11 已过 | |
| ⑨ 四个入口结果一致 | 自动能验的已证明 | 真窗口 | G2 已过 | 乙 7.1 7.5 |
| ⑩ 自动应用、撤回、冻结 | 自动能验的已证明 | 真 App 开着等一轮 | G9 已过 | 乙 7.4 |
| ⑪ 三种中断后重启 | 已证明 | | G9 G12 已过 | |
| 失败矩阵 7 行 | 已证明 | 见 §4 | G9 G12 G14–G19 已过 | |
| C5 接管演练 | 自动能验的已证明 | 见 §5 | G4 G5 已过 | 乙 7.7 |

查出的产品问题在 §9，其中 P1、P2、P8、P9、P10 会挡住真机切换：都已经在 `m1-ui`。P20 也改好了，数字见 §9.1。逐条对到真实记录的表在 §11。

## 3. 退出项 ①–⑪

### ① Mini 三家一次接管

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 一份预览、一次确认，覆盖 7 个指令落点、技能、第三方快照、MCP | 指令：`v2_import_layout::taking_over_after_the_import_leaves_each_text_once`（七个落点）、`v2_c4_wiring::three_agents_are_taken_over_and_reverted_through_the_service`（三家，MCP 和批处理入口被拒，要机主验证）。技能：`v2_sync_wiring::takeover_skills::imported_skill_directories_are_taken_over_settled_and_given_back`。页面：`machine/takeover.real`、`machine/machine` 的 “Three agents are taken over…”；四类内容合在同一次接管里：`m1::takeover::everything_is_taken_over_at_once_or_not_at_all` | | G4 |
| 完成后每份内容只有一份 | `v2_import_layout::taking_over_after…`、`takeover_skills::renamed_edited_and_linked_imports_leave_no_second_copy`；Mini 的目录形状（第二个 Claude 根的 `skills` 软链回第一个）：`v2_sync_wiring::takeover_skills::shared` | | G23 |
| 有不能接管的，整体停在预览 | `v2_c4_wiring::takeover_is_previewed_on_one_page_and_only_confirmed_locally` | | |
| 列出旧工具的手动入口和停用办法 | 同上（5 个入口）；页面 `machine/machine` 的 “Taking over is one page…” | | |
| 旧标记被写回：报警，暂停相关落点 | Codex 正文：`v2_c4_wiring::legacy_write_back_after_a_takeover_is_reported_and_never_overwritten`、`v2_c4_wiring::local_ops::write_back_is_recorded_by_a_sync_only_and_once`；七个落点、技能软链指回旧仓、`.my-hub-generated` 重新出现：`m1::takeover::what_an_earlier_tool_writes_back_is_reported_and_stops_only_that_landing`；停着不写、清掉以后自己恢复、人自己应用、共用文件的一起停：`v2_import_layout` 的 `written_back` 四条 | | G5 |
| 三家里有一家写不了，或者写到最后、写到一半才失败：字节、链接、旧入口都回到原样，任务仓的合并驱动没变 | `m1::takeover::everything_is_taken_over_at_once_or_not_at_all`（确认期间分别把三家的目录设成只读，写之前就拦下，什么都没写；三家都写过以后最后一处写不进去，全部退回；任务仓的驱动、自动记忆目录也在比对里）；`m1::takeover::a_folder_that_closes_halfway_is_put_back_when_it_opens`（写完 Claude 才关掉 Hermes 的目录：能退的先退，目录开回来再退回一次就和接管前一样，人自己的空文件夹都在） | | G4 |
| 整批退回后每个文件和接管前一样 | `v2_c4_wiring::three_agents…`、`takeover_skills::…given_back`、`v2_sealed::rollback_and_takeover_give_back_the_original_files`、`machine/takeover.real` | | |

### ② App 改共用正文 5 处，工作正文 3 处

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 恰好 5 处、3 处 | `v2_import_layout::a_batch_import_reaches_the_seven_landings_of_the_format_document`、`taking_over_after…`；Web 页面 `library/library` 的 “Shared text reaches 5 places and work text 3, and saving changes just those”；整个 HOME 里没有别的文件变化：App 的两个命令：`m1.real` 的 “In the App a shared text changes exactly 5 files…” | | G3 |
| 在 App 里改 | App 的两个命令：`m1.real` 的 “In the App a shared text changes exactly 5 files…” | | G3 |

### ③ 同一版本第二次应用零写入

| 预期 | 真的证明了它的用例 | 还缺 |
|---|---|---|
| 写入数为 0，不要求确认，不留新回执 | `v2_smoke::batch_one_closed_loop_through_the_cli`、`v2_c4_wiring::applying_what_is_already_live_needs_no_confirmation_and_writes_nothing`（含脚本和 MCP）、`v2_c4_wiring::three_agents…`、`v2_import_layout`（七个落点）、`v2_sealed::encrypted_entries_reach_three_agents_on_two_machines`（两台）、`m1::mainline::a_library_goes_to_a_second_machine_and_an_edit_comes_back`（整个 HOME，两台） | 无 |

### ④ 手改能收回，不丢共用内容

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 显示两边差异和每种选法的后果 | `v2_c4_wiring::local_ops::a_hand_edit_is_shown_with_what_each_choice_would_do`、`an_edit_among_several_notes_is_shown_and_restored_but_never_claimed`、`a_hand_edited_connection_shows_key_names_only` | | |
| 收回、还原、不再管 | `v2_sync_wiring::a_reclaimed_hand_edit_syncs_without_repair_or_holds`、`a_reclaim_on_one_device_auto_applies_on_the_other`、`undo_never_takes_back_a_reclaimed_hand_edit`；页面 `machine/machine.real`；三家各一处：`m1::reclaim::a_hand_edit_of_each_agent_is_taken_into_the_library_and_reaches_the_others` | | G13 |
| 要本机确认 | `v2_d1::a_hand_edit_is_resolved_only_with_local_confirmation` | | |
| 收回共用正文后，其他落点也更新，共用内容不丢 | `m1::reclaim::a_hand_edit_of_each_agent_is_taken_into_the_library_and_reaches_the_others` | | G13 |
| 会让更多 agent 看到时先问 | 技能：`v2_library_ops::codex_landings::a_skill_that_reaches_another_profile_asks`；收回手改：同上一行 | | G13 |

### ⑤ 每个落点可回滚，写到一半能恢复

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 回滚先预览，只执行预览过的那次 | `v2_c4_wiring::local_ops::a_rollback_is_previewed_and_only_the_previewed_one_runs`、`v2_c4_wiring::apply_records_its_landing_and_rollback_reverts_it_with_the_files`；页面 `machine/machine.real` | | |
| 七个落点各自回滚，字节和权限位都还原 | Claude Code：`v2_smoke`；Codex：`v2_sealed::rollback_and_takeover…`；七个落点、两个技能和连接，按写入的倒序一个个退：`m1::files::every_landing_is_taken_back_to_what_was_there` | 退回以后，Continuo 建的空 `skills` 目录会留下，已同意不改 | G6 |
| 写到一半进程被杀，下次调用自动恢复 | 真的杀掉进程：`m1::killed::a_write_cut_short_is_undone_or_finished_by_the_next_one`（写第 1 个文件时、写到一半时；查出 P19，已修） | 恢复后同样会留下空的 `skills` 目录 | G7 |
| 恢复不了时说清是哪个文件、下一步做什么 | `v2_service::an_unresolvable_interrupted_write_says_where_and_what_next` | | |

### ⑥ 两台电脑经同一个仓

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 乙只凭仓库地址和恢复口令还原 | `v2_sealed::encrypted_entries_reach_three_agents_on_two_machines`（加入 → 口令 → 选布局 → 应用）、`v2_c2::service_encrypts_every_byte_and_fresh_home_recovers_all_three_kinds` | | |
| 没有口令只缺加密的部分 | `v2_sealed::a_machine_without_recovery_only_misses_the_encrypted_landing` | | |
| 甲导入 → 接管 → 改 → 推，乙改一条推回，甲收到，每个受管文件比对字节 | 分段有：`v2_sync_wiring::three_agents_import_select_apply_and_preview_takeover_through_the_service` 等；从头走到尾：`m1::mainline::a_library_goes_to_a_second_machine_and_an_edit_comes_back`；Codex 落点带密钥的连接：`m1::mainline::a_credential_is_released_to_a_file_several_landings_read` | | G1 |
| 一边删一边改，两种选法都能执行 | 只列出冲突：`v2_sync_wiring::the_sync_page_reads_changes_and_conflicts_without_leaking_or_writing`；执行：`m1::conflicts::a_deletion_against_an_edit_goes_either_way`；留下的条目回到组合里：`v2_c1::keeping_an_edited_entry_puts_it_back_where_its_deletion_took_it_out`、`v2_sync_wiring::a_skill_kept_against_its_deletion_goes_back_into_its_sets_and_still_asks` | | G8 |
| 待批的技能，agent 读到的仍是旧版 | `m1::freeze::a_script_and_a_command_from_the_other_machine_wait_for_this_one`、`m1::mainline::a_library_goes_to_a_second_machine_and_an_edit_comes_back`（经技能软链读字节） | | G9 |
| 两个向导接真实服务走完 | “再导入一些”：`onboarding/more.real`；首次导入、从私有仓恢复：`onboarding/first.real` | | G20 |

### ⑦ GitHub 上可读，密钥不外泄

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 含密钥的内容进不了提交 | `v2_smoke::credentials_are_never_read…`、`v2_service::credential_shaped_values_never_reach_an_envelope_or_a_prompt`、`sync/service` 的 “A check names the entry…” | | |
| 先提交后删除的也推不出去 | 隔离重建：`v2_sync_wiring::quarantine_then_rebuild…`；走服务的推送被拒：`m1::secrets::sweep`（接在主线后面） | | G10 |
| 加密条目的正文不从任何读接口出来 | `v2_sealed::no_operation_returns_the_text_of_an_encrypted_entry` | | |
| 假密钥不在提交、外发历史、日志、命令输出里 | `m1::secrets::sweep`（接在主线后面）：两边所有 git 对象、状态目录、各入口输出 | | G10 |
| 公开仓、换过的仓一律不推 | 用假 `gh`：`v2_net_lock::an_unverified_github_repository_says_why`、`a_github_repository_that_changed_before_the_push_gets_nothing` | 真实 GitHub | 丙 8.2 8.5 |
| 在 GitHub 网页上能读文字和技能 | 无 | 全部 | 丙 8.3 |

### ⑧ 换连接地址后，没批准前不给密钥

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 地址变了：原生配置不动；批准后仍不带密钥，直到重新放行 | Claude Code 的 HTTP 连接：`v2_sync_wiring::third_clone_added_header_stays_frozen_until_decide_then_grant`；页面 `library/connection.real`；三家的 HTTP 和本地命令型连接，换地址、换程序、换参数：`m1::connections::a_changed_address_or_program_gets_no_credential_until_it_is_released_again` | | G11 |

### ⑨ 四个入口结果一致，授权一致

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 同一份操作目录 | `v2_d1::four_entries_share_one_catalog_and_only_a_confirming_host_approves` | | |
| MCP、Web、后台不能自批 | `v2_mcp::mcp_is_read_only_by_default_and_never_confirms`、`v2_owner::automation_never_reaches_the_system_dialog`、`v2_library_ops::high_risk_edits_are_graded_and_never_approved_by_mcp`、`web/server`（10 条）、`sync/service`；每个会写的操作：`tests/grades` 的每一行（结果在 `alone/`） | | G2 |
| App 只能经原生对话框确认 | Tauri `main.rs` 的 `the_webview_binding_alone_never_confirms`、`a_high_risk_confirmation_needs_the_dialog_and_then_macos` | 真窗口 | 乙 7.1 |
| 同样的输入，结果和文件都一样 | `m1_interfaces::every_way_in_gives_the_same_answers_and_the_same_files`、`m1.real` 的 “Over HTTP the browser gets what the terminal gets, and may confirm nothing” | | G2 |

### ⑩ `text` 策略：文字自动，脚本和命令先冻结

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 文字自动应用，能撤回，撤回后不会又被写回 | `v2_sync_wiring::scheduled_receive_undo_pin_notices_and_rollback_refusal` | | |
| 撤回后对方再改同一条，先问 | `m1::freeze::a_script_and_a_command_from_the_other_machine_wait_for_this_one` | | G9 |
| 脚本改动先冻结，批准后才生效 | 单机：`v2_library_ops::connections_and_scripts_need_the_owner_and_wait_on_this_machine`、`v2_c4_wiring::a_held_dynamic_command_waits_for_sync_decide_and_rollback_undoes_the_round`；第二台电脑收到脚本和连接改动：`m1::freeze::a_script_and_a_command_from_the_other_machine_wait_for_this_one` | | G9 |
| MCP 命令改动先冻结 | `v2_sync_wiring::source_resolution_stops_the_batch_rechecks_remote_and_reclassifies_mcp` | | |
| 撤回整个仓库的一次改动只多一个提交，后来的修改保留 | `v2_sync_wiring::confirmed_repository_undo_adds_one_child_and_retains_a_later_edit` | | |
| App 看过首次说明后才自己同步 | Tauri `main.rs` 的 `the_app_syncs_by_itself_only_after_the_first_use_text_was_read` | 真 App 开着等一轮 | 乙 7.4 |

### ⑪ 三种中断后重启

| 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 工作树已前进、回执没写成：重启后一致，或明确暂停 | 真的杀掉进程：`m1::killed::a_switch_cut_short_never_shows_an_agent_what_waits`（四十个技能切到一半） | | G12 |
| 连续两轮冻结：展示 A→C，正在用的仍是 A | `v2_sync_wiring::a_decision_is_only_about_the_version_that_was_listed`、`m1::freeze::a_script_and_a_command_from_the_other_machine_wait_for_this_one`（每次调用都重新打开服务） | | G9 |
| 整批退回遇外改：保护现场，标「没有做完」，能接着做 | `machine/takeover.real` 的 “A revert cut short says so…”、“A file changed since the takeover…”；`v2_c4_wiring::local_ops::an_unfinished_revert_from_an_earlier_release_is_retried_through_the_service` | | |

## 4. C4 和 D3 的失败矩阵

| 行 | 预期 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|---|
| F1 按最终效果分级 | 同一正文，在普通指令里和在按需技能里分级不同；权限头、执行位、导入路径、依赖、MCP 参数、最后一条引用都要问 | 动态命令、连接、脚本见 ⑩；最后一条引用：`v2_service::removing_the_last_reference_is_a_deletion_that_waits_for_confirmation`；外部导入：`sync/service`；逐项：`m1::grading::only_words_come_in_by_themselves`、`a_hand_edit_and_an_unreadable_file_come_first` | 同一条命令写在普通指令里和按需技能里，现在两处都问（按最严的算）。启动时不带绝对路径的连接，技能里非 Markdown 的文件变了也会一起等 | G14 |
| F2 确认过期 | 确认后内容、本机文件或范围变了，一律作废 | 应用、回滚、收回、导入、裁决、删除：`v2_lock_wait::nothing_is_locked_while_a_person_decides_and_the_plan_is_checked_again`、`v2_c4_wiring::version_probe` 等；确认时真的改文件或内容：`m1::stale` 三条（接管、切布局、撤回一条） | | G15 |
| F3 A 生效、B 改脚本、C 改说明 | 展示 A→C，所有读者仍读 A；清缓存、关自动、插件缺失都不会放行 | 工作树留在旧版时只冻结待批条目：`v2_sync_wiring::a_held_back_worktree_freezes_only_the_waiting_entries`；展示和读者：`m1::freeze::a_script_and_a_command_from_the_other_machine_wait_for_this_one`；清缓存、关自动、agent 版本认不出、固定副本被改过：`m1::freeze::nothing_but_an_answer_lets_it_through` | | G9 G19 |
| F4 链接切换中断、回执没写成、退回遇外改 | 重启补完或退回，同一计划连续失败两次就停 | 退回遇外改见 ⑪；另两种：`m1::killed` 两条 | | G12 |
| F5 周一改共用、周二改人格、周三只撤周一 | 周二的保留；记录至少留 50 次且至少 30 天 | 仓库层面：`v2_sync_wiring::confirmed_repository_undo…`；只撤本机、50 次和 30 天的边界：`m1::undo` 两条 | | G16 |
| F6 两边都改 | 整批停止，本机的都存好；原生手改只停那一个；撤销通知不被挡住 | `v2_sync_wiring::source_resolution…`、`drafts_hold_the_whole_batch…`、`local_choice_and_other_conflicts…`；手改：`v2_library_ops::a_hand_edited_target_is_reported_and_left_alone`；撤销：`v2_c2::pairing_code_and_local_approval_precede_rotation_then_revoke_before_ordinary_conflict`；技能说明对脚本：`m1::conflicts::a_skill_is_one_thing`；快照对锁：`m1::conflicts::a_snapshot_and_its_lock_are_one_thing` | | G17 |
| F7 离线 8 天、7×24 小时、30/31 项 | 到阈值就留着等人看，关自动也绕不过 | `v2_sync_wiring::offline_fetch_waits_for_summary_and_merged_text_still_needs_effect_review`；边界是单元测试 `offline_summary_thresholds`；边界、重启、关自动：`m1::offline` 两条 | | G18 |

合并驱动那部分现在没有可测的对象：`local.toml` 里只要有 `[merge_drivers]`，服务就整个停住（`service/state.rs`），也没有登记驱动的操作。附属仓在 M2。

## 5. C5 接管演练

| 步骤 | 真的证明了它的用例 | 还缺 | 怎么验 |
|---|---|---|---|
| 1. 一页预览；有一项不行就整体停住；自动记忆不读不写 | `v2_c4_wiring::takeover_is_previewed_on_one_page_and_only_confirmed_locally`；自动记忆目录设成谁打开就失败：`m1::takeover::everything_is_taken_over…` | | G4 |
| 2. 一次确认，执行前重新复核，变了就重来 | `v2_c4_wiring::three_agents…`；`m1::stale::a_takeover_is_void_when_a_file_changes_meanwhile` | | G15 |
| 3a. 三家分别写不了，写之前就拦下；写到一半、写到最后一步才失败，整批恢复，再恢复旧入口 | `m1::takeover::everything_is_taken_over…`、`m1::takeover::a_folder_that_closes_halfway…` | | G4 |
| 3b. 退回遇外改 | `machine/takeover.real` | | |
| 3c. 接管后旧标记再出现 | `m1::takeover::what_an_earlier_tool_writes_back…`、`v2_import_layout::written_back` | | G5 |

## 6. 第二步要补的用例

「状态」一列：已过，或者在等哪条还没合进 `m1-ui` 的分支。运行编号在表后面。

| 编号 | 补什么 | 放哪 | 状态 |
|---|---|---|---|
| G1 | 主线：甲首次导入 → 接管 → 改一条 → 推；乙全新 HOME 用口令恢复 → 选布局 → 写入 → 改一条推回 → 甲收到。两边每个受管文件比对字节，加密条目和待批技能一起带上 | `crates/continuo-core/tests/m1/mainline.rs` | 已过，Codex 带密钥的那条也过了 |
| G2 | 同样的输入走 App、Web、CLI、MCP，各用一份相同的 HOME 副本，比返回和文件；目录里每个会写的操作，MCP、Web、后台都只拿到 `needs_local_confirmation` | `crates/continuo-cli/tests/m1_interfaces.rs`、`apps/desktop/src/m1.real.test.tsx` | 已过 |
| G3 | 改共用和工作正文前后，比整个 HOME；走 App 的两个命令 | `apps/desktop/src/m1.real.test.tsx` | 已过 |
| G4 | 一次接管 7 个落点、自有技能、第三方快照、MCP；确认期间分别让三家的目录变成只读，写之前就拦下、点名目录、什么都没写；三家都写过以后最后一处写不进去，整批回到原样；写完第一家才关掉另一家的目录，开回来以后退得干净；假任务仓的驱动和自动记忆哨兵不变 | `m1/takeover.rs` | 已过 |
| G5 | 接管后旧标记写回：另两家、软链指回旧仓、`.my-hub-generated` | `m1/takeover.rs` | 已过 |
| G6 | 七个落点各回滚一次，比字节和权限位，含技能和 MCP | `m1/files.rs` | 已过 |
| G7 | `apply` 写到一半真的杀掉进程，下一次调用恢复 | `m1/killed.rs` | 已过 |
| G8 | 一边删一边改，两种选法各走一遍，两台电脑结果相同 | `m1/conflicts.rs` | 已过 |
| G9 | 两台电脑：脚本和 MCP 命令先冻结，经软链读到的仍是旧字节；A→B→C 两轮，每轮新进程；批准后生效；撤回后对方再改先问 | `m1/freeze.rs` | 已过 |
| G10 | 假密钥扫描：走完主线和几次被拒的操作后，扫两边所有 git 对象、状态目录、四个入口的输出；先提交后删除的推送被拒 | `m1/secrets.rs` | 已过 |
| G11 | 换地址、换命令：Codex、Hermes、本地命令型；换布局；密钥发布新值，含推上去了却没收到回音、下一轮才核对出来的；批准、撤销设备，换恢复口令，确认新名单；还有连接在用的密钥移除不了；换回原来的布局，以前的放行重新算数，确认框写明 | `m1/connections.rs` | 已过 |
| G12 | 工作树已前进而回执没写成；切换链接时杀进程；连续两次没写成就停，别的操作成功不重新计数 | `m1/killed.rs` | 已过 |
| G13 | 三家各收回一次；收回共用正文后另外 4 处更新；会让更多 agent 看到时先问；还原一条时只列它自己的效果 | `m1/reclaim.rs` | 已过 |
| G14 | 分级逐项：同一正文两种用法、权限头、执行位、导入路径、依赖、未知效果 | `m1/grading.rs` | 已过 |
| G15 | 预览后真的改文件或内容再确认：接管、切布局、撤回一条 | `m1/stale.rs` | 已过 |
| G16 | 只撤本机周一那次；记录和备份 50 次、30 天的边界 | `m1/undo.rs` | 已过 |
| G17 | 技能说明对脚本、快照对锁：整个包一起冲突，不拼出半新半旧 | `m1/conflicts.rs` | 已过 |
| G18 | 7×24 小时、30/31 项走服务；重启；关自动 | `m1/offline.rs` | 已过 |
| G19 | 固定副本被改、缓存清空、插件缺失 | `m1/freeze.rs` | 已过 |
| G20 | 首次导入和从私有仓恢复两个向导接真实服务 | `apps/desktop/src/onboarding/first.real.test.tsx` | 已过 |
| G21 | 退回后自动写入暂停；没装的 agent 跳过；离开布局后的收尾 | `m1/leaving.rs` | 已过 |
| G22 | 降低锁占用以后，把 G1、G7、G9 重跑一遍，中间插入并行的读 | `m1/looked.rs` | 已过 |
| G23 | 仿 Mini 的目录形状：第二个 Claude 根的 `skills` 软链回第一个，技能本身是指向旧仓的软链；导入和接管后各一份 | `crates/continuo-core/tests/takeover_skills/shared/` | 已过 |

已过的都先在 Mini 上单独跑过；整套由 CI 跑，编号在 m1-d3 的提交记录和交付汇报里。

**结果怎么存**：每条用例跑完写一份 `target/acceptance/m1/<编号>.json`，不进仓库。CI 上传成附件（`acceptance-ubuntu-latest`；macOS 分三份 `acceptance-macos-latest-longest`、`acceptance-macos-latest-long`、`acceptance-macos-latest-rest`，合起来才是一整套；`acceptance-ui`），这张表引用运行编号。

G2 的「不能自批」不另写一遍场景：`tests/grades` 里每一行确认都已经有一次真实调用，现在每次调用之前，网页、MCP、后台和脚本先各试一次同样的请求，四个都必须只得到 `needs_local_confirmation`。结果在 `target/acceptance/m1/alone/`，一行一份。

```json
{
  "id": "G1", "commit": "<oid>", "ok": true,
  "steps": [{
    "name": "甲改一条后推送",
    "files": [{"path": "~/.claude/CLAUDE.md", "expected": "<sha256>", "actual": "<sha256>", "mode": "644"}],
    "receipts": ["<id>"], "error": null, "differences": 0
  }]
}
```

路径一律写成 `~/…`，不出现本机绝对路径和密钥。`differences` 只要不是 0，用例就失败。

## 7. 乙：要铲屎官在场的

正式做的是 [`acceptance-m1-owner.md`](acceptance-m1-owner.md)：12 步（原来 18 步，合并过），在自己的账号上真的接管一次，和 §8 并在一起；它末尾列着哪些情形这一版没有在真机上验。故意弄坏的那些和第二台电脑，在附录 [`acceptance-m1-accounts.md`](acceptance-m1-accounts.md)。上面各处写的「乙 7.x」「丙 8.x」对应哪一步，见附录末尾的表。

## 8. 丙：要真实 GitHub 私有仓的

同 §7。断网时的说法和假令牌被拦下，由我们在临时 HOME 里走（§10 第二轮）。

## 9. 查出的产品问题

| 编号 | 问题 | 怎么知道的 | 影响 | 建议归谁 |
|---|---|---|---|---|
| P1 | App 从 Finder 或 Dock 打开时找不到 `gh` | 实测：同一条 `repo.remote`，PATH 只有系统目录（Finder 启动就是这样）时，`gh` 一次没被调用，确认框写「没法自动核实」，改成让人自己保证；PATH 里加上放 `gh` 的目录就能核实。代码在 `git/publish/remote.rs` 的 `github_visibility`，App 和核心都没有补 Homebrew 目录。没有在打包好的 App 里双击验证 | 首次连接时不会自动拒绝公开仓；按代码，在终端里核实过的仓库，App 同步时会说没登录 GitHub，其实登录了 | 我，已改：`m1-ui` a26626e，用例 `v2_net_lock::an_app_opened_from_finder_finds_gh` |
| P2 | 向导加不了 `~/.claude-personal` | 实测：`local.scan` 不带参数只列默认根，虚构 HOME 里的 `.claude-personal` 没出现；带 `roots` 参数能列出来，但页面不带参数，也没有加目录的地方 | Mini 切换少一个落点，① 和「5 处 / 3 处」在 App 里走不通 | 我，已改：`m1-shared-skills`，已进 `m1-ui`；页面在 `m1-pages-6`，也进了 |
| P3 | Claude Code 的版本没有探测，认不出也照写 | 实测 `local.scan` 没有版本，也不是只读；§6 待办「审查 B L6」还开着 | 超出支持范围的版本也会被写 | 已改：`m1-probe-limit`，已进 `m1-ui` |
| P4 | 系统验证框没有次数限制 | 读代码；§6 待办「F7 第三点」写着 M1 退出前 | 伪终端里的程序能反复弹框 | 已改：`m1-probe-limit`，已进 `m1-ui` |
| P5 | §6「F7 第二点」（还原一条却列整个目标的效果）没有更新状态 | §12.9 说已经只留条目自己的效果，还没有用例证明 | 不确定 | 已证明：`m1::reclaim` 里还原一条只列它自己的效果；没变的引用以前还会多列，也改了 |
| P6 | §6「F5」要求说明怎么恢复，页面已经写了「到『记录』里点『恢复跟随』」 | 读代码 | 只是文档没更新 | 我，已补 |
| P7 | `docs/sync.md` 写 `continuo sync --quiet`，实际是 `--background` | 读代码 | 照文档写定时任务会失败 | 我，已改 |
| P8 | 第二个 Claude 根的 `skills` 是指向第一个根的软链时（Mini 就是），整批导入报 `out_of_scope`，也不说是哪一处 | 实测：仿 Mini 的虚构目录，两个根一起导入，整批被拒；布局里接上以后，`local.plan` 也报同样的错 | Mini 切换做不了 | 我，已改：`m1-shared-skills`，已进 `m1-ui`。链接经过人自己建的另一个链接才到得了、或那里的 agent 判断不了时，知识库的新版本先不在这台生效，`held_back.links` 逐个说怎么办 |
| P9 | 几个 Codex 落点共用 `~/.codex/config.toml`，里面有带密钥的连接时，整台电脑一处都放行不了 | 实测：接管后七个落点逐个 `secret.grant`，全部 `blocked`、`native_changed`，Claude Code 和 Hermes 也一样；文件没人改过。放行那段只认一个读者，一处不成立就放弃整批。用例 `m1::mainline::a_credential_is_released_to_a_file_several_landings_read` | 用了 Codex 的 profile，就没有一个 agent 拿得到密钥 | 已改：`m1-grant-shared`，已进 `m1-ui`；`m1::mainline::a_credential_is_released_to_a_file_several_landings_read` 过了 |
| P10 | 导入之后、接管之前，后台那一轮不停手 | 实测，两种：agent 里只有文字时，下一轮后台同步直接写进七个指令文件，原文还在，agent 读到两遍；有同名技能时每一轮都失败，这时改一条内容，接管预览就一直 `blocked`，出不来。用例 `m1::mainline::texts_wait_for_the_takeover`、`skills_wait_for_the_takeover` | 7.7 第 4 步「先不接管，用一天」正好碰上；和界面说的「agent 的文件没有动」不符 | 已改：`m1-after-revert`，已进 `m1-ui`；两条用例都过了。从没写过的落点要人点一次「应用」或接管 |
| P11 | 放行一个密钥，会把整个 `~/.claude.json` 重新排版、按字母重排键 | 实测：键的顺序和缩进都变了，内容没丢。普通写入只换掉那一项，放行、回滚、收回这几处漏了这一步 | 不归 Continuo 管的部分也被改写 | 已改，和 P9 一起进了 `m1-ui`；主线里连文件的排版一起比对。剩一种：YAML 的键名用 `?` 或转义写法时仍会重写那张表，内容不丢（§12.33） |
| P12 | 一边删一边改，选「保留」以后，条目回来了，组合里的引用没有回来 | 实测：两台电脑都再也没有 agent 读到它，确认框也没说 | 看着是保留了，其实没人用 | 我，已改：`m1-ui` a45990a；页面显示「现在还有哪些组合在用它」归页面那位 |
| P13 | 人在 agent 自己的配置里改了 MCP 连接，再选「收回知识库」：提交成功，这台电脑之后每一轮同步都报 `external_change` | 实测；提示又让人回去点「收回」，走不出来 | 收回连接后同步停住 | 我，已改：`m1-ui` 8ee1d14。那条连接照常等人确认，其他内容继续同步 |
| P14 | 同一个密钥被同一个落点的两个连接用到时，`secret.grant` 放行不了 | 实测：回「待配置」，原因是 `ambiguous_route`，参数里又没有地方指定是哪个连接 | 导入时每个连接各建一个密钥，平时碰不到；手工让两个连接共用一个才会 | 加密那条线，已改：9eeefc3（`entry` 指定连接），已进 `m1-ui` |
| P15 | Codex 从 `~/.agents` 读技能时，接管失败以后文件都回到原样，却留下为它建的空文件夹 | 实测，G4 分别让三家写失败 | 只多几个空文件夹 | 我，已改：本分支 e142a17，用例 `m1::takeover::everything_is_taken_over_at_once_or_not_at_all` |
| P16 | 说是「已暂停」的落点照样会被写 | 实测，G5：旧工具写回以后报警说这个落点停了，下一轮后台同步和保存后的自动应用仍然写它 | 和旧工具互相覆盖；和界面说的不符 | 我，已改：`m1-old-tool-back`。停着的落点只有人点「应用」才写，确认框写明是哪个旧工具、怎么停；清掉以后自己恢复（`v2_import_layout::written_back`，§12.16） |
| P17 | 同一处改动连续两次被打断以后，没有出路 | 实测，G12：第三次 `sync.run` 说 `blocked`，「在这台电脑上看一下」；`local.status`、`local.plan`、`local.apply` 却说「先同步」。只有再改一条内容、多一个提交才走得出来 | 少见，但碰上了页面上没有能点的 | 我，已改：本分支。只有人点的「立即同步」再试，写明哪个文件、为什么、怎么办，三个 `local.*` 也指到同一处：`m1::killed::what_failed_twice_is_only_tried_again_for_the_person` |
| P18 | 切换布局以后，留下来的落点下一次改普通文字时会多问一次 | 实测，G21：原因写的是 `layout`；判断落点是不是同一个时，把布局的编号也算进去了（`effective::identity`） | 只会多问一次 | 我，已改：本分支。两个布局里一样的落点算同一个，旧记录升级后也认得出（`v2_c4_wiring::retire::switched` 四条）。密钥放行仍绑着布局：确认框先写明几处要重新放行，重新放行之前文件里原来的密钥还在（`m1::connections::another_layout_leaves_the_credentials_and_asks_for_each_again`） |
| P19 | 写到一半被强行结束，留下的临时文件恢复时认不出，整台电脑停住 | 实测，G7：杀 20 多次里有一两次，macOS 已经给文件加好长度，内容却是一串 0，或者系统缓存里别的字节 | 这时强行退出或断电，就要手工删文件才能再写 | 我，已改：本分支 6c474b1 和 63cc833。临时文件写完以前谁也打不开（权限 000），恢复靠这一点认，不看内容。动了恢复的判断，要复核 |
| P20 | `local.receipts` 太慢，读的时候别的操作都得等 | 实测，G22：七个落点的电脑上一次要几秒到几十秒，一直占着独占锁。数据和复现步骤见 §9.1 | 打开「记录」页时，后台同步拿不到锁，让掉这一轮；人点的同步推上去了，却来不及记下推到哪（`recorded: false`），到下一轮之前 `secret.list` 显示 `unknown`、放行不了密钥 | 已改：读的时候不占锁（4602d62），记录拆成账本以后不再每次重读全部回执（`split-ledger-records`）。同样七个落点，第三轮在负载不低的 Mini 上量到约 0.75 秒 |
| P21 | 放弃过的落点放回布局后，页面上可能接管不了 | 实测，第三轮：页面写着「要重新接管才会继续写」；放回来时 agent 的文件要是和知识库正好一样，点「重新接管」只说「没有要换的」，没有接管按钮（`machine/common` 的 `nothingToTake` 只看文件有没有变） | 那个落点一直停着；改一条会写到那里的内容，按钮就出来了，或者用命令行接管。都走过，走得通 | 已改：`m1-pages-14` a40812b6，在 d235684c 里。放回来时页面写「… 的文件不用改，只是重新开始由 Continuo 管」，有接管按钮，接管后文件一个字节没动 |
| P22 | 用命令启动、又带密钥的连接，接管以后密钥放不回去 | 实测（d235684c）：`command` 是 `npx` 这类名字的，第 7 步不在一起放行的列表里，单独点「放行」被拒（`program_not_mapped`），要手写 `programs.toml`；读代码，写了也多半不行（符号链接、`@scope/包名` 会被拒） | 那条连接接管以后一直用不了，只能整批退回 | 已改：`m1-grant-programs` 和 `m1-pages-15`，在 e3bcc753 里。`npx`、`uvx`、`docker`、绝对路径的 `node`、`mcp-remote` 都能和网址型一起放行，几个候选程序时先选一个；清单第 4、7 步已经改回来，照着走过 |

### 9.1 P20 的数据和复现

2026-12-24 在 Mini 上量的，负载 40 左右，七个落点，走一遍 G1 主线，页面的九个读接口一个接一个地读。单位毫秒，只算读成功的：

| 读接口 | 优化构建，平均 | 优化构建，最长 |
|---|---|---|
| `local.receipts` | 4293 | 16896 |
| `local.status` | 5140 | 5894 |
| `library.list` | 2763 | 8789 |
| `sync.held` | 1018 | 2505 |
| `secret.list` | 609 | 1481 |
| `layout.list` | 303 | 769 |
| `sync.status` | 251 | 396 |

调试构建里 `local.receipts` 平均 12 秒，最长 41 秒。

对调试构建采样（`sample`）：`local.receipts` 有 95% 的时间在 `effective_ops::undo_previews`，它给每一条能撤回的记录各跑一遍完整的 `Engine::compute`。这里面一半多是 `Writer::receipts` 反复从盘上读全部回执、重算摘要，其余主要是 `Drift::inspect` 和 `targets::landed_at`（重新解析适配器清单）。调试构建会放大算摘要和解析的部分；优化构建里各占多少没有采样过，改之前请先量一次。

复现（调试构建，约 8 分钟）：

```bash
cargo test -p continuo-core --locked --test m1 looked::the_main_line -- --nocapture
```

结束时每台电脑打印一遍各接口读了几次、平均和最长多少毫秒。要看优化构建，前面加 `CARGO_TARGET_DIR=<另一个目录> CARGO_PROFILE_DEV_OPT_LEVEL=2 CARGO_PROFILE_DEV_DEBUG=0`。

后台那一轮碰到锁被占就让开，是设计如此（`docs/m1-interfaces.md` §9「后台轮次不挡人」），不用改；要改的是一次读占多久。用例里的页面不停地读，真实的 App 不会，所以用例里「记录」每五遍才读一次，有操作被挡住时页面歇一秒，也允许没记下的推送由下一轮补记。

§6 里还有一项开着：真钥匙串要在单独的 macOS 测试用户里验（C2 审查 7），已放进 7.6。

## 10. 12-24 以后合进来的改动，哪些要重验

2026-12-25 列。§3–§6 里「已过」的结论，对照的是 `m1-ui` b81bb21 和 `m1-files-fixes` c045c67。之后又合进一大批（`m1-next-2` 4602d62），还有一批在等。

**怎么分**：自动用例跟着代码走，新的头上 CI 全过就算数，不用另验。「重走」指的是预期或行为变了，光看用例绿不够，要在虚构 HOME 里用编好的 `continuo` 从头再走一遍，看文件、看说的话。分两轮，少占排队：

- **第一轮**：对着 4602d62，现在就能做。
- **第二轮**：等下一批。里面有旧工具写回（`m1-old-tool-back`）、一起重新放行（`m1-grant-again-2`）、写坏的笔记和历史（`m1-bad-note`、`m1-history-slip`、`m1-small-words`）、记录清理（`m1-receipts-lock-2`）、直接读知识库目录的程序（`m1-straight-links`），以及页面 `m1-pages-11`、`m1-pages-12`。

### 10.1 退出项

| 编号 | 重走吗 | 因为什么 |
|---|---|---|
| ① 三家一次接管 | 第一轮，写回那一行第二轮 | 接管前先列出 agent 自己的内容和谁会一起读到；目录不在、写不进去时只停那一处；退回能跳过写不了的位置。写回以后真的停住，要等 `m1-old-tool-back` |
| ② 5 处和 3 处 | 不用 | 没有动到。走第一轮时顺带数一次 |
| ③ 二次零写入 | 不用 | 同上 |
| ④ 手改能收回 | 第一轮 | agent 自己原有的内容，现在和手改分开判断、先问再换 |
| ⑤ 每个落点可回滚，中断可恢复 | 第一轮 | 恢复靠新的办法认自己写到一半的文件；目录不在、写到一半时说的话和出路都变了；撤回会还原被换掉的原件 |
| ⑥ 两台电脑 | 第一轮 | 共用同一个文件的按需笔记改成一起接受；一台电脑停住时另一台照常 |
| ⑦ 密钥不外泄 | 第一轮，坏历史第二轮 | 加密一条以后，明文要从库里、账本和旧副本里清掉。历史里写坏的笔记放行一次、连接和布局不放行，要等 `m1-history-slip` |
| ⑧ 换地址前不给密钥 | 第一轮，一起重新放行第二轮 | 放行可以先记下、写入时再写；会列出谁也读得到。放行绑定的方式还要变一次（`m1-grant-again-2`） |
| ⑨ 四个入口一致 | 第二轮 | 下一批多一个会写的操作 `secret.grant_again`，要在网页、MCP、后台各试一次 |
| ⑩ 自动应用、撤回、冻结 | 第一轮 | 同一处代码变化改成一起决定；撤回改成还原原件；常驻和按需的共用笔记一起接受 |
| ⑪ 三种中断后重启 | 第一轮，连续两次中断第二轮 | 中断以后由人点一次再试；接管和退回被打断两次仍不多问，要等 `m1-late-settle` |

### 10.2 失败矩阵和接管演练

| 编号 | 重走吗 | 因为什么 |
|---|---|---|
| F1 按最终效果分级 | 第一轮 | 从知识库里载入代码的连接，代码变了要一起问 |
| F2 确认过期 | 不用 | 问 agent 版本时不再占着锁，但确认前仍在锁里重新核对，`v2_lock_wait` 和 G15 管着 |
| F3 连续两轮冻结 | 第一轮 | 和 ⑩ 一起走 |
| F4 切换中断 | 第一轮 | 和 ⑪ 一起走 |
| F5 只撤一次、记录保留 | 第二轮 | 副本和备份的清理规则在 `m1-receipts-lock-2` |
| F6 两边都改 | 不用 | 选择的规则没变 |
| F7 离线 | 不用 | 没有动到 |
| C5 第 1–3b 步 | 第一轮 | 同 ① |
| C5 第 3c 步 | 第二轮 | 同 P16 |

### 10.3 G 编号

| 重走吗 | 编号 |
|---|---|
| 第一轮 | G1、G4、G6、G7、G9、G10、G11、G12、G13、G14、G21、G22、G23 |
| 第二轮 | G2（多一个操作）、G5（旧工具写回）、G16（清理规则），再加 G11、G12 里跟着变的两处 |
| 不用，CI 过了就行 | G3、G8、G15、G17、G18、G19、G20 |

G8 的选择规则没变，写法变的是「一起接受」，在 G9 那一步里走。G20 的两个向导由 `first.real` 管着；它们的按钮文字随 `m1-pages-11`、`m1-pages-12` 会变，那时核对 `acceptance-m1-owner.md`。

### 10.4 P 编号

| 重走吗 | 编号 | 说明 |
|---|---|---|
| 第一轮 | P8、P9、P10、P11、P13、P15、P17、P19 | 修好以后，同一处代码又被后面的改动碰过 |
| 第二轮 | P16 | 用例要改成「真的停住，清掉以后继续」 |
| 第二轮 | P18 | 换布局后重新放行，改成可以一次放行几条 |
| 第二轮 | P20 | `local.receipts` 读的时候不再占锁（4602d62 已有），量一次新的数；清理以后再量一次 |
| 真机 | P1 | 从访达打开的 App 找 `gh`：`acceptance-m1-owner.md` 第 3 步，不能出现「没法自动核实」 |
| 不用 | P2、P3、P4、P5、P6、P7、P12、P14 | 之后没有再动到，或者只是文档 |

### 10.5 并成两次走完

两台虚构电脑、一个空的 bare 仓、七个落点，全程用编好的 `continuo`，每一步记下命令、改了哪些文件、说了什么。布置用 `scripts/m1-acceptance-home.sh`。

**第一轮**

| 步 | 做什么 | 对应 |
|---|---|---|
| 1 | 甲导入七份配置、带密钥的连接和技能，不接管先同步两次：agent 的文件不动 | ⑥、G1、G23、P8、P10 |
| 2 | 接管：先看 agent 自己的内容怎么列；每份内容只有一份；同一版本再应用一次零写入 | ①、③、G4、C5 |
| 3 | 放行一个几处都读得到的密钥；先记下、后写入的那种也走一次；看文件排版没有变 | ⑧、G11、P9、P11 |
| 4 | 乙用口令恢复、写入、改一条推回；甲收到，每个受管文件比对字节 | ⑥、G1 |
| 5 | 乙改一个脚本：甲冻结，一起决定，只确认一次；撤回以后再改要先问 | ⑩、F1、F3、G9、G14 |
| 6 | 甲手改三家各一处、改一条连接：收回、还原、不要各走一次 | ④、G13、P13 |
| 7 | 一个落点的目录移走、一个改成只读：只停那一处，放回来以后继续；换布局、离开布局 | ⑤、G6、G21、P15 |
| 8 | 写入、同步、接管各在一半时杀掉，重新打开以后恢复；中间不停地读各个页面 | ⑤、⑪、F4、G7、G12、G22、P17、P19 |
| 9 | 把一条文字改成整份加密，扫两边的 git 对象、状态目录和所有输出 | ⑦、G10 |
| 10 | 整批退回，和第 1 步之前逐个文件比 | ①、C5 |

**第一轮的结果**（2026-12-25，对着 4602d62）：十步全过，从全新的虚构 HOME 连续走了一遍，161 项核对没有不过的。每一步调了什么、变了哪些文件、确认框写了什么，记在本机共享目录的 `reports/m1-acceptance-2/walk1/`，走查脚本在旁边的 `scripts/`。

| 步 | 看到的 |
|---|---|
| 1 | 导入、同步、改一条内容以后，agent 的文件一个字节都没动 |
| 2 | 一次确认接管七处；每份说明里共用的规矩只有一份，工作和个人的各在三处；再应用、再同步都是零写入 |
| 3 | 放行 Codex 一处，三个 Codex 一起生效；五个文件除了密钥那一处，别的字节都没变；网页、MCP、后台都放行不了 |
| 3 续 | 改一条共用文字，五处都到；整批退回，和接管前逐字节、逐个权限一样；再接管一次。在场清单第 9–11 步（合并前的第 12–16 步）走的就是这一段。退回以后，原来的放行不再算数，要重新放行 |
| 4 | 乙原有的一行字、一条连接都留着，同名的技能和连接先列出来、问过才换，回滚能原样放回；乙改一条，甲只变那三处的那一句 |
| 5 | 脚本改动在甲冻结，文字照样到；7 个落点、24 项合成一次确认；撤回以后不会自己回来，再改要重新问 |
| 6 | 收回、还原、不再管理各走一次；撤回过的那条被手改时只能先还原，提示写了怎么办；在 Codex 自己的配置里改连接，收回以后同步不停住 |
| 7 | 目录移走、写不进去时只停那几处，说明原因，修好以后自己跟上；移出布局以后，知识库的内容和密钥都撤走，自己的设置留着 |
| 8 | 同步写到一半被强行结束四次，每次都能收好；连续两次以后后台不再试，人点一次就写完；中间不停地看页面，没有卡住 |
| 9 | 加密以后，知识库目录和私有仓最新版本里没有明文；密钥只在该在的文件和本机备份里，都只有本人能读；说过的话里没有密钥和口令 |
| 10 | 退回写到第 6 处、重新接管写到第 6 处各被强行结束一次，都回到原样；最后退回的结果和第 1 步之前逐字节一样 |

走的时候看到、不影响结论的：

- `local.status` 越用越慢：每个落点都把全部写入记录重读一遍。开了优化也要 3 秒左右（七个落点，四五十份记录）。改法分两步：一次调用只读一遍（`m1-status-once`），记录加索引（拆账本那条线）。
- 甲加密一条以后，乙那边内容没变，不会另写一次，所以乙的文件还是 0644，要等下一次写入。「本机应用」页会列出来，点一次应用就收紧。这是写在 `m1-interfaces.md` §12.20 的取舍。
- 手改过、后来已经还原或收回的文件，整批退回时仍要人选「留着」还是「换回」。偏保守，不丢东西。
- 四处说法不准，记在共享目录的 `later.md`。其中 Codex 的 work、personal 两处，接管以后仍会写「原文仍在……会读到两遍」，是误报，已在 `m1-status-once` 改好，第二轮再看一眼。

**第二轮**：只走变了的几处，再加从在场清单里拿出来的两件。

| 步 | 做什么 | 对应 |
|---|---|---|
| 1 | 接管后旧标记写回：那一处停住，清掉以后继续 | ①、G5、P16、C5 3c |
| 2 | 换布局后一次放行几条；网页、MCP、后台都不能自己放行 | ⑧、⑨、G2、G11、P18 |
| 3 | 写坏的笔记、历史里写坏一次又改好；坏连接要停住 | ⑦ |
| 4 | 接管和退回各被打断两次 | ⑪、G12 |
| 5 | 记录和副本的清理边界，量 `local.receipts` | F5、G16、P20 |
| 6 | 连不上远端时的说法；写进假令牌被拦下；公开仓、没登录、换过的仓（假 `gh`） | 原 8.2、8.5 |
| 7 | 照 `acceptance-m1-owner.md` 走一遍页面（当时是 18 步），把按钮和数字对齐；另外在 App 里改一次技能里的脚本，要确认才写（`m1-skill-files`） | 在场清单、F1 |
| 8 | 报一个比试过的新的小版本：照常写，多一行说明；报跨大版本的：停住，说明原因（`m1-version-range`） | ③ |

**第二轮的结果**（2026-12-25，对着 `m1-next-2` d5f5635）：除第 5 步留到最后，其余都过。命令行先布置三步，再走六段，97 项核对全过；页面照当时的 18 步走了一遍，点的是真的页面，接的是真的服务，只有系统的确认框和指纹是替身。记录在本机共享目录的 `reports/m1-acceptance-2/walk2/`。

| 步 | 看到的 |
|---|---|
| 1 | 把 `link-rules` 的旧块写回 Codex：三个 Codex 都停，旧块没有被盖掉，别的四处照常更新；删掉旧块，下一轮自己跟上 |
| 2 | 换布局后，三处连接一次确认全放行；网页、MCP、没有终端的都只得到「需要本机确认」。之后改普通文字不多问 |
| 3 | 网页上写坏一篇笔记：只停那一篇，agent 读旧版，别的照常更新，改好以后自己跟上。组合写坏又改好：本机确认一次就能跳过。连接写坏过：不能跳过，照它说的退回那次提交以后接着同步 |
| 4 | 退回被打断两次、接管被打断两次，每次收好以后都是原样；最后退完和接管前逐字节一样，没有留下临时文件 |
| 5 | 当时没走，等记录拆成账本；第三轮补上了，见下面 |
| 6 | 公开的仓直接拒绝；没登录、断网时改成让人自己担保，不担保就不连；断网时存在本机，网好了接着推；换成另一个仓、改成公开、退出登录都不再推，说得出原因；假令牌存不进去，也没有推出去 |
| 7 | 清单改了四处说法（下面都是当时的步号，合并后见 `acceptance-m1-accounts.md` 开头的对应表）：第 5 步要点「再试一次」；第 6 步 `.claude-personal` 和带密钥的连接默认不勾，`mambo` 要选「个人」；第 10 步每条都要按指纹（后来改成一次）；第 16 步见下面 |
| 8 | Codex 报 0.178.2：升级本身不写文件，改内容照常写，多一行说明；报 1.0.0：只停 Codex，版本回来以后自己跟上 |

整批退回再接管，连接要重新放行，第二轮时只能一条一条来。`m1-grant-many` 合进来以后，勾上的一次确认、一次系统验证就全放行，第一次接管也一样。对着 `m1-next-2` 5a7773ad 在虚构 HOME 里重走了第 10、14、16 步（两条带密钥的连接，页面接真实服务，系统验证用替身）：第一次一条都不预先勾上；退回后和接管前逐字节一样；再接管后以前放行过的已经勾好；两次都是一个确认框放行两条，两个密钥都写进了文件。改动还没推送时先给「先同步」，点了才列出来。又收回了一条：只有那一条的密钥从文件里拿掉，另一条不动；它回到「还没有放行」，没有预先勾上。放行过密钥的文件不见了、被人换过或手工删过密钥时，Continuo 仍当它在，要人自己收回一次确认；这次没有走，由 `grant_shared::expired` 的用例覆盖。

**第三轮的结果**（2026-12-30，程序是 `m1-next-2` 36f5c4c3，界面是 de794ec6，两者只差一句界面说法）：只看最后合进来的几件，再把前两轮的主线重走一遍。命令行核对了 316 项（这批新东西 56，第一轮主线 163，第二轮 97），最后都过。第一轮主线头一次跑到第 6 步（续）停住，后面几步跟着没过：原因是下面「手改启动参数」这条新规矩，脚本还照旧的走；改了脚本以后从头重跑，全过。后来 `m1-next-2` 到了 a2b5129c，只动导入和收回的核对：用这个头编的程序补走了 r31、r32、step01 到 step03，和 step06、step06b 里第一台电脑的部分，都过；第二台电脑这次没布置，没有重走，页面也没有重走。

| 看什么 | 看到的 |
|---|---|
| 导入时逐项选 | 认不出来的字段，没选完就导不进去；选加密的进密文，选明文的照旧。启动命令里的词不能选加密，只能认作不是密钥。页面能一次全部选加密 |
| 误填的令牌 | 本该写变量名、却写了令牌的那条连接，只有它导不进来，留在原来的 agent 里；其余照常导入。那个值没有出现在页面、输出和仓库历史里 |
| 引用 | `${HOME}`、`${API_KEY}`、`http_proxy`、`GITHUB_TOKEN` 都当引用，不当密钥；写回 agent 以后还是引用。例外：Claude Code 里名字和引用不同名的（`TRAY_HOME = ${HOME}`）写到 Codex 会成字面值，已记下，不在这一版改 |
| 收回密钥 | 三种说法都见到了：已经从文件里拿掉；本来就不在文件里了，只取消记录；说不准，要自己打开看一眼。后两种是命令行走的：手工换掉以后，页面只给「重新放行」，不给「收回」，因为已经没有可收回的 |
| 记录坏了、丢了 | 只停那一个落点，别处照常。先收回那里的密钥，再重新应用，手写的字在备份里；移出布局以后可以放弃，再放回来要重新接管。页面上放回来那一下有 P21 |
| 退回 | 接管过两次，从后往前退两次，和最早逐字节一样 |
| 换地址 | 改了连接地址：没决定以前 agent 的文件一个字节都不动；批准以后五个文件都换成新地址，都不带密钥；重新放行的确认框写着新地址，放行以后才有。没有终端的入口改不了 |
| 手改启动参数 | 在 agent 里改了连接的启动参数，不能一键收进知识库：会说可能含有密钥，知识库和手改都不动。改回原值，再到知识库里改这条连接，就照常走 |
| 明文放在哪 | 放行过的密钥，除了 agent 自己的文件，本机只在 `state/texts/` 的备份里有，文件都是只有本人能读（`m1-interfaces.md` 写明的位置）；所有 git 对象、说过的话里都没有 |
| 从旧版升级 | 旧版接管过的电脑直接换新版：新版说这是旧格式、不能读，整个停住，没有写任何文件，也没有动旧记录。换回旧版照常能用，能整批退回到逐字节一样。退回以后直接开新版，仍然停住；把 `~/.config/continuo` 和知识库目录挪开，再从私有仓接回来，内容都在，agent 没动。没接管过的不受影响。清单里已写给准备的人 |
| 记录和副本的清理边界 | 30 天、50 次这两个边界没有真的等，靠用例：`m1::undo`、`sealed_retention`、`writer_retain`、`v2_ledger_split` |

页面照合并后的 12 步走了一遍，点的是真的页面，接的是真的服务，只有系统确认框和指纹是替身。第 3 步先在系统验证时取消，私有仓里什么都没有；第 10 步退回后和接管前逐字节一样；最后查私有仓的全部历史，没有密钥，也没有误填的那个值。接着在页面上又走了：收回再放行、手工换过密钥、记录坏了的两个落点重新应用（一个有放行过的密钥，要先收回）、放弃一个、放回布局再接管。最后这一段查出 P21：放回来时页面上没有接管按钮，要先改一条内容。

记录在本机共享目录 `reports/m1-acceptance-2/` 的 `walk5/`、`walk5-again/`、`walk5-first/`、`walk5-old/`、`walk5-head/`，脚本在 `scripts/`。没有发现会丢内容、漏密钥、没问就写的。会在页面上停住的有一处（P21），两条出路都走通了，d235684c 里已经改好；后来打包时又查出 P22。

**打好的包**：a2b5129c 和 d235684c（都是 2026-12-30）已作废；现在的是 `m1-next-2` e3bcc753（2026-12-31；最终头 0c46bf9a 只多改了一条用例，产品代码一样，没有重打），校验值见 `acceptance-m1-owner.md`。每份都这样核对：

- CI 对发布包的几项检查在本机也过了：要的是系统验证，没有测试功能，App 和命令行的规则编号一样，签名完好。
- 页面接打好的命令行走，读和预览都由它回答，要人确认的由同一个提交编的测试替身代答。a2b5129c 走了全部 12 步；d235684c 只走变了的：带普通变量引用的连接能放行，确认框写着「普通变量只写名字，不读取变量值：请求头 X-Team 引用 PAPER_TEAM」，写进 agent 的还是引用；P21 的接管按钮；第 4 步照当时的「命令启动又带密钥的不勾」走到第 7 步。e3bcc753 又走了全部 12 步，带着下面这些命令型连接。
- 带密钥的命令型连接（e3bcc753）：Claude Code 里 `npx` 起包、`uvx`、`docker run`、`/opt/homebrew/bin/node` 加主目录里的脚本、`mcp-remote`（令牌在环境变量里），Codex 里一条 `npx`，Hermes 里一条 `uvx`，和三条网址型一共 10 条。都能导入、接管，第 7 步选好程序后一次放行；整批退回后和接管前逐字节一样；重新接管后 10 条都已勾好，不用再选程序。放行以后在「设备与密钥」里把 `npx` 换成另一个，用同一个 `npx` 的另一条会失效，页面单独列出来，点「重新放行」就好。
- 两种不收的也看了：令牌直接写在参数里的 `mcp-remote` 勾不上，页面说明改放到环境变量；脚本写相对路径、知识库里又没有的，写着「接管以后会用不了」和原因，默认不勾。前一份包里「`node` 的脚本不让勾」是走查用的临时目录名太长、像密钥，换成平常长度的路径就能勾，不是脚本位置的问题。
- 从 d235684c 的本机记录直接换成 e3bcc753：不用退回，也不用挪目录。放行过的（网址型，和手工写过程序表的 `uvx`）照旧有效，agent 的文件一个字节没动，再应用零写入；旧版放不了的命令型一次放行；旧版做的接管能用新版整批退回，再接管。
- 打好的 App 只在虚构 HOME 里打开过，窗口出来了，没有在里面点。

记录在 `walk6-pack/`（前两份）和 `walk7-pack/`（e3bcc753）。

## 11. 退出项 ①–⑪ 对到的真实记录

用例名在 §3，这里只写去哪里看结果。「走查」是用编好的程序在虚构 HOME 里走的命令行记录，文件在 §10.5 说的目录里：`step…` 在 `walk5-first/`，`r2…` 在 `walk5-again/`，`r3…` 在 `walk5/`；「页面」是 `walk5/owner-last.md`。CI 对着 `m1-next-2`：a2b5129c 是运行 52746234407，六项全绿，一次通过；d235684c 是运行 52755232162，六项全绿；最后一轮 0c46bf9a 是运行 52797218888，六项全绿，一次通过。包是用 e3bcc753 打的，0c46bf9a 只多改了一条用例，产品代码没有差别。

CI 的 Linux 那份 `acceptance-ubuntu-latest` 是整套；macOS 三份里，`-longest` 是 `v2_sync_wiring`，`-long` 是 `m1`、`v2_import_layout`、`v2_library_ops`，`-rest` 是其余；`acceptance-ui` 是页面接真实服务的。附件里只有写了结果文件的用例（G 编号、`grades`、适配器契约样本），别的用例看同名任务的日志。

| 编号 | CI 附件或日志 | 走查 | 在场清单 | 结论 |
|---|---|---|---|---|
| ① 三家一次接管 | `-long`（G4 G5，和 `v2_import_layout` 日志）、`-longest` 日志（G23，`takeover_skills`）、`-rest` 日志（`v2_c4_wiring`）、`desktop-renderer` 日志 | step02、r21、r33、r34；页面第 6、11 步 | 第 6、8、10、11 步 | 自动能验的已证明，等真机 |
| ② 5 处和 3 处 | `-long` 日志、`acceptance-ui`（G3） | step02（3 处）；页面第 9 步（5 处） | 第 9 步 | 已证明 |
| ③ 二次零写入 | `-long`、`-rest` | step02、step03、r31 | | 已证明 |
| ④ 手改能收回 | `-long`（G13） | step06、step06b | | 已证明 |
| ⑤ 可回滚，中断可恢复 | `-long`（G6 G7） | step08、r24、r33、r34 | 第 10 步 | 已证明 |
| ⑥ 两台电脑 | `-long`（G1 G8）、`desktop-renderer` 日志（G20） | step04、step04b | 第 3、12 步，只有一台 | 自动能验的已证明；真的第二台等 Air |
| ⑦ 可读，密钥不外泄 | `-long`（G10）、`-rest` 日志（`v2_net_lock`、`v2_sealed`） | step09、r25（假令牌）、r26（公开仓、没登录、换过的仓）、r31（逐个对象查）；页面最后查全部历史 | 第 12 步 | 自动能验的已证明，等真的 GitHub |
| ⑧ 换地址前不给密钥 | `-long`（G11）、`-longest` 日志 | r22（换布局）、r36（换地址） | | 已证明 |
| ⑨ 四个入口一致 | `-rest`（G2）、`-longest` 和 `-long` 的 `alone/`、`acceptance-ui`（G2） | step03、r22、r31、r33 里网页、MCP、后台被拒 | 每次按指纹 | 自动能验的已证明，等真窗口 |
| ⑩ 文字自动，脚本先冻结 | `-long`（G9）、`-longest` 日志 | step05、step05b、step05c | 第 12 步（等一分钟自己推） | 自动能验的已证明，等真 App |
| ⑪ 三种中断后重启 | `-long`（G9 G12）、`desktop-renderer` 日志 | step08、step10、r24 | | 已证明 |

「等真机」的几项由铲屎官照在场清单走完后，把日期和结果补在这一列。
