import { spawn } from "node:child_process";
import { access, mkdir } from "node:fs/promises";
import { fileURLToPath } from "node:url";
if (process.platform !== "darwin") {
  console.error(
    "This App demo launcher currently targets macOS. Use tauri dev on other platforms.",
  );
  process.exitCode = 1;
} else {
  const binary = fileURLToPath(
    new URL(
      "src-tauri/target/release/bundle/macos/Continuo.app/Contents/MacOS/continuo-desktop",
      import.meta.url,
    ),
  );
  try {
    await access(binary);
    // v2 keeps all state under HOME, so the demo runs with its own HOME: no real agent
    // configuration or library is read or written.
    const home = fileURLToPath(
      new URL("../../.local-demo/home", import.meta.url),
    );
    await mkdir(home, { recursive: true, mode: 0o700 });
    console.log(
      "Opening Continuo App with the isolated demo HOME, shared with demo:web.",
    );
    const child = spawn(binary, [], {
      stdio: "inherit",
      env: { ...process.env, HOME: home },
    });
    child.on("error", () => {
      console.error(
        "App could not start. Build it locally with npm run app:build.",
      );
      process.exitCode = 1;
    });
    child.on("exit", (code) => {
      process.exitCode = code ?? 0;
    });
    process.on("SIGINT", () => child.kill("SIGINT"));
    process.on("SIGTERM", () => child.kill("SIGTERM"));
  } catch {
    console.error("Build the App first: npm run app:build");
    process.exitCode = 1;
  }
}
