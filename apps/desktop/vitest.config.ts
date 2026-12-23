import { defineConfig } from "vitest/config";
export default defineConfig({
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    // The real Web bridge runs as plain Node, not through Vite.
    server: { deps: { external: [/\/desktop\/web\//] } },
    fileParallelism: false,
    testTimeout: 20_000,
    hookTimeout: 20_000,
  },
});
