# M1 发布验收对照表

对照的代码：起初是 `jEasyn1212/m1-ui` 4bf14ec，标了「已过」的行对照 `m1-ui` b81bb21、`m1-files-fixes` c045c67 加上本分支（2026-12-24）。退出项 ①–⑪ 的措辞以 `docs/proposals/core-model-v2.md` §12 的 M1 一行为准，失败矩阵和接管演练以 `docs/plan-m1.md` 为准。

## 1. 怎么读这张表

**算「证明了」的条件**：用例走 `Service::call`（或 CLI、Web 桥接、App 的两个命令），读写真实的临时文件，用真实的 git 和临时 bare 仓。只驱动内部部件（`Takeover`、`Engine`、`Writer`、`Staging`）的用例标「内层」，不算。拿不准的算缺。

有一处要知道：不少服务层用例改知识库内容时，用的是测试辅助函数（`reviewed…`，直接提交并移动暂存区的 `main`），没有走 `library.write`。它们证明的是后半段：同步、分级、写入。从编辑到推送的整条线要靠 G1。

**谁来验**

| 类 | 含义 | 现在做不做 |
|---|---|---|
| 甲 | 自动能验 | 第二步补 |
| 乙 | 要真 App 窗口或系统验证框，铲屎官得在场 | 只写步骤，见 §7 |
| 丙 | 要真实的 GitHub 私有仓 | 只写步骤，见 §8 |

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

查出的产品问题在 §9，其中 P1、P2、P8、P9、P10 会挡住真机切换：都已经在 `m1-ui`。P20 还没改完。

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
| G20 | 首次导入和从私有仓恢复两个向导接真实服务 | `apps/desktop/src/pages/start/start.real.test.tsx` | 已过 |
| G21 | 退回后自动写入暂停；没装的 agent 跳过；离开布局后的收尾 | `m1/leaving.rs` | 已过 |
| G22 | 降低锁占用以后，把 G1、G7、G9 重跑一遍，中间插入并行的读 | `m1/looked.rs` | 已过 |
| G23 | 仿 Mini 的目录形状：第二个 Claude 根的 `skills` 软链回第一个，技能本身是指向旧仓的软链；导入和接管后各一份 | `crates/continuo-core/tests/takeover_skills/shared/` | 已过 |

已过的都先在 Mini 上单独跑过；整套由 CI 跑，编号在 m1-d3 的提交记录和交付汇报里。

**结果怎么存**：每条用例跑完写一份 `target/acceptance/m1/<编号>.json`，不进仓库。CI 上传成附件（`acceptance-ubuntu-latest`、`acceptance-macos-latest`、`acceptance-ui`），这张表引用运行编号。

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

### 7.0 准备（每次都做）

1. 用要发布的那个提交打包：`cd apps/desktop && npm ci && npm run build && npm run app:build`。再编 CLI：`cargo build --release -p continuo-cli --locked`。
2. `./target/release/continuo version`，`owner_auth` 必须是 `macos`。如果是 `test-double`，停，包打错了。
3. `scripts/m1-acceptance-home.sh`，会打印 `ROOT`、`A`、`B`、`REMOTE`。把它们设成变量。里面全是虚构内容，不碰真实配置。
4. 打开 App：`HOME=$A apps/desktop/src-tauri/target/release/bundle/macos/Continuo.app/Contents/MacOS/continuo-desktop`。打开后看一眼「本机应用」里的路径，都应在 `$ROOT` 底下；不是就立刻退出。
5. 做完：退出 App，删掉 `$ROOT`。

`HOME` 换了以后，登录钥匙串和 SSH 钥匙不一定跟着换。准备阶段先用「改存成文件」，真钥匙串只在 7.6 里验。

### 7.1 确认框和系统验证

