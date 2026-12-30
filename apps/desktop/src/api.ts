import { invoke, isTauri } from "@tauri-apps/api/core";
import type { Method } from "./operations";

export const desktopAvailable = isTauri();
const API_VERSION = "2";

type Params = Record<string, unknown>;
interface Failure {
  code: string;
  message: string;
  details?: Record<string, unknown>;
}
interface Envelope<T> {
  api_version: string;
  ok: boolean;
  data: T;
  error?: Failure;
}

/** One row of `system.describe`: only what this entry point is allowed to call is listed. */
export interface Operation {
  method: string;
  write: boolean;
  network: boolean;
  admin: boolean;
  confirm: "never" | "if_high_risk" | "always";
  /** False while the service has no code for it yet. */
  implemented: boolean;
}
export interface Connection {
  mode: "app" | "web";
  version: string;
  permissions: { write: boolean; network: boolean; admin: boolean };
  operations: ReadonlyMap<string, Operation>;
}

/** What a change that needs local confirmation shows before it is approved. */
export interface ConfirmationRequest {
  method: Method;
  /** Empty when the service gave no preview to this entry point. */
  binding: string;
  /** What happens, to whom, and where it comes from. */
  summary: string[];
  /** Digests, fingerprints and complete settings, for whoever wants to compare them. */
  details: string[];
  effects: { kind: string; path?: string; entry?: string; detail: string }[];
  /** What to show first when the summary and the effects are too long; `null` when they fit. */
  overview: {
    summary: string[];
    summary_more: string | null;
    totals: string | null;
    effects: { kind: string; text: string }[];
    effects_more: string | null;
  } | null;
  /** `owner`: after confirming, macOS verifies the device owner (Touch ID or login password). */
  assurance: "presence" | "owner";
  /** Short code of the binding, shown again by the native dialog and the macOS prompt. */
  code: string;
}

/** A refused or failed call. People see `describeError(error)`, never `message`. */
export class ServiceError extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly details: Record<string, unknown> = {},
    readonly method?: Method,
  ) {
    super(message);
  }
}
/** The service needs the person to confirm on this machine. `useLocalAction` handles it. */
export class NeedsLocalConfirmation extends ServiceError {
  constructor(readonly request: ConfirmationRequest) {
    super(
      "needs_local_confirmation",
      "local confirmation required",
      {},
      request.method,
    );
  }
}

const SESSION_KEY = "continuo.web.session";
let webToken: string | null = null;

function forgetSession() {
  webToken = null;
  sessionStorage.removeItem(SESSION_KEY);
}

/** The one-time launch token from the URL the Web service printed, removed from the address bar. */
function launchToken(): string | null {
  const match = /^#launch=([0-9a-f]{64})$/.exec(window.location.hash);
  if (!match) return null;
  history.replaceState(null, "", window.location.pathname);
  return match[1];
}

const headers = () => ({
  "Content-Type": "application/json",
  "X-Continuo-Client": "web-v1",
  Authorization: `Bearer ${webToken}`,
});

async function openSession(): Promise<Connection["permissions"]> {
  try {
    const launch = launchToken();
    if (launch) {
      const response = await fetch("/api/session", {
        method: "POST",
        headers: headers(),
        body: JSON.stringify({ launch }),
        cache: "no-store",
        signal: AbortSignal.timeout(5000),
      });
      const envelope = await response.json();
      if (!envelope.ok) throw new Error("refused");
      sessionStorage.setItem(SESSION_KEY, envelope.data.token);
    }
    webToken = sessionStorage.getItem(SESSION_KEY);
    if (!webToken) throw new Error("no session");
    const response = await fetch("/api/info", {
      headers: headers(),
      cache: "no-store",
      signal: AbortSignal.timeout(5000),
    });
    const envelope = await response.json();
    if (!envelope.ok) throw new Error("refused");
    const { writes, network, admin } = envelope.data.permissions;
    return { write: writes, network, admin };
  } catch {
    forgetSession();
    throw new ServiceError("not_connected", "no local Web session");
  }
}

export async function connect(): Promise<Connection> {
  const permissions = desktopAvailable
    ? { write: true, network: true, admin: true }
    : await openSession();
  const [{ operations }, { version }] = await Promise.all([
    call<{ operations: Operation[] }>("system.describe"),
    call<{ version: string }>("system.version"),
  ]);
  return {
    mode: desktopAvailable ? "app" : "web",
    version,
    permissions,
    operations: new Map(operations.map((op) => [op.method, op])),
  };
}

/**
 * How many editors hold something unsaved, for the App's own question before its window closes
 * or it quits. The browser asks by itself (`beforeunload`).
 */
