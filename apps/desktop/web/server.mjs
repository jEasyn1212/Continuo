import http from "node:http";
import { randomBytes, timingSafeEqual } from "node:crypto";
import { mkdir, readFile, realpath, stat } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { connectCore } from "./mcp-client.mjs";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const limit = 1024 * 1024;
const types = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/x-icon",
};
const API_VERSION = "2";
function failure(code, message) {
  return { api_version: API_VERSION, ok: false, error: { code, message } };
}
function json(response, status, value) {
  response.writeHead(status, {
    "Content-Type": "application/json; charset=utf-8",
  });
  response.end(JSON.stringify(value));
}
function matchesToken(value, expected) {
  if (typeof value !== "string") return false;
  const actual = Buffer.from(value);
  return actual.length === expected.length && timingSafeEqual(actual, expected);
}
async function body(request) {
  let size = 0;
  const chunks = [];
  for await (const chunk of request) {
    size += chunk.length;
    if (size > limit) throw new Error("input_too_large");
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

/**
 * Local Web for Continuo v2. Listens on 127.0.0.1 only and spawns `continuo mcp --client web`,
 * so every request is one `Service::call` from a Web caller that can never confirm.
 * - A one-time launch token (printed in the URL fragment, never sent in a log or a
 *   response) is exchanged once for a session token at POST /api/session.
 * - Every request must carry the exact Host, and a matching Origin when a browser sends one.
 * - No CORS: preflights and cross-origin requests are refused, and no Access-Control header is
 *   ever sent.
 */
export async function startWebServer(options = {}) {
  const assets = await realpath(
    options.assets ?? path.join(root, "apps/desktop/dist"),
  );
  await stat(path.join(assets, "index.html"));
  const core = await connectCore({
    binary: options.binary ?? path.join(root, "target/debug/continuo"),
    ...options,
  });
  const launch = randomBytes(32).toString("hex");
  const launchBytes = Buffer.from(launch);
  let launched = false;
  let expectedToken = null;
  let authority;
  const permissions = {
    writes: !!options.writes,
    network: !!options.network,
    admin: !!options.admin,
    sync: !!options.network,
  };
  const server = http.createServer(async (request, response) => {
    response.setHeader("Cache-Control", "no-store");
    response.setHeader("X-Content-Type-Options", "nosniff");
    response.setHeader("Referrer-Policy", "no-referrer");
    response.setHeader(
      "Content-Security-Policy",
      "default-src 'self'; connect-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'",
    );
    try {
      // Reject DNS rebinding and cross-origin browser access. No CORS permissions.
      if (
        request.headers.host !== authority ||
        (request.headers.origin &&
          request.headers.origin !== `http://${authority}`)
      ) {
        request.resume();
        return json(
          response,
          403,
          failure("origin_denied", "Use the local URL printed by Continuo"),
        );
      }
      if (request.method === "OPTIONS") {
        request.resume();
        return json(
          response,
          405,
          failure("invalid_request", "Cross-origin requests are not allowed"),
        );
      }
      const url = new URL(request.url, `http://${authority}`);
      if (url.pathname.startsWith("/api/")) {
        if (request.headers["x-continuo-client"] !== "web-v1") {
          request.resume();
          return json(
            response,
            403,
            failure("client_required", "Open the local Continuo Web interface"),
          );
        }
        if (url.pathname === "/api/session" && request.method === "POST") {
          const input = await jsonInput(request, response);
          if (input === undefined) return;
          if (
            launched ||
            !input ||
            Object.keys(input).some((k) => k !== "launch") ||
            !matchesToken(input.launch, launchBytes)
          )
            return json(
              response,
              403,
              failure(
                "launch_refused",
                "This launch link was already used or is not valid. Restart Continuo Web for a new one.",
              ),
            );
          launched = true;
          const token = randomBytes(32).toString("hex");
          expectedToken = Buffer.from(`Bearer ${token}`);
          return json(response, 200, {
            api_version: API_VERSION,
            ok: true,
            data: { token },
          });
        }
        if (
          !expectedToken ||
          !matchesToken(request.headers.authorization, expectedToken)
        ) {
          request.resume();
          return json(
            response,
            401,
            failure("web_unauthorized", "Reconnect to the local Web service"),
          );
        }
        if (url.pathname === "/api/info" && request.method === "GET") {
          await core.health();
          return json(response, 200, {
            api_version: API_VERSION,
            ok: true,
            data: {
              mode: "web",
              server: core.info.serverInfo,
              tools: core.tools,
              permissions,
            },
          });
        }
        if (url.pathname !== "/api/call" || request.method !== "POST") {
          request.resume();
          return json(
            response,
            405,
            failure("invalid_request", "Use POST /api/call"),
          );
        }
        const input = await jsonInput(request, response);
        if (input === undefined) return;
        if (
          !input ||
          typeof input.method !== "string" ||
          !/^[a-z0-9]+\.[a-z0-9_]+$/.test(input.method) ||
          !input.params ||
          typeof input.params !== "object" ||
          Array.isArray(input.params) ||
          Object.keys(input).some((key) => !["method", "params"].includes(key))
        )
          return json(
            response,
            400,
            failure("invalid_request", "Expected {method, params}"),
          );
        // A browser that goes away cancels its call; nothing is committed after that.
        const abort = new AbortController();
        response.on("close", () => {
          if (!response.writableFinished) abort.abort();
        });
        const result = await core.call(
          input.method,
          input.params,
          abort.signal,
        );
        if (result === undefined) return response.destroy();
        return json(response, 200, result);
      }
      if (!["GET", "HEAD"].includes(request.method)) {
        request.resume();
        return json(
          response,
          405,
          failure("invalid_request", "Use GET for the interface"),
        );
      }
      let filename;
      try {
        const relative = decodeURIComponent(
          url.pathname === "/" ? "/index.html" : url.pathname,
        );
        filename = await realpath(path.join(assets, relative));
        if (!filename.startsWith(assets + path.sep))
          throw new Error("outside assets");
      } catch {
        return json(
          response,
          404,
          failure("not_found", "Interface file not found"),
        );
      }
      const type = types[path.extname(filename)];
      if (!type || !(await stat(filename)).isFile())
        return json(
          response,
          404,
          failure("not_found", "Interface file not found"),
        );
      const data = await readFile(filename);
      response.writeHead(200, { "Content-Type": type });
      response.end(request.method === "HEAD" ? undefined : data);
    } catch {
      if (!response.headersSent)
        json(
          response,
          503,
          failure(
            "web_unavailable",
            "Local core is unavailable. Restart the Web service, then refresh before retrying.",
          ),
        );
      else response.destroy();
    }
  });
  server.requestTimeout = 15_000;
  server.headersTimeout = 10_000;
  server.timeout = 130_000;
  server.maxConnections = 32;
  try {
    await new Promise((resolve, reject) => {
      server.once("error", reject);
      server.listen(options.port ?? 1421, "127.0.0.1", resolve);
    });
  } catch (error) {
    await core.close();
    throw error;
  }
  authority = `127.0.0.1:${server.address().port}`;
  return {
    url: `http://${authority}`,
    /** Open once; the fragment never reaches the server or its logs. */
    launchUrl: `http://${authority}/#launch=${launch}`,
    async close() {
      server.closeAllConnections();
      await Promise.all([
        new Promise((resolve) => server.close(resolve)),
        core.close(),
      ]);
    },
  };
}

/** The JSON body, or `undefined` after answering an invalid one. */
async function jsonInput(request, response) {
  if (request.headers["content-type"]?.split(";")[0] !== "application/json") {
    request.resume();
    json(response, 415, failure("invalid_request", "JSON input is required"));
    return undefined;
  }
  if (Number(request.headers["content-length"] ?? 0) > limit) {
    request.resume();
    json(response, 413, failure("input_too_large", "Input exceeds 1 MiB"));
    return undefined;
  }
  try {
    return await body(request);
  } catch (error) {
    json(
      response,
      error.message === "input_too_large" ? 413 : 400,
      failure("invalid_request", "Invalid or oversized JSON input"),
    );
    return undefined;
  }
}

async function main() {
  const options = {};
  const args = process.argv.slice(2);
  if (args.includes("--help")) {
    console.log(
      "Continuo local Web\nnode web/server.mjs [--binary PATH] [--assets PATH] [--port 1421]\n  [--allow-writes] [--allow-network] [--allow-admin]\nDefault: read-only, loopback only. Changes that need confirmation are confirmed in the\nContinuo App or an interactive terminal, never in the browser. Build the CLI and renderer first.",
    );
    return;
  }
  while (args.length) {
    const flag = args.shift();
    const bools = {
      "--allow-writes": "writes",
      "--allow-network": "network",
      "--allow-admin": "admin",
    };
    const values = {
      "--home": "home",
      "--binary": "binary",
      "--assets": "assets",
      "--port": "port",
    };
    if (bools[flag]) options[bools[flag]] = true;
    else if (values[flag] && args[0] && !args[0].startsWith("--"))
      options[values[flag]] = args.shift();
    else throw new Error("Unknown or incomplete option; use --help");
  }
  if (options.home !== undefined) {
    // An isolated HOME (demos, tests): the core reads and writes nothing outside it.
    options.home = path.resolve(options.home);
    await mkdir(options.home, { recursive: true, mode: 0o700 });
    options.env = { ...process.env, HOME: options.home };
  }
  if (options.port !== undefined) {
    options.port = Number(options.port);
    if (
      !Number.isInteger(options.port) ||
      options.port < 1 ||
      options.port > 65535
    )
      throw new Error("Invalid port");
  }
  const instance = await startWebServer(options);
  console.log(
    `Continuo Web (open once): ${instance.launchUrl}\nLocal only. Writes: ${!!options.writes}; network: ${!!options.network}; admin: ${!!options.admin}.\nKeep this process running. Ctrl+C to stop.`,
  );
  let closing = false;
  const stop = async () => {
    if (closing) return;
    closing = true;
    await instance.close();
    process.exit(0);
  };
  process.on("SIGINT", stop);
  process.on("SIGTERM", stop);
}
if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href
)
  main().catch(() => {
    console.error(
      "Web startup failed. Build the CLI/UI, check the options and port. Use --help.",
    );
    process.exitCode = 1;
  });
