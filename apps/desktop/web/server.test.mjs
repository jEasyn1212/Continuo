// D1 · the local Web bridge for Continuo v2.
//
// Every run builds a temporary HOME with a fictional Claude Code configuration and a 0.7
// sentinel, and drives the real `continuo` CLI (build it first: cargo build -p continuo-cli).
// Asserted here: loopback only, a one-time launch token, exact Host and Origin, no CORS,
// read-only defaults, and that a browser can never approve a change.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  mkdtemp,
  writeFile,
  readFile,
  realpath,
  mkdir,
  symlink,
  rm,
  stat,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import http from "node:http";
import { fileURLToPath } from "node:url";
import { connectCore } from "./mcp-client.mjs";
import { startWebServer } from "./server.mjs";

const binary = fileURLToPath(
  new URL("../../../target/debug/continuo", import.meta.url),
);

async function fixture(t, permissions = {}) {
  const dir = await realpath(
    await mkdtemp(path.join(tmpdir(), "continuo-web-")),
  );
  const home = path.join(dir, "home");
  await mkdir(path.join(home, ".claude"), { recursive: true });
  await writeFile(path.join(home, ".claude/CLAUDE.md"), "# Paper rules\n");
  const installed = path.join(
    home,
    ".local/lib/node_modules/@anthropic-ai/claude-code",
  );
  await mkdir(installed, { recursive: true });
  await writeFile(
    path.join(installed, "package.json"),
    '{"name":"@anthropic-ai/claude-code","version":"2.1.143"}',
  );
  await mkdir(path.join(home, ".continuo"));
  await writeFile(path.join(home, ".continuo/sentinel.txt"), "0.7 data\n");
  const assets = path.join(dir, "assets");
  await mkdir(assets);
  await writeFile(
    path.join(assets, "index.html"),
    "<!doctype html><title>Continuo</title>",
  );
  await writeFile(path.join(dir, "outside.js"), "PRIVATE TEST FILE");
  await symlink(path.join(dir, "outside.js"), path.join(assets, "outside.js"));
  const server = await startWebServer({
    binary,
    assets,
    port: 0,
    env: {
      HOME: home,
      PATH: process.env.PATH,
      GIT_ASKPASS: "/usr/bin/true",
      GIT_TERMINAL_PROMPT: "0",
      GIT_CONFIG_NOSYSTEM: "1",
    },
    ...permissions,
  });
  t.after(async () => {
    await server.close();
    await rm(dir, { recursive: true, force: true });
  });
  const launch = new URL(server.launchUrl).hash.replace("#launch=", "");
  const base = { "X-Continuo-Client": "web-v1", Origin: server.url };
  const session = (token) =>
    fetch(`${server.url}/api/session`, {
      method: "POST",
      headers: { ...base, "Content-Type": "application/json" },
      body: JSON.stringify({ launch: token }),
    });
  const open = async () => {
    const response = await session(launch);
    assert.equal(response.status, 200);
    const { data } = await response.json();
    return { ...base, Authorization: `Bearer ${data.token}` };
  };
  const call = async (headers, method, params = {}) => {
    const response = await fetch(`${server.url}/api/call`, {
      method: "POST",
      headers: { ...headers, "Content-Type": "application/json" },
      body: JSON.stringify({ method, params }),
    });
    return { status: response.status, body: await response.json() };
  };
  return { server, home, launch, session, open, call };
}

/** A raw request, so Host and Origin can be anything. */
function raw(url, { method = "GET", headers = {}, body } = {}) {
  const target = new URL(url);
  return new Promise((resolve, reject) => {
    const request = http.request(
      {
        host: target.hostname,
        port: target.port,
        path: target.pathname,
        method,
        headers,
      },
      (response) => {
        let text = "";
        response.setEncoding("utf8");
        response.on("data", (chunk) => (text += chunk));
        response.on("end", () =>
          resolve({
            status: response.statusCode,
            headers: response.headers,
            text,
          }),
        );
      },
    );
    request.on("error", reject);
    request.end(body);
  });
}