export async function tellDrafts(count: number) {
  if (!desktopAvailable) return;
  try {
    await invoke("drafts", { count });
  } catch {
    // Without an answer the App closes without asking, as it always did.
  }
}

/** App only: `listener` hears of every look at the remote the App took by itself. */
export function onChecked(listener: () => void): () => void {
  window.addEventListener("continuo:checked", listener);
  return () => window.removeEventListener("continuo:checked", listener);
}

export interface LastCheck {
  /** Seconds since 1970. */
  at: number;
  error: ServiceError | null;
}
/** App only: how the look the App last took by itself ended; `null` before the first one. */
export async function lastCheck(): Promise<LastCheck | null> {
  if (!desktopAvailable) return null;
  const last = await invoke<{ at: number; error: Failure | null } | null>(
    "last_check",
  );
  const error = last?.error;
  return (
    last && {
      at: last.at,
      error: error
        ? new ServiceError(error.code, error.message, error.details, "sync.run")
        : null,
    }
  );
}

let tickets = 0;
const stopped = () => new ServiceError("cancelled", "stopped by the person");
/** The time a browser waits for an answer, or less when `signal` says so. */
function patience(signal?: AbortSignal): AbortSignal {
  const limit = AbortSignal.timeout(125_000);
  if (!signal) return limit;
  const either = new AbortController();
  for (const one of [signal, limit])
    one.addEventListener("abort", () => either.abort(), { once: true });
  return either.signal;
}

async function send<T>(
  command: "api_call" | "api_confirm",
  method: Method,
  params: Params,
  binding?: string,
  signal?: AbortSignal,
): Promise<Envelope<T>> {
  if (signal?.aborted) throw stopped();
  if (desktopAvailable) {
    const ticket = signal && `${Date.now()}-${++tickets}`;
    const cancel = () => void invoke("api_cancel", { ticket }).catch(() => {});
    signal?.addEventListener("abort", cancel, { once: true });
    try {
      return await invoke<Envelope<T>>(command, {
        method,
        params,
        binding,
        ...(ticket && { ticket }),
      });
    } catch {
      throw new ServiceError("service_unavailable", "invoke failed");
    } finally {
      signal?.removeEventListener("abort", cancel);
    }
  }
  if (!webToken)
    throw new ServiceError("not_connected", "no local Web session");
  try {
    const response = await fetch("/api/call", {
      method: "POST",
      headers: headers(),
      body: JSON.stringify({ method, params }),
      signal: patience(signal),
    });
    const result = await response.json();
    if (response.status === 401) forgetSession();
    if (result.api_version !== API_VERSION || typeof result.ok !== "boolean")
      throw new Error("invalid response");
    return result;
  } catch {
    if (signal?.aborted) throw stopped();
    throw new ServiceError("connection_lost", "no answer from the local Web");
  }
}

function unwrap<T>(method: Method, result: Envelope<T>): T {
  if (result.ok) return result.data;
  const {
    code,
    message,
    details = {},
  } = result.error ?? {
    code: "service_unavailable",
    message: "no error body",
  };
  // Nothing to confirm right now: the system verification is paused (`describeError` says why).
  const paused = String(details.reason).startsWith("owner_");
  if (code !== "needs_local_confirmation" || paused)
    throw new ServiceError(code, message, details, method);
  const binding = String(details.binding ?? "");
  throw new NeedsLocalConfirmation({
    method,
    binding,
    summary: (details.summary as string[]) ?? [],
    details: (details.details as string[]) ?? [],
    effects: (details.effects as ConfirmationRequest["effects"]) ?? [],
    overview: (details.overview as ConfirmationRequest["overview"]) ?? null,
    assurance: details.assurance === "owner" ? "owner" : "presence",
    code: String(details.code ?? ""),
  });
}

/**
 * One catalog operation through `Service::call`. Aborting `signal` stops it, unless its changes
 * are being made already; the answer is then `cancelled`.
 */
export async function call<T>(
  method: Method,
  params: Params = {},
  signal?: AbortSignal,
): Promise<T> {
  return unwrap(
    method,
    await send<T>("api_call", method, params, undefined, signal),
  );
}

/**
 * App only, and only for `useLocalAction`: ask the App to confirm the preview this window
 * showed. The webview cannot approve anything itself: Rust shows its own native dialog with
 * the request core computes, and when `request.assurance` is `owner`, macOS then verifies the
 * device owner for that one binding. A plan that changed since is refused as stale.
 */
export async function confirmLocally<T>(
  request: ConfirmationRequest,
  params: Params,
): Promise<T> {
  if (!desktopAvailable) throw new NeedsLocalConfirmation(request);
  return unwrap(
    request.method,
    await send<T>("api_confirm", request.method, params, request.binding),
  );
}