| 做 | 应该看到 | 结果 |
|---|---|---|
| 知识库里改一条普通文字，保存 | 只有 Continuo 的确认框，没有系统验证 | |
| 改技能里的脚本，保存 | 先是确认框，有确认码；点「确认」后出 macOS 验证，框里是同一个确认码 | |
| 同上，在系统框里点取消 | 页面说没有改动；`$A/library` 里 `git log -1` 没变 | |
| 同上，连输三次错密码 | 同上 | |
| 同上，用 Touch ID；再用登录密码做一次 | 都成功，提交多一个 | |
| 确认框开着，用终端改同一条，再点确认 | 说内容变过，要重新确认；没有覆盖 | |
| 连续取消 4 次 | 第 3 次之后不再弹，说明还要等多久，并写着「如果那几次不是你点出来的，先找出并停掉在要求验证的程序」；满 5 分钟后只再弹一次 | |
| 系统验证框开着时锁屏（Control+Cmd+Q），等一会儿再解锁 | 没有改动。记下系统返回了什么：马上返回「系统取消」（-4），还是框一直在、满 120 秒才算没人答。看 `~/.config/continuo/state/owner-checks.json`（在账户自己的主目录，不在 `$A`）：锁屏那一刻 `failures` 加了一，还是 `open` 里那条留着。两种都应算一次没通过，不会多算 | |
| 先锁屏再让它弹：终端里 `sleep 20` 后跑一次要验证的操作，马上锁屏，两分钟后解锁 | 没有改动。记下是返回 -1004（没弹成，不算次数）、-4，还是解锁后框才出现 | |

**同一处代码变化，一次确认、一次验证**（`m1-pages-7` 进 `m1-ui` 以后才能做）

准备：在 `$A` 的库里放三条用 `npx` 或 `python3` 启动的连接，再放一个带 `scripts/run.sh` 的技能，都加进共用组合，七个落点全部应用好。然后改 `scripts/run.sh` 一行，保存，再同步一次。

做：同步页总览点「去确认」，再点「看过了，全部接受」，再点「去确认」。应该看到：

1. Continuo 的系统确认框只弹一次，第一行写「一次接受同一处代码改动：连接 3 个、技能 1 个、落点 7 个，共 28 项」。
2. 点「确认」后，macOS 验证只弹一次，里面是同一个确认码。
3. 通过以后「等你处理」清空，七个落点都用上新脚本。
4. 从总览开始，一共点 4 次、验证 1 次。

这 4 次里，系统确认框那一次是照代码数的，没有真弹过，这条就是核对它。

### 7.2 关窗口时有没保存的修改

改一条不保存，分别用：红色关闭按钮、Cmd+Q、Dock 图标右键退出。每次都应该弹「放弃没保存的修改？」。点「继续编辑」：窗口还在，内容还在。点「放弃修改」：退出，重开后是原来的内容。没有修改时直接退出，不弹框。

### 7.3 密钥和口令输入窗

| 做 | 应该看到 | 结果 |
|---|---|---|
| 设备与密钥 → 填写新密钥 | 单独的系统小窗输入，内容是圆点，页面里没有输入框 | |
| 空着点确认；粘贴两行 | 分别说「还没有输入。」「只能是一行，中间不能换行。」 | |
| 创建恢复口令 | 小窗显示一次，要再输一遍；输错说「和显示的口令不一样，再输一遍。」 | |
| 完成后在页面、`$A/.config/continuo` 和 `$A/library` 里搜刚才的密钥和口令 | 搜不到 | |

### 7.4 App 自己同步

1. 向导里看过首次说明后，把 `$REMOTE` 连上，点「立即同步」。
2. 用 CLI 在 `$B` 加入同一个仓，改一条普通文字，推上去。
3. `$A` 的 App 开着不动，最多等 5 分钟多一点：内容应自己到，`$A` 里的 agent 文件更新，「记录」里多一条，可以撤回。
4. 在 `$A` 的 App 里改一条并保存，等约 30 秒：不点同步也应推上去（`git -C $REMOTE log -1`）。
5. 把 `$REMOTE` 改个名再等一轮：同步页说明最近一次自动同步失败的原因。改回来，下一轮恢复。

### 7.5 App 和 CLI 结果一样

复制两份 `$A`。一份在 App 里改一条共用文字并写入，另一份用 CLI 做同样的事。比较两份的 agent 文件：`diff -r` 应没有差别（`.config/continuo` 里的时间和编号不算）。

### 7.6 真钥匙串

在这台 Mac 上新建一个 macOS 测试用户，登录进去做，不用自己的账号。

1. 装 App，走一遍「从这台电脑导入」，设备钥匙用钥匙串。
2. 填一条密钥，放行，写进 agent；重启电脑后再同步一次，仍能打开。
3. 在「钥匙串访问」里锁住钥匙串再同步：应说清打不开，不崩，不改文件；解锁后恢复。
4. 建恢复口令，再新建第二个测试用户，用口令恢复。
5. 用真的 Claude Code、Codex、Hermes 各开一个新会话，问它一条导入的规则，应答得出来；技能能调起。
6. 删掉两个测试用户。

