import { randomUUID } from "node:crypto";
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  mkdtemp,
  writeFile,
  readFile,
  lstat,
  readlink,
  realpath,
  mkdir,
  symlink,
  rm,
} from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import http from "node:http";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { startWebServer } from "./server.mjs";

const binary = fileURLToPath(
  new URL("../../../target/debug/continuo", import.meta.url),
);
async function fixture(t, permissions) {
  const dir = await realpath(
    await mkdtemp(path.join(tmpdir(), "continuo-web-")),
  );
  const assets = path.join(dir, "assets");
  await mkdir(assets);
  await writeFile(
    path.join(assets, "index.html"),
    "<!doctype html><title>Continuo</title>",
  );
  await writeFile(path.join(dir, "outside.js"), "PRIVATE TEST FILE");
  await symlink(path.join(dir, "outside.js"), path.join(assets, "outside.js"));
  const dataDir = path.join(dir, "vault");
  const server = await startWebServer({
    binary,
    assets,
    dataDir,
    port: 0,
    ...permissions,
  });
  t.after(async () => {
    await server.close();
    await rm(dir, { recursive: true, force: true });
  });
  const bootstrap = await fetch(`${server.url}/api/bootstrap`, {
    headers: { "X-Continuo-Client": "web-v1" },
  });
  const { data } = await bootstrap.json();
  const headers = {
    "Content-Type": "application/json",
    "X-Continuo-Client": "web-v1",
    Authorization: `Bearer ${data.token}`,
    Origin: server.url,
  };
  const call = async (method, params = {}, extraHeaders = {}) => {
    const response = await fetch(`${server.url}/api/call`, {
      method: "POST",
      headers: { ...headers, ...extraHeaders },
      body: JSON.stringify({ method, params }),
    });
    return { status: response.status, body: await response.json() };
  };
  return { ...server, data, dataDir, call, headers, dir };
}

test("Web uses real core records, CLI shares data, and optimistic writes remain enforced", async (t) => {
  const f = await fixture(t, { writes: true, admin: true });
  const html = await fetch(f.url);
  assert.match(await html.text(), /Continuo/);
  assert.match(
    html.headers.get("content-security-policy"),
    /frame-ancestors 'none'/,
  );
  assert.deepEqual(f.data.permissions, {
    writes: true,
    admin: true,
    sync: false,
    probes: false,
    processes: false,
  });
  const created = (
    await f.call("entity.create", {
      kind: "task",
      name: "Web actual record",
      data: {
        goal: "Verify real Web records",
        next_steps: ["Continue via CLI"],
      },
    })
  ).body;
  assert.equal(created.ok, true);
  const { id, heads } = created.data;
  const cli = spawnSync(
    binary,
    ["--data-dir", f.dataDir, "call", "entity.get", "--input", "-"],
    { input: JSON.stringify({ id }), encoding: "utf8" },
  );
  assert.equal(cli.status, 0);
  assert.equal(JSON.parse(cli.stdout).data.heads[0].name, "Web actual record");
  const next = (
    await f.call("entity.update", {
      id,
      expected_revision: heads[0].revision,
      name: "Updated in Web",
    })
  ).body;
  assert.equal(next.ok, true);
  assert.equal(
    (
      await f.call("entity.update", {
        id,
        expected_revision: heads[0].revision,
        name: "Stale",
      })
    ).body.error.code,
    "revision_conflict",
  );
  assert.equal((await f.call("sync.run")).body.error.code, "permission_denied");
  assert.deepEqual(
    (await f.call("agent.list")).body.data.adapters.map((a) => a.id),
    ["claude-code", "codex", "hermes"],
  );
  assert.equal(
    (await f.call("session.handoff", { task_id: id, target_agent: "codex" }))
      .body.data.internal_state_transferred,
    false,
  );
  const catalog = (await f.call("system.describe")).body.data.operations;
  assert.ok(catalog.some((op) => op.method === "entity.delete"));
  assert.ok(!catalog.some((op) => op.method === "sync.run"));
  assert.equal(
    (
      await f.call("entity.delete", {
        id,
        expected_revision: next.data.heads[0].revision,
      })
    ).body.ok,
    true,
  );
  assert.equal((await f.call("entity.list")).body.data.entities.length, 0);
});

