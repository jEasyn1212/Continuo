import { invoke, isTauri } from "@tauri-apps/api/core";

export type Kind =
  | "identity"
  | "task"
  | "capability"
  | "mcp"
  | "session"
  | "prompt"
  | "reference"
  | "preset"
  | "workspace";
export interface Event {
  revision: string;
  entity_id: string;
  name: string;
  kind: Kind | "device";
  data: Record<string, unknown>;
  deleted: boolean;
  timestamp_ms: number;
  device_id: string;
  parents: string[];
}
export interface Entity {
  id: string;
  kind: Kind | "device";
  conflicted: boolean;
  heads: Event[];
}
export interface Status {
  device_id: string;
  counts: Record<Kind, number>;
  conflicts: number;
  event_count: number;
  sync_configured: boolean;
  last_sync: string | null;
}
export interface Adapter {
  id: string;
  name: string;
  executable: string;
  capabilities: Record<string, unknown>;
}
interface Envelope<T> {
  api_version: string;
  ok: boolean;
  data: T;
  error?: { code: string; message: string; details?: unknown };
}
export const desktopAvailable = isTauri();
export interface Tool {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
}
export interface Execution {
  id: string;
  kind: "local" | "ssh";
  label: string;
  destination?: string;
  data_dir: string;
  epoch: string;
  connected: boolean;
}
export interface Host {
  id: string;
  label: string;
  destination: string;
  binary: string;
  data_dir: string;
  revision: string;
  permissions: {
    writes: boolean;
    admin: boolean;
    sync: boolean;
    probes: boolean;
    processes: boolean;
  };
}
export interface ConnectionState {
  revision: string;
  hosts: Host[];
  selected: string;
  execution: Execution;
  permissions: Connection["permissions"];
  control_writable: boolean;
  compatible?: boolean;
  version?: { version?: string; local_index?: number };
}
let execution: Execution | undefined;
export function remoteExecution() {
  return execution?.kind === "ssh";
}
export function executionLabel() {
  return execution?.label ?? "本机";
}
export interface Connection {
  execution?: Execution;
  control_writable?: boolean;
  mode: "app" | "web";
  compatible?: boolean;
  version?: { version?: string; local_index?: number };
  permissions: {
    writes: boolean;
    admin: boolean;
    sync: boolean;
    probes?: boolean;
    processes?: boolean;
  };
  tools?: Tool[];
}
let webToken: string | null = null;
export async function connect(): Promise<Connection> {
  if (desktopAvailable) {
    const state = await connectionControl<ConnectionState>("status");
    execution = state.execution;
    const catalog = await call<{
      operations: {
        tool: string;
        description: string;
        input_schema: Record<string, unknown>;
      }[];
    }>("system.describe");
    return {
      mode: "app",
      compatible: state.compatible,
      version: state.version,
      execution: state.execution,
      control_writable: state.control_writable,
      permissions: state.permissions,
      tools: catalog.operations.map((op) => ({
        name: op.tool,
        description: op.description,
        inputSchema: op.input_schema,
      })),
    };
  }
  try {
    const response = await fetch("/api/bootstrap", {
      headers: { "X-Continuo-Client": "web-v1" },
      cache: "no-store",
      signal: AbortSignal.timeout(5000),
    });
    const envelope = await response.json();
    if (
      !response.ok ||
      !envelope.ok ||
      typeof envelope.data?.token !== "string"
    )
      throw new Error("unavailable");
    webToken = envelope.data.token;
    execution = envelope.data.execution;
    return {
      ...envelope.data,
      tools: envelope.data.tools.filter(
        (t: Tool) => t.name !== "continuo_connection_control",
      ),
    };
  } catch {
    webToken = null;
    throw new Error(
      "尚未连接本机服务。请启动 Continuo Web 后，从终端显示的本地地址打开。启动步骤见页面提示。",
    );
  }
}
export async function call<T>(
  method: string,
  params: Record<string, unknown> = {},
): Promise<T> {
  let result: Envelope<T>;
  let epoch = execution?.epoch;
  if (desktopAvailable)
    result = await invoke<Envelope<T>>("api_call", { method, params, epoch });
  else {
    if (!webToken) await connect();
    epoch = execution?.epoch;
    try {
      const response = await fetch("/api/call", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-Continuo-Client": "web-v1",
          Authorization: `Bearer ${webToken}`,
        },
        body: JSON.stringify({ method, params, epoch }),
        signal: AbortSignal.timeout(125_000),
      });
      result = await response.json();
      if (result.api_version !== "1" || typeof result.ok !== "boolean")
        throw new Error("invalid response");
      if (response.status === 401) webToken = null;
    } catch {
      webToken = null;
      throw new Error(
        "本机服务连接中断。请确认终端服务仍在运行，刷新状态后再尝试，避免重复提交修改。",
      );
    }
  }
  if (epoch && execution?.epoch !== epoch)
    throw new Error(
      "执行主机已切换，这次旧主机的结果已丢弃。请读取当前主机状态。",
    );
  if (!result.ok) {
    const messages: Record<string, string> = {
      execution_host_changed: "执行主机已切换，请重新读取状态后再操作。",
      remote_path_required:
        "请填写远程主机上的路径，Air 的文件选择框不能选择 Mini 的文件。",
      ssh_unavailable:
        "SSH 未连接。请检查 SSH 别名、密钥和已验证的主机指纹，然后明确重新连接。",
      ssh_disconnected: "SSH 已断开。请重新连接并核对远程状态后再操作。",
      ssh_result_uncertain:
        "连接中断或超时，远程修改可能已完成。请重新连接核对结果，不要直接重复提交。",
      ssh_protocol_error:
        "远程 CLI 不兼容或输出不是有效 MCP，请检查二进制路径及版本。",
      unsafe_project_directory:
        "源码目录与 Continuo 数据目录需要分开放置，避免循环链接和暴露本机数据。",
      project_destination_exists:
        "目标目录已经存在或已变化，请选择新目录；已有源码不会覆盖，可直接绑定。",
      project_clone_plan_changed:
        "项目、绑定或存放位置已变化，请重新预览后确认获取源码。",
      project_clone_confirmation_required:
        "请先核对仓库地址和实际存放位置，再确认获取源码。",
      project_clone_timeout:
        "获取源码已超时，已有目录保留。可先用 Git/SVN 获取，再选择本机目录。",
      project_checkout_failed:
        "获取源码失败，请检查网络、仓库地址与原生 Git/SVN 凭据；已有目录未改动。",
      project_tool_unavailable:
        "本机缺少所需工具。请安装 Git/SVN，或直接填入已有源码的路径。",
      directory_picker_unsupported:
        "此平台暂不支持原生目录选择，请在路径框中填写目录。",
      project_clone_binding_failed:
        "源码已下载并保留，但绑定未完成。请刷新并选择预览中的实际目录进行绑定。",
      invalid_workspace:
        "请检查工作区字段；项目引用使用不含凭据或查询参数的 HTTPS 地址，本机路径单独绑定。",
      workspace_mapping_conflict:
        "工作区或本机项目绑定已变化，请刷新核对，草稿保留。",
      workspace_plan_changed: "工作区内容或本机绑定已变化，请重新预览。",
      workspace_modified:
        "生成文件已被外部修改，将保留原文件；请检查后再使用。",
      workspace_busy: "另一个入口正在更新这个工作区，请稍后重试。",
      unsafe_workspace_path:
        "请选择不含符号链接、特殊文件或路径跳转的真实目录。",
      revision_conflict: "这条记录已在其他入口更新，请刷新后重新查看版本。",
      process_busy: "当前 agent 存在尚未结束的受管运行，先停止或检查中断状态。",
      process_revision_conflict: "运行状态或控制版本已变化，请刷新再操作。",
      process_owner_present: "监管者仍持有锁，请请求停止，不能标记为中断。",
      process_confirmation_required: "需要明确确认此次模拟运行或控制操作。",
      process_run_exists: "运行 ID 已使用，先查看原结果；重试需新的 ID。",
      deployment_revision_conflict: "本机配置选择已变化，请刷新并重新预览。",
      deployment_plan_changed: "源定义或映射已变化，请重新预览配置。",
      deployment_source_changed: "当前生成文件的源已变化，请重新预览并投递。",
      managed_config_modified:
        "生成文件在外部已被修改；保留文件并重新检查，不能覆盖或启动。",
      permission_denied: "当前入口未获授权执行这个操作。",
      invalid_path: "请输入这台设备上的绝对路径。",
      selection_conflict: "当前身份已被其他入口切换，请刷新后再选择。",
      invalid_identity_profile: "请检查身份字段类型和长度，关联记录不能重复。",
      identity_bindings_unavailable:
        "关联的能力或 MCP 缺失、已删除或存在冲突。请检查关联并修复。",
      invalid_identity: "请选择没有冲突且仍有效的身份。",
      invalid_mcp_profile:
        "请检查 MCP 定义。注册名称不含空格，本机路径留在映射中，敏感值使用引用。",
      invalid_mcp_mapping:
        "请检查本机绝对路径、参数数组与 NAME=env:VARIABLE 引用。",
      mcp_mapping_conflict:
        "定义或本机映射已经变化，草稿已保留，请重新核对版本。",
      mcp_unavailable: "MCP 定义已删除或存在并发版本，请先修复。",
      mcp_not_ready: "MCP 定义或本机环境尚未就绪，请先处理检查项。",
      mcp_adapter_unsupported:
        "此 agent 不支持这些字段。Codex 支持 cwd；其他 agent 请留空。Codex 环境引用需使用相同的源变量名与目标名。",
      mcp_confirmation_required: "请明确确认这一版 MCP 操作。",
      mcp_native_invalid:
        "原生 MCP 配置无法安全解析，原文件已保留。请检查格式。",
      mcp_native_modified:
        "连接被外部修改，Continuo 不会覆盖。可在预览中解除管理，保留原生配置。",
      mcp_name_conflict:
        "同名原生连接已存在。请明确纳入管理，或更换仓库中的注册名称。",
      workspace_mcp_unsupported:
        "所选 agent 暂不支持工作区级 MCP 配置，请在「实例」管理 profile 的连接。",
      mcp_scope_invalid: "请选择已登记的实例、工作区或 MCP。",
      mcp_install_stale: "工作区、原生配置或本机映射已变化，请刷新后重新预览。",
      mcp_key_collision: "选中的 MCP 使用了相同注册名称，请先调整仓库定义。",
      mcp_install_changed: "原生配置、定义或管理状态已变化。请刷新后重新预览。",
      mcp_recovery_required: "需要恢复中断的 MCP 安装，然后重新读取配置。",
      mcp_recovery_conflict:
        "中断的安装出现外部修改，已保留文件和恢复记录。请先检查原生文件。",
      mcp_probe_transport_unsupported:
        "HTTP 连接检查和 OAuth 登录请在 agent 中进行。",
      mcp_environment_missing:
        "当前执行主机的 Continuo 服务读不到引用的环境变量，请检查变量来源。",
      mcp_probe_platform_unsupported:
        "当前只支持 macOS/Linux 的有界连接检查，其他平台可先保存定义和注册计划。",
      mcp_busy: "这个 MCP 的连接检查已在运行，可等待或取消。",
      mcp_probe_conflict: "这次连接检查已经结束或被替换，请刷新状态。",
      invalid_capability_profile:
        "请检查能力正文、版本、来源与依赖字段。来源使用不含凭据或查询参数的 HTTPS 地址或 project:相对路径。",
      capability_unavailable: "能力已删除、类型错误或存在并发版本，请先修复。",
      capability_not_ready:
        "能力或依赖尚待检查、缺失、存在冲突或不适用于当前 agent，请在能力模块处理后重试。",
      capability_dependency_cycle: "能力依赖形成循环，请取消循环关联。",
      capability_dependency_unavailable:
        "依赖能力缺失、已删除或有冲突，请清除关联或先修复依赖。",
      capability_graph_too_large: "能力依赖图或合并正文过大，请减少本次选择。",
      capability_unsupported: "当前适配器尚未支持能力应用。",
      invalid_session_profile:
        "会话字段不符合要求。路径、账号和原始历史不要存入同步记录；引用使用 project:相对路径或无凭据的 HTTPS。",
      session_unavailable: "会话已删除或有并发版本，请先修复。",
      session_relation_unavailable:
        "关联任务或身份缺失、已删除或有冲突，请更换或清除关联。",
      session_identity_mismatch: "会话与任务身份不同，请明确调整关联。",
      session_transition_requires_reason:
        "状态变化需要新增原因，请使用会话状态记录入口。",
      invalid_session_transition: "请选择当前允许的会话状态变化。",
      invalid_session_mapping: "请填写本机绝对路径和账号引用，不填写秘密。",
      session_mapping_conflict:
        "会话或本机环境已更新，草稿已保留，请刷新核对版本。",
      session_not_ready:
        "请处理会话检查项：原生恢复需本机确认，跨 agent 接续需可用任务和身份。",
      session_adapter_unsupported: "这个 adapter 尚未实现原生会话恢复计划。",
      invalid_task_profile:
        "任务字段、状态或产物引用不符合要求。受阻需填写阻碍，完成需填写结论；产物使用 project:相对路径或不含凭据、查询参数的 HTTPS 地址。",
      invalid_task_identity:
        "关联身份缺失、已删除或存在冲突，请更换或清除任务的身份关联。",
      task_transition_requires_reason:
        "状态变化必须记录新的原因，请使用任务状态流转接口。",
      invalid_task_transition:
        "不能直接进入这个状态，请使用当前允许的状态流转。",
      task_not_ready:
        "接续前请填写目标、下一步，并确认任务仍开放且关联身份有效。",
      task_identity_mismatch:
        "所选身份与任务关联的身份不同，请明确修改任务的身份关联。",
      invalid_task: "请选择没有冲突且仍有效的任务。",
      sync_config_changed: "同步设置已变化，请刷新并核对，草稿已保留。",
      sync_disabled: "这台设备已停用同步，请核对设置后再恢复。",
      sync_key_missing: "密钥文件不存在或无法读取，请恢复原密钥后重试。",
      sync_key_changed: "配置对应的密钥文件内容已改变，请找回原密钥。",
      sync_remote_history_missing:
        "曾确认的远端历史已缺失，停止发布；检查分支与备份，不自动覆盖。",
      sync_timeout: "同步达到超时。本地数据保留，可重新读取后重试。",
      sync_cancelled: "已取消操作，发布可能已完成，重试会读取并去重。",
      sync_job_exists: "操作 ID 已使用，先查看精确结果，再用新的 ID 重试。",
      sync_job_changed: "本次同步已结束或被替换，请刷新状态。",
      sync_job_missing: "没有找到这个同步操作。",
      git_unavailable: "本机无法启动 Git，请检查安装和 PATH。",
      sync_transport_unsupported: "有界 Git 传输当前支持 macOS/Linux。",
      sync_limit: "远端规模或响应超过上限，数据未部分导入。",
      invalid_sync_repository: "远端分支不符合协议，请核对仓库。",
      missing_parent: "事件历史不完整，不能部分导入。",
      history_version_missing: "所选版本不属于这条记录，请重新核对历史。",
      invalid_restore_source: "请选择非删除的历史版本。",
      sync_not_configured: "请先配置同步仓库和加密密钥。",
      sync_busy: "另一个同步正在进行，请稍后重试。",
      incompatible_workspace:
        "仓库格式或加密密钥不匹配，请核对两台设备的配置。",
      decryption_failed: "无法解密同步内容，请核对密钥和远端数据。",
      sync_push_failed: "远端已变化或上传失败。本地修改已保留，请重新同步。",
      git_failed: "无法访问 Git 仓库，请检查仓库地址与本机 Git 登录。",
      nonportable_data:
        "本机路径、账号引用、环境、配置和原始运行状态不能放入可同步记录，包括扩展字段。请改存对应本机映射。",
      credential_not_allowed:
        "登录凭据和秘密值不能放入可同步记录，请分别保存在本机。",
      invalid_key: "请选择有效的 32 字节加密密钥文件。",
      unsafe_key_permissions: "密钥文件权限过于开放，请设置为仅本人可读写。",
      web_unauthorized: "本机服务已重启，请刷新状态重新连接。",
      skill_scope_changed:
        "这个范围的目录或配置已变化。列表已刷新，请核对后再操作。",
      skill_scope_collision: "目标位置已被外部内容占用或修改，请先确认该目录。",
      skill_scope_invalid: "请选择本机已登记的实例、工作区或 Skill。",
      skill_dependency_enabled:
        "其他启用的 Skill 依赖它，请先停用依赖它的 Skill。",
      skill_settings_invalid: "无法读取原生 Skill 设置，请检查配置后再操作。",
      application_not_ready: "应用检查未通过，请先处理缺少的配置。",
      application_stale: "组合或本机选择已变化，请重新预览。",
      ssh_timeout: "SSH 检测超时，请检查内网、主机地址和认证。",
      remote_cli_missing: "未找到远端 Continuo CLI，请安装后重新检测。",
      web_unavailable: "本机核心已停止，请重启 Web 服务，再刷新确认操作结果。",
      not_found: "这条记录已不存在，请刷新列表。",
    };
    throw new Error(
      messages[result.error?.code ?? ""] ??
        result.error?.message ??
        "操作未完成，请重试。",
    );
  }
  return result.data;
}