test("listens on loopback only and serves the interface without CORS", async (t) => {
  const { server } = await fixture(t);
  const url = new URL(server.url);
  assert.equal(url.hostname, "127.0.0.1");
  assert.match(server.launchUrl, /#launch=[0-9a-f]{64}$/);
  const index = await fetch(server.url);
  assert.equal(index.status, 200);
  assert.equal(index.headers.get("access-control-allow-origin"), null);
  assert.match(
    index.headers.get("content-security-policy"),
    /default-src 'self'/,
  );
  // A symlink out of the assets directory is never served.
  assert.equal((await fetch(`${server.url}/outside.js`)).status, 404);
  for (const headers of [
    { Host: "localhost:1" },
    { Host: url.host, Origin: "http://evil.example" },
    { Host: `evil.example:${url.port}` },
  ]) {
    const denied = await raw(server.url, { headers });
    assert.equal(denied.status, 403, JSON.stringify(headers));
    assert.equal(denied.headers["access-control-allow-origin"], undefined);
  }
  const preflight = await raw(`${server.url}/api/call`, {
    method: "OPTIONS",
    headers: {
      Host: url.host,
      Origin: server.url,
      "Access-Control-Request-Method": "POST",
    },
  });
  assert.equal(preflight.status, 405);
  assert.equal(preflight.headers["access-control-allow-origin"], undefined);
  assert.equal(preflight.headers["access-control-allow-methods"], undefined);
});

test("the launch token is exchanged exactly once and every call needs the session", async (t) => {
  const { server, launch, session, open, call } = await fixture(t);
  const wrong = await session("0".repeat(64));
  assert.equal(wrong.status, 403);
  const noClient = await fetch(`${server.url}/api/session`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ launch }),
  });
  assert.equal(noClient.status, 403);
  // Nothing works before the exchange, including the old bootstrap route.
  const bootstrap = await fetch(`${server.url}/api/bootstrap`, {
    headers: { "X-Continuo-Client": "web-v1" },
  });
  assert.equal(bootstrap.status, 401);
  const headers = await open();
  const again = await session(launch);
  assert.equal(again.status, 403);
  assert.equal((await again.json()).error.code, "launch_refused");
  const anonymous = await call(
    { "X-Continuo-Client": "web-v1", Origin: server.url },
    "system.version",
  );
  assert.equal(anonymous.status, 401);
  const forged = await call(
    { ...headers, Authorization: `Bearer ${"f".repeat(64)}` },
    "system.version",
  );
  assert.equal(forged.status, 401);
  const info = await fetch(`${server.url}/api/info`, { headers });
  const data = (await info.json()).data;
  assert.equal(data.mode, "web");
  assert.deepEqual(data.permissions, {
    writes: false,
    network: false,
    admin: false,
    sync: false,
  });
  const version = await call(headers, "system.version");
  assert.equal(version.status, 200);
  assert.equal(version.body.api_version, "2");
  assert.equal(version.body.ok, true);
  // Review B M3 recheck F6: the Web server runs an ordinary build, never one whose macOS
  // device-owner verification is the test double (build it with cargo build, not cargo test).
  assert.ok(["macos", "unavailable"].includes(version.body.data.owner_auth));
  // The SSH connection route is gone.
  const connection = await fetch(`${server.url}/api/connection`, {
    method: "POST",
    headers: { ...headers, "Content-Type": "application/json" },
    body: JSON.stringify({ action: "status", params: {} }),
  });
  assert.equal(connection.status, 405);
});

test("Web is read-only by default and can never approve a change", async (t) => {
  const { home, open, call } = await fixture(t);
  const headers = await open();
  const apply = await call(headers, "local.apply");
  assert.equal(apply.body.error.code, "permission_denied");
  const bad = await call(headers, "../../etc");
  assert.equal(bad.status, 400);
  await assert.rejects(stat(path.join(home, ".config")));
  assert.equal(
    await readFile(path.join(home, ".continuo/sentinel.txt"), "utf8"),
    "0.7 data\n",
  );
});

test("with every capability allowed, confirmation still stays on this machine", async (t) => {
  const { home, open, call } = await fixture(t, {
    writes: true,
    network: true,
    admin: true,
  });
  const headers = await open();
  for (const [method, params] of [
    ["secret.grant", { id: "paper", target: "claude-code" }],
    [
      "local.reclaim",
      { target: "claude-code", path: "~/.claude/CLAUDE.md", action: "reclaim" },
    ],
    ["recovery.create", {}],
  ]) {
    const result = await call(headers, method, params);
    assert.equal(result.body.ok, false, method);
    assert.equal(result.body.error.code, "needs_local_confirmation", method);
  }
  const smuggled = await call(headers, "local.apply", {
    plan: "0".repeat(64),
    approved: true,
  });
  assert.equal(smuggled.body.error.code, "invalid_params");
  const extra = await fetch(new URL("/api/call", headers.Origin), {
    method: "POST",
    headers: { ...headers, "Content-Type": "application/json" },
    body: JSON.stringify({
      method: "system.version",
      params: {},
      confirmation: "yes",
    }),
  });
  assert.equal(extra.status, 400);
  // A plain library change runs: init has no effect that needs confirmation without a remote.
  const init = await call(headers, "repo.init", {
    repo: "~/library",
    device: "paper-desk",
  });
  assert.equal(init.body.ok, true, JSON.stringify(init.body));
  assert.equal(
    await readFile(path.join(home, ".continuo/sentinel.txt"), "utf8"),
    "0.7 data\n",
  );
});