test("Web denies unauthorized origins, Host rebinding, token omission, unsafe files and privilege escalation", async (t) => {
  const f = await fixture(t, {});
  assert.equal(
    f.data.tools.some((tool) => tool.name === "continuo_entity_create"),
    false,
  );
  assert.equal(
    (await f.call("entity.create", { kind: "task", name: "Denied", data: {} }))
      .body.error.code,
    "permission_denied",
  );
  assert.equal(
    (await f.call("system.status", {}, { Authorization: "Bearer wrong" }))
      .status,
    401,
  );
  assert.equal(
    (await f.call("system.status", {}, { Origin: "https://untrusted.example" }))
      .status,
    403,
  );
  assert.equal((await fetch(`${f.url}/api/bootstrap`)).status, 403);
  assert.equal(
    (
      await fetch(`${f.url}/api/bootstrap`, {
        headers: { "X-Continuo-Client": "web-v1", Origin: "null" },
      })
    ).status,
    403,
  );
  assert.equal((await fetch(`${f.url}/outside.js`)).status, 404);
  assert.equal((await fetch(`${f.url}/%2e%2e%2foutside.js`)).status, 404);
  const badHost = await new Promise((resolve, reject) => {
    const req = http.get(
      f.url,
      { headers: { Host: "attacker.example" } },
      (response) => {
        response.resume();
        resolve(response.statusCode);
      },
    );
    req.on("error", reject);
  });
  assert.equal(badHost, 403);
  const invalid = await fetch(`${f.url}/api/call`, {
    method: "POST",
    headers: f.headers,
    body: "{bad",
  });
  assert.equal(invalid.status, 400);
  const oversized = await fetch(`${f.url}/api/call`, {
    method: "POST",
    headers: f.headers,
    body: "x".repeat(1024 * 1024 + 1),
  });
  assert.equal(oversized.status, 413);
  assert.equal(
    (await f.call("system.status", { allow_writes: true })).body.error.code,
    "invalid_params",
  );
  assert.equal((await f.call("system.status")).body.ok, true);
  assert.equal((await f.call("entity.list")).body.data.entities.length, 0);
});

test("production HTML and its compiled assets are served independently of Tauri", async (t) => {
  const dir = await mkdtemp(path.join(tmpdir(), "continuo-web-production-"));
  const server = await startWebServer({
    binary,
    dataDir: path.join(dir, "vault"),
    port: 0,
  });
  t.after(async () => {
    await server.close();
    await rm(dir, { recursive: true, force: true });
  });
  const page = await fetch(server.url);
  const html = await page.text();
  assert.equal(page.status, 200);
  assert.match(html, /<title>Continuo<\/title>/);
  assert.match(html, /正在打开工作空间/);
  assert.match(html, /href="http:\/\/127\.0\.0\.1:1421"/);
  const urls = [...html.matchAll(/(?:src|href)="([^"]*assets[^" ]*)"/g)].map(
    (match) => new URL(match[1], server.url),
  );
  assert.ok(urls.length >= 2);
  for (const url of urls) {
    const asset = await fetch(url);
    assert.equal(asset.status, 200);
    assert.match(asset.headers.get("content-type"), /javascript|css/);
  }
  const bootstrap = await fetch(`${server.url}/api/bootstrap`, {
    headers: { "X-Continuo-Client": "web-v1" },
  });
  assert.equal((await bootstrap.json()).data.server.version, "0.7.0");
});

test("Identity operations cross Web/MCP/CLI with local selection, real bindings and fail-closed preparation", async (t) => {
  const f = await fixture(t, { writes: true });
  let cap = (
    await f.call("entity.create", {
      kind: "capability",
      name: "Source rules",
      data: { body: "Check primary sources" },
    })
  ).body.data;
  const capInspect = (await f.call("capability.inspect", { id: cap.id })).body
    .data;
  cap = (
    await f.call("capability.review", {
      id: cap.id,
      expected_revision: cap.heads[0].revision,
      expected_digest: capInspect.digest,
    })
  ).body.data;
  const profile = (
    await f.call("entity.create", {
      kind: "identity",
      name: "Research",
      data: {
        instructions: "Check evidence",
        capability_ids: [cap.id],
        preferred_agent: "codex",
      },
    })
  ).body.data;
  const inspect = (await f.call("identity.inspect", { id: profile.id })).body;
  assert.equal(inspect.data.ready, true);
  const current = (await f.call("identity.current")).body.data;
  const selected = (
    await f.call("identity.activate", {
      id: profile.id,
      expected_revision: profile.heads[0].revision,
      expected_selection_revision: current.selection.revision,
    })
  ).body;
  assert.equal(selected.ok, true);
  const cli = spawnSync(
    binary,
    ["--data-dir", f.dataDir, "call", "identity.current"],
    { encoding: "utf8" },
  );
  assert.equal(cli.status, 0, cli.stderr);
  assert.equal(
    JSON.parse(cli.stdout).data.context.identity.entity_id,
    profile.id,
  );
  const plan = (await f.call("agent.prepare", { agent: "codex", cwd: "/tmp" }))
    .body;
  assert.equal(plan.data.identity_context.identity.name, "Research");
  assert.equal(plan.data.executed, false);
  const stale = (
    await f.call("identity.clear", { expected_selection_revision: "none" })
  ).body;
  assert.equal(stale.error.code, "selection_conflict");
  await f.call("entity.delete", {
    id: cap.id,
    expected_revision: cap.heads[0].revision,
  });
  const broken = (
    await f.call("agent.prepare", { agent: "codex", cwd: "/tmp" })
  ).body;
  assert.equal(broken.error.code, "identity_bindings_unavailable");
  assert.equal(
    (await f.call("identity.current")).body.data.state,
    "unavailable",
  );
  const neutral = (
    await f.call("agent.prepare", {
      agent: "codex",
      cwd: "/tmp",
      use_current_identity: false,
    })
  ).body;
  assert.equal(neutral.data.identity_context, null);
});

