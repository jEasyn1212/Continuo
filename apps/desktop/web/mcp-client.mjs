import { spawn } from "node:child_process";

const API_VERSION = "2";
/** For one call, waiting for a slot included. */
const TIMEOUT = 120_000;
/**
 * Calls the core runs at once: `WORKERS` in crates/continuo-cli/src/v2/mcp.rs, which refuses
 * one more. Keep it at most that; if they ever differ, the refused call answers `busy`.
 */
const SLOTS = 8;
/** Calls that may wait here for a slot, eight rounds of them. One more answers `busy`. */
const QUEUE = 8 * SLOTS;
/** The core's JSON-RPC code for "Too many calls in flight"; such a call never started. */
const REFUSED = -32000;
/** How often the core is asked whether a cancelled call has ended. */
const PROBE = 100;

const failure = (code, message) => ({
  api_version: API_VERSION,
  ok: false,
  error: { code, message },
});
const tool = (method) => `continuo_${method.replaceAll(".", "_")}`;
const busy = () => failure("busy", "Too many calls at once; nothing was done");

/**
 * Transport only: spawns `continuo mcp --client web`, so every operation goes through the
 * same `Service::call` and authorization as MCP, as a Web caller that can never confirm.
 * A call whose browser request went away, or that timed out, is cancelled with
 * `notifications/cancelled`; the core stops it before anything is committed. Calls beyond
 * what the core runs at once wait here in order. Only a core that is gone rejects a call.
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
  /** What to do with the core's next message for an id, or when the core is gone. */
  const pending = new Map();
  /** Ids of the calls the core may still be running, cancelled ones included. */
  const running = new Set();
  const queue = [];
  function fail() {
    if (dead) return;
    dead = true;
    const error = new Error(
      "Local core stopped. Refresh before retrying a mutation.",
    );
    for (const { stop } of [...pending.values(), ...queue]) stop(error);
    pending.clear();
    queue.length = 0;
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
      pending.get(message.id)?.answer(message);
    }
  });
  function write(message) {
    child.stdin.write(JSON.stringify(message) + "\n");
  }
  /** Everything but a call: the core answers these at once, whatever is running. */
  function request(method, params = {}) {
    if (dead) return Promise.reject(new Error("Local core is unavailable"));
    const id = ++nextId;
    return new Promise((resolve, reject) => {
      const end = (settle, value) => {
        clearTimeout(timer);
        pending.delete(id);
        settle(value);
      };
      const stop = (error) => end(reject, error);
      const timer = setTimeout(
        () => stop(new Error("Core did not answer")),
        TIMEOUT,
      );
      pending.set(id, {
        stop,
        answer: ({ error, result }) =>
          error
            ? stop(new Error("Core rejected the protocol request"))
            : end(resolve, result),
      });
      write({ jsonrpc: "2.0", id, method, params });
    });
  }
  function next() {
    while (!dead && running.size < SLOTS && queue.length) queue.shift().send();
  }
  function free(id) {
    pending.delete(id);
    running.delete(id);
    next();
  }
  const send = (id, name, args) =>
    write({
      jsonrpc: "2.0",
      id,
      method: "tools/call",
      params: { name, arguments: args },
    });
  /**
   * A cancelled call keeps its slot until it has really ended, which may take a while (a
   * commit under way is finished), and the core never answers it. So a cheap read is sent
   * under the same id: the core refuses it while that id is still running.
   */
  function awaitEnd(id) {
    const ask = () => send(id, tool("system.version"), {});
    let timer = setTimeout(ask, PROBE);
    const stop = () => clearTimeout(timer);
    pending.set(id, {
      stop,
      answer({ error }) {
        stop();
        if (error) timer = setTimeout(ask, PROBE);
        // Also the call's own answer, when it ended just before it was cancelled.
        else free(id);
      },
    });
  }
  /**
   * One operation: the core's JSON-RPC message, `null` when it never started for want of a
   * slot, or `undefined` once it was cancelled.
   */
  function run(name, args, signal) {
    if (dead) return Promise.reject(new Error("Local core is unavailable"));
    if (signal?.aborted) return Promise.resolve(undefined);
    if (queue.length >= QUEUE) return Promise.resolve(null);
    const id = ++nextId;
    return new Promise((resolve, reject) => {
      const end = (settle, value) => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", cancel);
        settle(value);
      };
      const call = {
        stop: (error) => end(reject, error),
        send() {
          running.add(id);
          pending.set(id, {
            stop: call.stop,
            answer(message) {
              end(resolve, message);
              free(id);
            },
          });
          send(id, name, args);
        },
      };
      /** Out of the queue without a trace, or told to the core. */
      const leave = (unsent) => {
        const place = queue.indexOf(call);
        if (place !== -1) {
          queue.splice(place, 1);
          return end(resolve, unsent);
        }
        write({
          jsonrpc: "2.0",
          method: "notifications/cancelled",
          params: { requestId: id, reason: "client went away" },
        });
        end(resolve, undefined);
        awaitEnd(id);
      };
      const cancel = () => leave(undefined);
      const timer = setTimeout(() => leave(null), TIMEOUT);
      signal?.addEventListener("abort", cancel, { once: true });
      queue.push(call);
      next();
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
        const name = tool(method);
        if (!enabled.has(name))
          return failure(
            "permission_denied",
            "Operation is not enabled for this Web instance",
          );
        const message = await run(name, params, signal);
        if (message === undefined) return undefined;
        if (message === null || message.error?.code === REFUSED) return busy();
        if (message.error)
          return failure("invalid_request", "The core refused this request");
        const envelope = message.result?.structuredContent;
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
