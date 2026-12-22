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
  error?: { code: string; message: string; details?: Record<string, unknown> };
}
export const desktopAvailable = isTauri();
const API_VERSION = "2";
export interface Tool {
  name: string;
  description: string;
  inputSchema: Record<string, unknown>;
}
/**
 * The local service has no remote execution hosts (D1 removed the SSH path). `kind` is always
 * "local" now; "ssh", `epoch` and the paths stay in the type only until D2a removes the old
 * views that still read them.
 */
export interface Execution {
  id: string;
  kind: "local" | "ssh";
  label: string;
  destination?: string;
  data_dir?: string;
  epoch?: string;
  connected: boolean;
}
export interface Host {
  id: string;
  label: string;
  destination: string;
  binary: string;
  data_dir: string;
  revision: string;
  permissions: Connection["permissions"];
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
export function remoteExecution() {
  return false;
}
export function executionLabel() {
  return "本机";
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
    network?: boolean;
    probes?: boolean;
    processes?: boolean;
  };
  tools?: Tool[];
}
/** What a change that needs local confirmation shows before it is approved. */
export interface ConfirmationRequest {
  method: string;
  binding: string;
  summary: string[];
  effects: { kind: string; path?: string; entry?: string; detail: string }[];
  /** `owner`: after confirming, macOS verifies the device owner (Touch ID or login password). */
  assurance?: "presence" | "owner";
  /** Short code of the binding, shown again by the native dialog and the macOS prompt. */
  code?: string;
}
/** Thrown when the service needs the person to confirm on this machine. */
export class NeedsLocalConfirmation extends Error {
  constructor(readonly request: ConfirmationRequest) {
    super(
      desktopAvailable
        ? "这项修改需要你在本机确认。"
        : "这项修改需要本机确认：请在 Continuo App 或终端里确认，浏览器不能代为批准。",
    );
  }
}

const local: Execution = {
  id: "local",
  kind: "local",
  label: "本机",
  connected: true,
};
const SESSION_KEY = "continuo.web.session";
let webToken: string | null = null;

/** The one-time launch token from the URL the Web service printed, removed from the address bar. */
function launchToken(): string | null {
  const match = /^#launch=([0-9a-f]{64})$/.exec(window.location.hash);
  if (!match) return null;
  history.replaceState(null, "", window.location.pathname);
  return match[1];
}

export async function connect(): Promise<Connection> {
  if (desktopAvailable) {
    const catalog = await call<{
      operations: {
        tool: string;
        description: string;
        input_schema: Record<string, unknown>;
      }[];
    }>("system.describe");
    return {
      mode: "app",
      execution: local,
      control_writable: false,
      permissions: { writes: true, admin: true, sync: true, network: true },
      tools: catalog.operations.map((op) => ({
        name: op.tool,
        description: op.description,
        inputSchema: op.input_schema,
      })),
    };
  }
  try {
    const launch = launchToken();
    if (launch) {
      const response = await fetch("/api/session", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-Continuo-Client": "web-v1",
        },
        body: JSON.stringify({ launch }),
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
      sessionStorage.setItem(SESSION_KEY, envelope.data.token);
    }
    webToken = sessionStorage.getItem(SESSION_KEY);
    if (!webToken) throw new Error("unavailable");
    const response = await fetch("/api/info", {
      headers: {
        "X-Continuo-Client": "web-v1",
        Authorization: `Bearer ${webToken}`,
      },
      cache: "no-store",
      signal: AbortSignal.timeout(5000),
    });
    const envelope = await response.json();
    if (!response.ok || !envelope.ok) throw new Error("unavailable");
    return { ...envelope.data, mode: "web", execution: local };
  } catch {
    webToken = null;
    sessionStorage.removeItem(SESSION_KEY);
    throw new Error(
      "尚未连接本机服务。请启动 Continuo Web，并打开终端显示的一次性本地地址。",
    );
  }
}