test("Task workflow persists progress, decisions and artifacts through MCP; handoff and plans bind revisions", async (t) => {
  const f = await fixture(t, { writes: true });
  let task = (
    await f.call("entity.create", {
      kind: "task",
      name: "Release review",
      data: { goal: "Inspect a release", next_steps: ["Check source"] },
    })
  ).body.data;
  for (const [method, extra] of [
    ["task.transition", { status: "active", reason: "Begin review" }],
    [
      "task.progress",
      { summary: "Read changes", checks: ["Typecheck passed"] },
    ],
    [
      "task.decision",
      {
        summary: "Keep immutable history",
        reason: "Concurrent changes remain reviewable",
      },
    ],
    [
      "task.artifact",
      {
        title: "Review",
        reference: "project:docs/review.md",
        verification: "Review recorded",
      },
    ],
  ]) {
    const result = (
      await f.call(method, {
        id: task.id,
        expected_revision: task.heads[0].revision,
        ...extra,
      })
    ).body;
    assert.equal(result.ok, true, JSON.stringify(result));
    task = result.data;
  }
  const packet = (
    await f.call("task.handoff", {
      task_id: task.id,
      target_agent: "codex",
      expected_revision: task.heads[0].revision,
    })
  ).body;
  assert.equal(packet.ok, true);
  assert.equal(packet.data.internal_state_transferred, false);
  assert.equal(
    packet.data.context.snapshot.profile.artifacts[0].reference,
    "project:docs/review.md",
  );
  const cli = spawnSync(
    binary,
    ["--data-dir", f.dataDir, "call", "task.inspect", "--input", "-"],
    { encoding: "utf8", input: JSON.stringify({ id: task.id }) },
  );
  assert.equal(cli.status, 0);
  assert.equal(
    JSON.parse(cli.stdout).data.profile.decision_log[0].summary,
    "Keep immutable history",
  );
  const stale = task.heads[0].revision;
  task = (
    await f.call("task.progress", {
      id: task.id,
      expected_revision: stale,
      summary: "Another entrance updated",
    })
  ).body.data;
  assert.equal(
    (
      await f.call("agent.prepare", {
        agent: "codex",
        cwd: "/tmp",
        task_id: task.id,
        expected_task_revision: stale,
      })
    ).body.error.code,
    "revision_conflict",
  );
  const plan = (
    await f.call("agent.prepare", {
      agent: "codex",
      cwd: "/tmp",
      task_id: task.id,
      expected_task_revision: task.heads[0].revision,
    })
  ).body;
  assert.equal(plan.ok, true);
  assert.equal(plan.data.task_context.task_revision, task.heads[0].revision);
  assert.equal(plan.data.executed, false);
  const done = (
    await f.call("task.transition", {
      id: task.id,
      expected_revision: task.heads[0].revision,
      status: "done",
      reason: "All checks reviewed",
    })
  ).body;
  assert.equal(done.ok, true);
  assert.equal(
    (await f.call("task.handoff", { task_id: task.id, target_agent: "codex" }))
      .body.error.code,
    "task_not_ready",
  );
});

