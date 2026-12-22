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