test("oversized and malformed input is refused before the core sees it", async (t) => {
  const { server, open } = await fixture(t);
  const headers = await open();
  const big = await raw(`${server.url}/api/call`, {
    method: "POST",
    headers: {
      ...headers,
      Host: new URL(server.url).host,
      "Content-Type": "application/json",
      "Content-Length": String(1024 * 1024 + 1),
    },
    body: "x".repeat(1024 * 1024 + 1),
  });
  assert.equal(big.status, 413);
  const text = await fetch(`${server.url}/api/call`, {
    method: "POST",
    headers: { ...headers, "Content-Type": "text/plain" },
    body: "{}",
  });
  assert.equal(text.status, 415);
  const broken = await fetch(`${server.url}/api/call`, {
    method: "POST",
    headers: { ...headers, "Content-Type": "application/json" },
    body: "{not json",
  });
  assert.equal(broken.status, 400);
});

/**
 * Stands in for the core where a test decides how long a call runs. Same rules as mcp.rs:
 * LIMIT calls at once, one more is refused, a cancelled call is never answered and keeps its
 * place until it ends. `ms` is how long a call runs, cancelled or not; `exit` ends the core.
 */
const CORE = `#!/usr/bin/env node
const fs = require("node:fs"), limit = Number(process.env.LIMIT ?? 8);
const log = (line) => fs.appendFileSync(process.env.HOME + "/core.log", line + "\\n");
const flights = new Map();
const send = (m) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\\n");
require("node:readline").createInterface({ input: process.stdin }).on("line", (line) => {
  const { id, method, params } = JSON.parse(line);
  if (method === "notifications/cancelled") {
    log("cancel " + params.requestId);
    const flight = flights.get(params.requestId);
    if (flight) flight.cancelled = true;
  } else if (method === "tools/list")
    send({ id, result: { tools: ["continuo_system_version", "continuo_library_list"].map((name) => ({ name })) } });
  else if (method === "tools/call") {
    const { ms = 0, exit, tag } = params.arguments;
    if (exit) process.exit(0);
    if (flights.size >= limit) {
      log("refused");
      return send({ id, error: { code: -32000, message: "Too many calls in flight" } });
    }
    if (flights.has(id))
      return send({ id, error: { code: -32600, message: "Request id is already in flight" } });
    const flight = { cancelled: false };
    flights.set(id, flight);
    if (tag) log("start " + tag);
    setTimeout(() => {
      flights.delete(id);
      if (tag) log("end " + tag);
      if (flight.cancelled) return;
      const data = { api_version: "2", ok: true, data: { tag } };
      send({ id, result: { structuredContent: data } });
    }, ms);
  } else if (id) send({ id, result: { serverInfo: {} } });
});
`;
async function standIn(t, limit = 8) {
  const home = await mkdtemp(path.join(tmpdir(), "continuo-core-"));
  const binary = path.join(home, "core.cjs");
  await writeFile(binary, CORE, { mode: 0o755 });
  const env = { HOME: home, PATH: process.env.PATH, LIMIT: String(limit) };
  const core = await connectCore({ binary, env });
  t.after(async () => {
    await core.close();
    await rm(home, { recursive: true, force: true });
  });
  const log = () => readFile(path.join(home, "core.log"), "utf8");
  const call = (tag, ms, signal) =>
    core.call("library.list", { tag, ms }, signal);
  return { core, call, log, binary, env };
}
const until = async (check) => {
  for (let i = 0; i < 200; i++) {
    if (await check().catch(() => false)) return;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.fail("did not happen");
};
const code = (envelope) => (envelope.ok ? "ok" : envelope.error.code);

test("twenty calls at once all succeed, though the core runs eight", async (t) => {
  const { open, call } = await fixture(t, { admin: true });
  const headers = await open();
  const answers = await Promise.all(
    Array.from({ length: 20 }, () => call(headers, "local.scan")),
  );
  for (const { status, body } of answers) {
    assert.equal(status, 200);
    assert.equal(code(body), "ok");
  }
  // The same with calls that certainly overlap: none was ever refused, and order is kept.
  const slow = await standIn(t);
  const tags = Array.from({ length: 20 }, (_, i) => `c${i}`);
  const slowly = await Promise.all(tags.map((tag) => slow.call(tag, 60)));
  assert.deepEqual(
    slowly.map((envelope) => envelope.data?.tag),
    tags,
  );
  const lines = (await slow.log()).trim().split("\n");
  assert.ok(!lines.includes("refused"));
  assert.deepEqual(
    lines.filter((l) => l.startsWith("start")),
    tags.map((tag) => `start ${tag}`),
  );
});

test("a waiting call that is cancelled never reaches the core", async (t) => {
  const { call, log } = await standIn(t);
  const first = Array.from({ length: 8 }, (_, i) => call(`c${i}`, 200));
  const gone = new AbortController();
  const waiting = call("gone", 0, gone.signal);
  const last = call("last", 0);
  gone.abort();
  assert.equal(await waiting, undefined);
  assert.equal(code(await last), "ok");
  await Promise.all(first);
  const lines = await log();
  assert.ok(!lines.includes("gone"));
  assert.ok(!lines.includes("cancel"));
});

test("a cancelled call keeps its slot until the core has ended it", async (t) => {
  const { call, log } = await standIn(t);
  const gone = new AbortController();
  const cancelled = Array.from({ length: 8 }, (_, i) =>
    call(`c${i}`, 500, gone.signal),
  );
  await until(async () => (await log()).includes("start c7"));
  gone.abort();
  assert.deepEqual(await Promise.all(cancelled), Array(8).fill(undefined));
  assert.equal(code(await call("after", 0)), "ok");
  const lines = (await log()).trim().split("\n");
  assert.ok(
    lines.indexOf("start after") > lines.findIndex((l) => l.startsWith("end")),
  );
  // Every slot comes back: eight calls run at once again.
  const again = Array.from({ length: 8 }, (_, i) => call(`again${i}`, 300));
  for (const envelope of await Promise.all(again))
    assert.equal(code(envelope), "ok");

  // The real core gives its slots back the same way.
  const { env } = await standIn(t);
  const real = await connectCore({ binary, env, admin: true });
  t.after(() => real.close());
  const scan = (signal) => real.call("local.scan", {}, signal);
  const left = new AbortController();
  const scans = Array.from({ length: 12 }, () => scan(left.signal));
  left.abort();
  assert.deepEqual(await Promise.all(scans), Array(12).fill(undefined));
  for (const envelope of await Promise.all(
    Array.from({ length: 12 }, () => scan()),
  ))
    assert.equal(code(envelope), "ok");
});

test("a refusal and a full queue answer busy, and the core stays in use", async (t) => {
  const small = await standIn(t, 4);
  const mixed = await Promise.all(
    Array.from({ length: 8 }, (_, i) => small.call(`c${i}`, 200)),
  );
  assert.deepEqual(mixed.map(code), [
    ...Array(4).fill("ok"),
    ...Array(4).fill("busy"),
  ]);
  assert.equal(code(await small.call("later", 0)), "ok");

  const { call } = await standIn(t);
  const all = Array.from({ length: 8 + 64 }, (_, i) => call(`c${i}`, 20));
  assert.equal(code(await call("too many", 0)), "busy");
  for (const envelope of await Promise.all(all))
    assert.equal(code(envelope), "ok");
});

test("only a core that is gone is reported as stopped, waiting calls included", async (t) => {
  const other = await standIn(t);
  assert.ok(await other.core.health());
  const running = Array.from({ length: 7 }, (_, i) =>
    other.call(`c${i}`, 5000),
  );
  const exit = other.core.call("library.list", { exit: true });
  const waiting = other.call("waiting", 0);
  for (const { status } of await Promise.allSettled([
    ...running,
    exit,
    waiting,
  ]))
    assert.equal(status, "rejected");
  await assert.rejects(other.call("later", 0));

  const { open, call: web } = await fixture(t, { binary: other.binary });
  const headers = await open();
  const stopped = await web(headers, "library.list", { exit: true });
  assert.equal(stopped.status, 503);
  assert.equal(stopped.body.error.code, "web_unavailable");
});