test("Capability text import and review travel through Web/MCP; CLI reads provenance and plans block changed content", async (t) => {
  const f = await fixture(t, { writes: true });
  let cap = (
    await f.call("capability.import_text", {
      name: "Evidence skill",
      body: "Use primary sources",
      capability_type: "skill",
      source_ref: "project:skills/evidence/SKILL.md",
      source_license: "MIT",
    })
  ).body.data;
  assert.equal(
    (
      await f.call("agent.prepare", {
        agent: "codex",
        cwd: "/tmp",
        use_current_identity: false,
        capability_ids: [cap.id],
      })
    ).body.error.code,
    "capability_not_ready",
  );
  const inspection = (
    await f.call("capability.inspect", { id: cap.id, target_agent: "codex" })
  ).body.data;
  cap = (
    await f.call("capability.review", {
      id: cap.id,
      expected_revision: cap.heads[0].revision,
      expected_digest: inspection.digest,
    })
  ).body.data;
  const plan = (
    await f.call("agent.prepare", {
      agent: "codex",
      cwd: "/tmp",
      use_current_identity: false,
      capability_ids: [cap.id],
    })
  ).body.data;
  assert.equal(
    plan.capability_context.applications[0].revision,
    cap.heads[0].revision,
  );
  assert.equal(plan.capability_context.permissions_granted, false);
  const cli = spawnSync(
    binary,
    ["--data-dir", f.dataDir, "call", "capability.inspect", "--input", "-"],
    { input: JSON.stringify({ id: cap.id }), encoding: "utf8" },
  );
  assert.equal(cli.status, 0, cli.stderr);
  assert.equal(JSON.parse(cli.stdout).data.profile.source_license, "MIT");
  await f.call("entity.update", {
    id: cap.id,
    expected_revision: cap.heads[0].revision,
    data: { ...cap.heads[0].data, body: "Updated content" },
  });
  assert.equal(
    (
      await f.call("agent.prepare", {
        agent: "codex",
        cwd: "/tmp",
        use_current_identity: false,
        capability_ids: [cap.id],
      })
    ).body.error.code,
    "capability_not_ready",
  );
});

