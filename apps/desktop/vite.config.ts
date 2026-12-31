import { defineConfig } from "vite";
import { oldPages } from "./old-pages";
export default defineConfig({
  base: "./",
  server: { port: 1420, strictPort: true },
  clearScreen: false,
  css: { postcss: { plugins: [oldPages] } },
  build: {
    rollupOptions: {
      output: { manualChunks: { markdown: ["react-markdown", "remark-gfm"] } },
    },
  },
});
