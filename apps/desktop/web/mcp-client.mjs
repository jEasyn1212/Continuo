import { spawn } from "node:child_process";

const API_VERSION = "2";
const TIMEOUT = 120_000;

/**
 * Transport only: spawns `continuo mcp --client web`, so every operation goes through the
 * same `Service::call` and authorization as MCP, as a Web caller that can never confirm.
 * A call whose browser request went away, or that timed out, is cancelled with
 * `notifications/cancelled`; the core stops it before anything is committed.
 */
export async function connectCore({ binary, writes, network, admin, env }) {
  const args = ["mcp", "--client", "web"];
  if (writes) args.push("--allow-writes");
  if (network) args.push("--allow-network");
  if (admin) args.push("--allow-admin");
  const child = spawn(binary, args, {
    stdio: ["pipe", "pipe", "pipe"],
    ...(env ? { env } : {}),
  });
  let nextId = 0,
    buffer = "",
    dead = false;
  const pending = new Map();
  function fail() {
    if (dead) return;
    dead = true;
    for (const { reject, timer } of pending.values()) {
      clearTimeout(timer);
      reject(
        new Error("Local core stopped. Refresh before retrying a mutation."),
      );
    }
    pending.clear();
    child.kill();
  }
  child.on("error", fail);
  child.on("exit", fail);
  child.stdin.on("error", fail);
  child.stderr.resume(); // Never forward private paths or raw runtime diagnostics to HTTP.
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (chunk) => {
    buffer += chunk;
    if (Buffer.byteLength(buffer) > 16 * 1024 * 1024) return fail();
    let end;
    while ((end = buffer.indexOf("\n")) !== -1) {
      let message;
      try {
        message = JSON.parse(buffer.slice(0, end));
      } catch {
        return fail();
      }
      buffer = buffer.slice(end + 1);
      const request = pending.get(message.id);
      if (!request) continue;
      pending.delete(message.id);
      clearTimeout(request.timer);
      if (message.error)
        request.reject(new Error("Core rejected the protocol request"));
      else request.resolve(message.result);
    }
  });
  function write(message) {
    child.stdin.write(JSON.stringify(message) + "\n");
  }
  /** Resolves with the result, or with `undefined` once the request was cancelled. */
  function request(method, params = {}, signal) {
    if (dead) return Promise.reject(new Error("Local core is unavailable"));
    if (pending.size >= 64)
      return Promise.reject(new Error("Local core is busy"));
    const id = ++nextId;
    return new Promise((resolve, reject) => {
      const cancel = () => {
        if (!pending.has(id)) return;
        clearTimeout(pending.get(id).timer);
        pending.delete(id);
        if (!dead)
          write({
            jsonrpc: "2.0",
            method: "notifications/cancelled",
            params: { requestId: id, reason: "client went away" },
          });
        resolve(undefined);
      };
      const timer = setTimeout(cancel, TIMEOUT);
      pending.set(id, { resolve, reject, timer });
      if (signal) {
        if (signal.aborted) return cancel();
        signal.addEventListener("abort", cancel, { once: true });
      }
      write({ jsonrpc: "2.0", id, method, params });
    });
  }
  try {
    const info = await request("initialize", {
      protocolVersion: "2025-11-25",
      capabilities: {},
      clientInfo: { name: "continuo-local-web", version: "2" },
    });
    write({ jsonrpc: "2.0", method: "notifications/initialized" });
    const { tools } = await request("tools/list");
    const enabled = new Set(tools.map((tool) => tool.name));
    return {
      info,
      tools,
      health: () => request("ping"),
      /** The envelope of one operation, or `undefined` when it was cancelled. */
      async call(method, params, signal) {
        const name = `continuo_${method.replaceAll(".", "_")}`;
        if (!enabled.has(name))
          return {
            api_version: API_VERSION,
            ok: false,
            error: {
              code: "permission_denied",
              message: "Operation is not enabled for this Web instance",
            },
          };
        const result = await request(
          "tools/call",
          { name, arguments: params },
          signal,
        );
        if (result === undefined) return undefined;
        const envelope = result.structuredContent;
        if (
          !envelope ||
          envelope.api_version !== API_VERSION ||
          typeof envelope.ok !== "boolean"
        )
          throw new Error("Core returned an invalid response");
        return envelope;
      },
      async close() {
        fail();
        if (child.exitCode !== null || child.signalCode !== null) return;
        await new Promise((resolve) => {
          const timer = setTimeout(() => {
            child.kill("SIGKILL");
            resolve();
          }, 2000);
          child.once("close", () => {
            clearTimeout(timer);
            resolve();
          });
        });
      },
    };
  } catch (error) {
    fail();
    throw error;
  }
}