test("MCP definitions, local mapping, registration and bounded checks have separate authorization; cancellation stays responsive", async (t) => {
  const f = await fixture(t, { writes: true, admin: true, probes: true });
  const serverFile = path.join(
    path.dirname(f.dataDir),
    "isolated-hanging-mcp.mjs",
  );
  await writeFile(serverFile, "process.stdin.resume();\n");
  const e = (
    await f.call("entity.create", {
      kind: "mcp",
      name: "Isolated fixture",
      data: { server_key: "fixture-server" },
    })
  ).body.data;
  const m = (
    await f.call("mcp.map", {
      id: e.id,
      expected_revision: e.heads[0].revision,
      expected_mapping_revision: "none",
      mapping: { executable: process.execPath, args: [serverFile] },
    })
  ).body.data.mapping;
  const prepared = (
    await f.call("mcp.prepare", { id: e.id, target_agent: "codex" })
  ).body.data;
  assert.equal(prepared.config_written, false);
  const probeId = randomUUID();
  const checking = f.call("mcp.probe", {
    id: e.id,
    expected_revision: e.heads[0].revision,
    expected_mapping_revision: m.revision,
    probe_id: probeId,
    confirm_execution: true,
    timeout_ms: 2000,
  });
  let running;
  for (let i = 0; i < 50; i++) {
    running = (await f.call("mcp.inspect", { id: e.id, target_agent: "codex" }))
      .body.data;
    if (running.connection.state === "running") break;
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  assert.equal(running.connection.state, "running");
  assert.equal(
    (await f.call("mcp.cancel", { id: e.id, probe_id: probeId })).body.ok,
    true,
  );
  const result = (await checking).body.data;
  assert.equal(result.state, "cancelled");
  assert.equal(result.tools_called, false);
  const normal = await fixture(t, { writes: true, admin: true });
  assert.equal(
    normal.data.tools.some((tool) => tool.name === "continuo_mcp_probe"),
    false,
  );
  assert.equal((await normal.call("mcp.probe", {})).body.ok, false);
});

test("Session references and local environments share core across Web/MCP/CLI; native resume and context handoff stay distinct", async (t) => {
  const f = await fixture(t, { writes: true, admin: true });
  const task = (
    await f.call("entity.create", {
      kind: "task",
      name: "Session task",
      data: { goal: "Continue review", next_steps: ["Check evidence"] },
    })
  ).body.data;
  const e = (
    await f.call("session.register", {
      name: "Recorded native session",
      data: {
        agent: "codex",
        native_session_id: "fixture-session-id",
        task_id: task.id,
        summary: "User provided progress",
      },
    })
  ).body.data;
  const before = (await f.call("session.inspect", { id: e.id })).body.data;
  assert.equal(before.resume.ready, false);
  assert.equal(before.continuation.ready, true);
  assert.equal(before.history_read, false);
  const mapped = (
    await f.call("session.map", {
      id: e.id,
      expected_revision: e.heads[0].revision,
      expected_mapping_revision: "none",
      mapping: {
        executable: binary,
        cwd: f.dataDir,
        state_present_confirmed: true,
        account_ref: "credential:fixture",
      },
    })
  ).body;
  assert.equal(mapped.ok, true);
  const resume = (
    await f.call("session.resume_plan", {
      id: e.id,
      expected_revision: e.heads[0].revision,
      expected_mapping_revision: mapped.data.mapping.revision,
    })
  ).body;
  assert.equal(resume.data.executed, false);
  assert.equal(resume.data.mode, "native_resume");
  assert.ok(resume.data.args.includes("resume"));
  const continued = (
    await f.call("session.continue_plan", {
      id: e.id,
      expected_revision: e.heads[0].revision,
      target_agent: "hermes",
      expected_task_revision: task.heads[0].revision,
      cwd: f.dataDir,
    })
  ).body;
  assert.equal(continued.ok, true);
  assert.equal(continued.data.mode, "context_handoff");
  assert.equal(continued.data.native_session_id_transferred, false);
  assert.ok(!JSON.stringify(continued.data).includes("fixture-session-id"));
  const cli = spawnSync(
    binary,
    ["--data-dir", f.dataDir, "call", "session.inspect", "--input", "-"],
    { input: JSON.stringify({ id: e.id }), encoding: "utf8" },
  );
  assert.equal(cli.status, 0);
  assert.equal(
    JSON.parse(cli.stdout).data.mapping.account_ref,
    "credential:fixture",
  );
  const cancelled = (
    await f.call("session.transition", {
      id: e.id,
      expected_revision: e.heads[0].revision,
      status: "cancelled",
      reason: "User cancels recorded work",
    })
  ).body;
  assert.equal(cancelled.ok, true);
  assert.equal(
    (await f.call("session.inspect", { id: e.id })).body.data.continuation
      .ready,
    false,
  );
  const stale = (
    await f.call("session.transition", {
      id: e.id,
      expected_revision: e.heads[0].revision,
      status: "paused",
      reason: "stale",
    })
  ).body;
  assert.equal(stale.error.code, "revision_conflict");
});

test("Web synchronization is cancellable through the live MCP bridge and preserves local records", async (t) => {
  const dir = await mkdtemp(path.join(tmpdir(), "continuo-web-sync-wrapper-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const actualGit = spawnSync("sh", ["-c", "command -v git"], {
    encoding: "utf8",
  }).stdout.trim();
  const quoted = (value) => "'" + value.replaceAll("'", "'\\''") + "'";
  await writeFile(
    path.join(dir, "git"),
    '#!/bin/sh\nfor arg in "$@"; do\nif [ "$arg" = ls-remote ]; then /bin/sleep 10; break; fi\ndone\nexec ' +
      quoted(actualGit) +
      ' "$@"\n',
    { mode: 0o700 },
  );
  const launcher = path.join(dir, "continuo");
  await writeFile(
    launcher,
    "#!/bin/sh\nPATH=" +
      quoted(dir + ":" + process.env.PATH) +
      "\nexport PATH\nexec " +
      quoted(binary) +
      ' "$@"\n',
    { mode: 0o700 },
  );
  const f = await fixture(t, {
    binary: launcher,
    writes: true,
    admin: true,
    sync: true,
  });
  const remote = path.join(f.dir, "storage.git"),
    key = path.join(f.dir, "key");
  assert.equal(
    spawnSync(actualGit, ["init", "--bare", "--quiet", remote]).status,
    0,
  );
  assert.equal(
    (await f.call("sync.key_generate", { path: key })).body.ok,
    true,
  );
  assert.equal(
    (
      await f.call("sync.configure", {
        remote,
        key_file: key,
        expected_config_revision: "none",
      })
    ).body.ok,
    true,
  );
  assert.equal(
    (
      await f.call("entity.create", {
        kind: "task",
        name: "Retain local",
        data: {},
      })
    ).body.ok,
    true,
  );
  const id = randomUUID(),
    pending = f.call("sync.run", { run_id: id, timeout_ms: 5000 });
  const deadline = Date.now() + 3000;
  while ((await f.call("sync.inspect")).body.data.job?.phase !== "contacting") {
    assert.ok(Date.now() < deadline);
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  assert.equal(
    (await f.call("sync.cancel", { run_id: id })).body.data.cancel_requested,
    true,
  );
  assert.equal((await pending).body.error.code, "sync_cancelled");
  assert.equal(
    (await f.call("sync.job", { run_id: id })).body.data.state,
    "cancelled",
  );
  assert.equal((await f.call("system.status")).body.data.event_count, 1);
  const timed = await f.call("sync.preview", { timeout_ms: 150 });
  assert.equal(timed.body.error.code, "sync_timeout");
  assert.equal(
    (await f.call("sync.inspect")).body.data.job.publication,
    "not_attempted",
  );
});

test("Generated configuration plans and rollback share service authorization across Web/MCP and CLI", async (t) => {
  const f = await fixture(t, { writes: true, admin: true });
  const executable = path.join(f.dir, "fixture-never-run");
  await writeFile(executable, "#!/bin/sh\nexit 3\n", { mode: 0o700 });
  const create = async (name) => {
    const e = (
      await f.call("entity.create", {
        kind: "mcp",
        name,
        data: { transport: "stdio", server_key: name },
      })
    ).body.data;
    assert.equal(
      (
        await f.call("mcp.map", {
          id: e.id,
          expected_revision: e.heads[0].revision,
          expected_mapping_revision: "none",
          mapping: { executable, args: ["literal $(keep)"] },
        })
      ).body.ok,
      true,
    );
    return e;
  };
  const a = await create("one"),
    b = await create("two");
  const apply = async (entity, expected) => {
    const p = (
      await f.call("deployment.plan", {
        target_agent: "codex",
        mcp_id: entity.id,
      })
    ).body.data;
    return (
      await f.call("deployment.apply", {
        target_agent: "codex",
        mcp_id: entity.id,
        expected_revision: expected,
        plan_digest: p.plan_digest,
        confirm_generated_home: true,
      })
    ).body;
  };
  const first = await apply(a, "none");
  assert.equal(first.ok, true);
  const second = await apply(b, first.data.active.revision);
  assert.equal(second.ok, true);
  const restored = (
    await f.call("deployment.rollback", {
      target_agent: "codex",
      expected_revision: second.data.active.revision,
      target_revision: first.data.active.revision,
    })
  ).body;
  assert.equal(restored.ok, true);
  assert.equal(restored.data.active.generation, first.data.active.generation);
  const launch = (
    await f.call("deployment.launch_plan", {
      target_agent: "codex",
      expected_revision: restored.data.active.revision,
      cwd: f.dir,
    })
  ).body.data;
  assert.equal(launch.executed, false);
  assert.equal(launch.inherit_env, false);
  assert.equal(launch.security_isolation, false);
  const cli = spawnSync(
    binary,
    ["--data-dir", f.dataDir, "call", "deployment.inspect", "--input", "-"],
    { input: JSON.stringify({ target_agent: "codex" }), encoding: "utf8" },
  );
  assert.equal(cli.status, 0);
  assert.equal(
    JSON.parse(cli.stdout).data.active.revision,
    restored.data.active.revision,
  );
  assert.equal(f.data.permissions.sync, false);
  assert.equal(f.data.permissions.probes, false);
  const limited = await fixture(t, { writes: true });
  assert.equal(
    (await limited.call("deployment.apply", {})).body.error.code,
    "permission_denied",
  );
  assert.equal(
    (await limited.call("system.describe")).body.data.operations.some(
      (op) => op.method === "deployment.apply",
    ),
    false,
  );
});

test("Web lifecycle remains off by default and authorized simulation survives bridge restart", async (t) => {
  const limited = await fixture(t, { writes: true, admin: true });
  assert.equal(limited.data.permissions.processes, false);
  assert.equal(
    (await limited.call("process.start", { confirm_simulation: true })).body
      .error.code,
    "permission_denied",
  );
  const f = await fixture(t, { writes: true, admin: true, processes: true });
  const entity = (
    await f.call("entity.create", {
      kind: "mcp",
      name: "owned",
      data: { transport: "stdio", server_key: "owned" },
    })
  ).body.data;
  assert.equal(
    (
      await f.call("mcp.map", {
        id: entity.id,
        expected_revision: entity.heads[0].revision,
        expected_mapping_revision: "none",
        mapping: { executable: binary, args: ["mcp"] },
      })
    ).body.ok,
    true,
  );
  const preview = (
    await f.call("deployment.plan", {
      target_agent: "codex",
      mcp_id: entity.id,
    })
  ).body.data;
  const deployment = (
    await f.call("deployment.apply", {
      target_agent: "codex",
      mcp_id: entity.id,
      expected_revision: "none",
      plan_digest: preview.plan_digest,
      confirm_generated_home: true,
    })
  ).body.data;
  const run_id = randomUUID();
  const input = {
    target_agent: "codex",
    expected_revision: deployment.expected_revision,
    run_id,
    confirm_simulation: true,
    duration_ms: 10000,
    timeout_ms: 15000,
    output_bytes: 131072,
  };
  assert.equal(
    (await f.call("process.start", { ...input, confirm_simulation: false }))
      .body.error.code,
    "process_confirmation_required",
  );
  assert.equal((await f.call("process.start", input)).body.ok, true);
  const until = async (read, predicate) => {
    const deadline = Date.now() + 7000;
    while (Date.now() < deadline) {
      const value = await read();
      if (predicate(value)) return value;
      await new Promise((r) => setTimeout(r, 30));
    }
    assert.fail("simulation did not reach expected state");
  };
  const running = await until(
    async () => (await f.call("process.inspect", { run_id })).body.data,
    (j) => j.stdout_bytes > 4096 && j.worker_pid,
  );
  assert.equal(running.stdout.length, 4096);
  assert.equal(running.stdout_truncated, true);
  assert.equal(running.real_agent_executed, false);
  await f.close();
  const restarted = await startWebServer({
    binary,
    assets: path.join(f.dir, "assets"),
    dataDir: f.dataDir,
    port: 0,
    writes: true,
    admin: true,
  });
  t.after(() => restarted.close());
  const boot = await (
    await fetch(`${restarted.url}/api/bootstrap`, {
      headers: { "X-Continuo-Client": "web-v1" },
    })
  ).json();
  const callAgain = async (method, params) =>
    await (
      await fetch(`${restarted.url}/api/call`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-Continuo-Client": "web-v1",
          Authorization: `Bearer ${boot.data.token}`,
        },
        body: JSON.stringify({ method, params }),
      })
    ).json();
  assert.equal(
    (await callAgain("process.inspect", { run_id })).data.owner_present,
    true,
  );
  assert.equal(boot.data.permissions.processes, false);
  assert.equal(
    (
      await callAgain("process.stop", {
        run_id,
        expected_control_revision: running.control_revision,
        confirm_stop: true,
      })
    ).ok,
    true,
  );
  const done = await until(
    async () => (await callAgain("process.inspect", { run_id })).data,
    (j) => j.termination_verified,
  );
  assert.equal(done.state, "stopped");
  assert.equal(done.portable, false);
});