async function send<T>(
  command: "api_call" | "api_confirm",
  method: string,
  params: Record<string, unknown>,
  binding?: string,
): Promise<Envelope<T>> {
  if (desktopAvailable)
    return invoke<Envelope<T>>(command, { method, params, binding });
  if (command === "api_confirm")
    throw new NeedsLocalConfirmation({
      method,
      binding: binding ?? "",
      summary: [],
      effects: [],
    });
  if (!webToken) await connect();
  try {
    const response = await fetch("/api/call", {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "X-Continuo-Client": "web-v1",
        Authorization: `Bearer ${webToken}`,
      },
      body: JSON.stringify({ method, params }),
      signal: AbortSignal.timeout(125_000),
    });
    const result = await response.json();
    if (response.status === 401) {
      webToken = null;
      sessionStorage.removeItem(SESSION_KEY);
    }
    if (result.api_version !== API_VERSION || typeof result.ok !== "boolean")
      throw new Error("invalid response");
    return result;
  } catch {
    throw new Error(
      "本机服务连接中断。请确认终端服务仍在运行，刷新状态后再尝试，避免重复提交修改。",
    );
  }
}

const messages: Record<string, string> = {
  permission_denied: "当前入口未开启这个操作。",
  needs_local_confirmation:
    "这项修改需要本机确认：请在 Continuo App 或终端里确认。",
  confirmation_declined: "已取消，没有任何改动。",
  confirmation_stale: "计划已变化，请重新预览后再确认。",
  plan_changed: "计划已变化，请重新预览。",
  cancelled: "已取消，没有提交任何改动。",
  blocked: "这项改动被暂停，请查看原因后处理。",
  busy: "另一个 Continuo 操作正在进行，请稍后重试。",
  journal_pending: "上次写入中断，请先处理列出的文件。",
  not_implemented: "这个操作在当前版本尚不可用。",
  unknown_method: "这个操作不存在或已移除。",
  web_unauthorized: "本机 Web 会话已失效，请重新打开终端显示的本地地址。",
  web_unavailable: "本机核心已停止，请重启 Web 服务，再刷新确认操作结果。",
  not_found: "要找的内容不存在，请刷新。",
};

/** Why macOS did not verify the device owner (review B M3); nothing was changed. */
const ownerRefusals: Record<string, string> = {
  failed: "macOS 没有验证通过（Touch ID 或登录密码），没有任何改动。",
  cancelled: "macOS 验证已取消或超时，没有任何改动。",
  unavailable:
    "这台机器无法进行 macOS 系统验证（需要 macOS 并设置登录密码），没有任何改动。",
};

function unwrap<T>(method: string, result: Envelope<T>): T {
  if (result.ok) return result.data;
  const error = result.error;
  if (error?.code === "needs_local_confirmation" && error.details)
    throw new NeedsLocalConfirmation({
      method,
      binding: String(error.details.binding ?? ""),
      summary: (error.details.summary as string[]) ?? [],
      effects: (error.details.effects as ConfirmationRequest["effects"]) ?? [],
      assurance: error.details.assurance === "owner" ? "owner" : "presence",
      code:
        typeof error.details.code === "string" ? error.details.code : undefined,
    });
  const owner = error?.details?.assurance === "owner";
  if (error?.code === "confirmation_declined" && owner)
    throw new Error(
      ownerRefusals[String(error.details?.reason ?? "")] ??
        ownerRefusals.failed,
    );
  throw new Error(
    messages[error?.code ?? ""] ?? error?.message ?? "操作未完成，请重试。",
  );
}

/** One catalog operation through `Service::call`. */
export async function call<T>(
  method: string,
  params: Record<string, unknown> = {},
): Promise<T> {
  return unwrap(method, await send<T>("api_call", method, params));
}

/**
 * App only: ask the App to confirm the preview this window showed. The webview cannot
 * approve anything itself: Rust shows its own native dialog with the request core computes,
 * and when `request.assurance` is `owner`, macOS then verifies the device owner for that one
 * binding. A plan that changed since the preview is refused as stale.
 */
export async function confirmLocally<T>(
  method: string,
  params: Record<string, unknown>,
  request: ConfirmationRequest,
): Promise<T> {
  return unwrap(
    method,
    await send<T>("api_confirm", method, params, request.binding),
  );
}

/** D1 removed execution hosts and the SSH path; nothing is left to control. */
export async function connectionControl<T>(
  _action: string,
  _params: Record<string, unknown> = {},
): Promise<T> {
  throw new Error("执行主机管理已移除：Continuo 只管理本机。");
}