### 7.7 Mini 真的切换

最后做，前面都过了、丙类也过了再做。前提：P1、P2、P8、P9、P10、P16 都修好并进了要发布的提交，G4–G7、G12、G23 都通过。

1. 记录原状态：`~/.task` 的合并驱动配置（`git -C ~/.task config --get-regexp '^merge\.'`）、七个指令文件和三处 MCP 配置的 sha256、技能目录里每个软链的指向。
2. 停用旧入口：不再运行 `me sync`、my-hub 页面的同步按钮、`link-skills`、`link-rules`、`sync-all`。服务都不停。
3. App 里走「从这台电脑导入」，扫描结果应列出 `~/.claude`、`~/.claude-personal`、Codex 的默认和两个 profile、Hermes 的 default 和 mambo。少一个就停。
4. 看完预览，先不接管，用一天，确认导入的内容对。
5. 接管。核对：七个指令文件各只有一份内容、技能没有重复、三家各开新会话能用。
6. 改一条共用文字，应恰好变 5 处；改一条工作文字，恰好 3 处。
7. 整批退回，和第 1 步的记录逐项比，一致后再接管一次。
8. 再查一次 `~/.task` 的驱动配置，应和第 1 步一样。

## 8. 丙：要真实 GitHub 私有仓的

### 8.0 准备

1. 做完 7.0。另外确认 `gh` 已装。
2. 在 GitHub 网页上新建两个空仓：一个私有、一个公开，名字随便，只放虚构内容，验收完删掉。不用任何已有的仓库。
3. 用 HTTPS 地址：`HOME=$A gh auth login`，再 `HOME=$A gh auth setup-git`。SSH 会用到自己真实的钥匙，单独在 8.6 验。
4. 从终端打开 App（7.0 第 4 步）。不要在自己的账号里双击打开，那样用的是真实 HOME。双击打开能不能找到 `gh`（P1），在 7.6 的测试用户里验：双击打开，做一遍 8.1，结果应和从终端打开一样。

### 8.1 首次连接

| 做 | 应该看到 | 结果 |
|---|---|---|
| 向导填私有仓地址，「核对并连接」 | 确认框里是这个地址，没有「没法自动核实」 | |
| 第一次推送 | 说已经推到私有仓；GitHub 上有 `main` | |
| 立即同步第二次 | 没有新提交 | |

### 8.2 公开仓被拒

填公开仓地址。应直接拒绝，GitHub 上那个仓仍是空的。

### 8.3 在网页上读

在 GitHub 网页上打开 `notes/` 里的一条、`skills/fold/SKILL.md`、`sets/`、`layouts/`：都是能直接读的文字。`secrets/` 里只有 `.age` 密文和清单。

### 8.4 用口令在第二台恢复

用 `$B` 打开 App，「从私有仓恢复」→ 填地址 → 输恢复口令 → 选布局 → 写入。比较 `$A` 和 `$B` 的 agent 文件，除了各自的本机变量都相同。

### 8.5 出错时说得清

| 做 | 应该看到 | 结果 |
|---|---|---|
| 断网后同步 | 说连不上，稍后重试；本机文件没动 | |
| `HOME=$A gh auth logout` 后同步 | 说没有登录，给出 `gh auth login` | |
| 登录后把私有仓在网页上改成公开，再同步 | 拒绝，什么都没推 | |
| 删掉仓库再建一个同名的私有仓，再同步 | 拒绝：不是原来那个仓库 | |
| 在一条文字里写 `ghp_` 开头的假令牌，保存并同步 | 被拦下，说清哪一条；网页上搜不到，`git log -p` 也没有 | |

### 8.6 SSH 地址

在 7.6 的测试用户里，生成一把新的 SSH 钥匙加到 GitHub，用 `git@github.com:…` 地址做一遍 8.1。做完从 GitHub 删掉那把钥匙。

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
| P20 | `local.receipts` 太慢，读的时候别的操作都得等 | 实测，G22：七个落点的电脑上一次要几秒到几十秒，一直占着独占锁。数据和复现步骤见 §9.1 | 打开「记录」页时，后台同步拿不到锁，让掉这一轮；人点的同步推上去了，却来不及记下推到哪（`recorded: false`），到下一轮之前 `secret.list` 显示 `unknown`、放行不了密钥 | 做 `m1-ask-first` 的那位（占锁时间一起改） |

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