test("Native identity/profile API projects on-demand references through Web and preserves stale native files", async (t) => {
  const f = await fixture(t, { writes: true, admin: true });
  const home = path.join(await realpath(f.dir), "hermes");
  await mkdir(path.join(home, "profiles", "mambo"), { recursive: true });
  await writeFile(
    path.join(home, "profiles", "mambo", "SOUL.md"),
    "Original native role",
  );
  // The data directory may traverse macOS /var; bind the service to its canonical fixture location.
  const p = (
    await f.call("entity.create", {
      kind: "prompt",
      name: "Resident",
      data: { body: "Verify evidence." },
    })
  ).body.data;
  const ref = (
    await f.call("entity.create", {
      kind: "reference",
      name: "Extra facts",
      data: { description: "Read for extra facts", body: "ON DEMAND BODY" },
    })
  ).body.data;
  const i = (
    await f.call("entity.create", {
      kind: "identity",
      name: "Role",
      data: { prompt_ids: [p.id], reference_ids: [ref.id] },
    })
  ).body.data;
  const target = (
    await f.call("target.map", {
      expected_revision: "none",
      target_agent: "hermes",
      config_root: home,
      profile: "mambo",
      label: "Personal",
    })
  ).body.data.target;
  const preview = (
    await f.call("configuration.preview", { id: i.id, target_id: target.id })
  ).body.data;
  assert.match(preview.resident_instructions, /Verify evidence/);
  assert.doesNotMatch(preview.resident_instructions, /ON DEMAND BODY/);
  const state = (
    await f.call("configuration.apply", {
      id: i.id,
      target_id: target.id,
      plan_digest: preview.plan_digest,
      confirm_apply: true,
    })
  ).body;
  assert.equal(state.ok, true);
  assert.equal(state.data.current_session_verified, false);
  assert.doesNotMatch(
    await readFile(path.join(home, "profiles", "mambo", "SOUL.md"), "utf8"),
    /ON DEMAND BODY/,
  );
  assert.equal(
    (await f.call("reference.read", { id: ref.id })).body.data.data.body,
    "ON DEMAND BODY",
  );
  await writeFile(
    path.join(home, "profiles", "mambo", "SOUL.md"),
    "External change",
  );
  const rollback = (
    await f.call("configuration.rollback", {
      target_id: target.id,
      expected_revision: state.data.revision,
    })
  ).body;
  assert.equal(rollback.error.code, "native_file_conflict");
  assert.equal(
    await readFile(path.join(home, "profiles", "mambo", "SOUL.md"), "utf8"),
    "External change",
  );
});