export async function connectionControl<T>(
  action: string,
  params: Record<string, unknown> = {},
): Promise<T> {
  let result: Envelope<T>;
  if (desktopAvailable)
    result = await invoke<Envelope<T>>("connection_control", {
      action,
      params,
    });
  else {
    if (!webToken) await connect();
    const response = await fetch("/api/connection", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-Continuo-Client": "web-v1",
        Authorization: `Bearer ${webToken}`,
      },
      body: JSON.stringify({ action, params }),
      signal: AbortSignal.timeout(35000),
    });
    result = await response.json();
    if (response.status === 401) webToken = null;
    if (result.ok && ["select", "reconnect"].includes(action)) webToken = null;
  }
  if (!result.ok) {
    const messages: Record<string, string> = {
      connection_revision_conflict: "连接配置已被其他窗口修改，请刷新后核对。",
      connection_busy: "还有操作正在执行，请完成后再切换主机。",
      invalid_connection: "请检查 SSH 别名、远程绝对路径及权限。",
      ssh_result_uncertain:
        "SSH 连接未完成。检查远程 CLI、SSH 密钥和已验证的主机指纹后再试。",
      ssh_host_key:
        "主机指纹未验证或已变更，请先在终端核对。不会自动接受新指纹。",
      ssh_authentication: "SSH 认证失败，请检查密钥、账号和密钥代理。",
      ssh_hostname: "SSH 别名无法解析，请检查 ~/.ssh/config。",
      ssh_refused: "远端拒绝连接，请检查 SSH 服务和端口。",
      ssh_network: "网络无法到达远端，请检查内网和路由。",
      ssh_unavailable: "SSH 无法启动或连接，请先在终端验证 SSH 别名。",
      ssh_timeout: "SSH 检测超时，请检查网络、主机地址和密钥认证。",
      ssh_protocol_error:
        "远程不是兼容的 Continuo 核心，请核对 CLI 路径及版本。",
      permission_denied: "这个入口没有连接管理权限，请开启本地写入和管理权限。",
    };
    throw new Error(
      messages[result.error?.code ?? ""] ??
        result.error?.message ??
        "连接操作失败",
    );
  }
  return result.data;
}