test("Virtual workspaces share Web/MCP operations and reject stale previews after local project bindings", async (t) => {
  const f = await fixture(t, { writes: true, admin: true });
  const projectId = randomUUID();
  const w = (
    await f.call("entity.create", {
      kind: "workspace",
      name: "Chat",
      data: {
        instructions: "Workspace context",
        projects: [
          { id: projectId, name: "Source", kind: "local", remote: null },
        ],
      },
    })
  ).body.data;
  const preview = (
    await f.call("workspace.preview", { id: w.id, target_agent: "codex" })
  ).body.data;
  const project = path.join(f.dir, "project-source");
  await mkdir(project);
  await writeFile(path.join(project, "main.js"), "PRIVATE SOURCE");
  assert.equal(
    (
      await f.call("workspace.map_project", {
        id: w.id,
        expected_revision: w.heads[0].revision,
        expected_mapping_revision: "none",
        project_id: projectId,
        path: project,
      })
    ).body.ok,
    true,
  );
  assert.equal(
    (
      await f.call("workspace.generate", {
        id: w.id,
        target_agent: "codex",
        plan_digest: preview.plan_digest,
      })
    ).body.error.code,
    "workspace_plan_changed",
  );
  const next = (
    await f.call("workspace.preview", { id: w.id, target_agent: "codex" })
  ).body.data;
  const generated = (
    await f.call("workspace.generate", {
      id: w.id,
      target_agent: "codex",
      plan_digest: next.plan_digest,
    })
  ).body;
  assert.equal(generated.ok, true);
  assert.match(
    await readFile(path.join(next.directory, "AGENTS.md"), "utf8"),
    /Workspace context/,
  );
  assert.match(
    await readFile(path.join(next.directory, "PROJECTS.md"), "utf8"),
    /project-source/,
  );
  await assert.rejects(readFile(path.join(next.directory, "main.js")));
  assert.equal(
    await readFile(path.join(project, "main.js"), "utf8"),
    "PRIVATE SOURCE",
  );
});

test("Project discovery and clone preview use the shared API while network permission remains required", async (t) => {
  const f = await fixture(t, { writes: true, admin: true });
  const projectId = randomUUID();
  const w = (
    await f.call("entity.create", {
      kind: "workspace",
      name: "Source setup",
      data: {
        projects: [
          {
            id: projectId,
            name: "App",
            kind: "git",
            remote: "https://example.invalid/team/app.git",
          },
        ],
      },
    })
  ).body.data;
  const source = path.join(f.dir, "app");
  await mkdir(path.join(source, ".git"), { recursive: true });
  await writeFile(
    path.join(source, ".git/config"),
    '[remote "origin"]\nurl = https://example.invalid/team/app.git\n',
  );
  const found = (
    await f.call("workspace.find_projects", {
      id: w.id,
      project_id: projectId,
      root: f.dir,
      max_depth: 1,
    })
  ).body;
  assert.equal(found.ok, true);
  assert.equal(found.data.candidates[0].path, source);
  const request = {
    id: w.id,
    project_id: projectId,
    parent: f.dir,
    directory_name: "new-source",
  };
  const preview = (await f.call("workspace.clone_preview", request)).body;
  assert.equal(preview.ok, true);
  assert.equal(
    (
      await f.call("workspace.clone_project", {
        ...request,
        plan_digest: preview.data.plan_digest,
        confirm_clone: true,
      })
    ).body.error.code,
    "permission_denied",
  );
  await assert.rejects(lstat(path.join(f.dir, "new-source")));
  assert.equal(
    (
      await f.call("workspace.map_project", {
        id: w.id,
        project_id: projectId,
        expected_revision: w.heads[0].revision,
        expected_mapping_revision: "none",
        path: source,
      })
    ).body.ok,
    true,
  );
  const p = (
    await f.call("workspace.preview", { id: w.id, target_agent: "codex" })
  ).body.data;
  assert.equal(
    (
      await f.call("workspace.generate", {
        id: w.id,
        target_agent: "codex",
        plan_digest: p.plan_digest,
      })
    ).body.ok,
    true,
  );
  const link = path.join(p.directory, p.links[0].path);
  assert.equal((await lstat(link)).isSymbolicLink(), true);
  assert.equal(await readlink(link), source);
});

test("Skill package APIs use the same isolated core, preserve whole files and enforce administrator/network policy", async (t) => {
  const f = await fixture(t, { writes: true, admin: true });
  const source = path.join(f.dir, "research");
  await mkdir(path.join(source, "references"), { recursive: true });
  const original =
    "---\nname: research\ndescription: Web Skill\n---\nRead references/guide.md\n";
  await writeFile(path.join(source, "SKILL.md"), original);
  await writeFile(path.join(source, "references/guide.md"), "Full resource");
  const preview = (await f.call("skill.preview_local", { path: source })).body;
  assert.equal(preview.ok, true);
  assert.equal(preview.data.candidates[0].package.files.length, 2);
  const created = (
    await f.call("skill.import", {
      ticket: preview.data.ticket,
      package_digest: preview.data.candidates[0].package.digest,
      confirm_import: true,
    })
  ).body;
  assert.equal(created.ok, true);
  const file = (
    await f.call("skill.read_file", {
      id: created.data.id,
      relative: "SKILL.md",
    })
  ).body;
  assert.equal(file.data.content, original);
  const denied = (
    await f.call("skill.preview_github", {
      url: "https://github.com/fixture/skills",
    })
  ).body;
  assert.equal(denied.error.code, "permission_denied");
  const inspection = (await f.call("skill.inspect", { id: created.data.id }))
    .body;
  assert.equal(
    await readFile(
      path.join(inspection.data.directory, "references/guide.md"),
      "utf8",
    ),
    "Full resource",
  );
});
