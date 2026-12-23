import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 14207, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  // xterm.js 6 breaks when it is lowered to ES2020 or older.
  build: { target: "es2023" },
  test: { include: ["tests/unit/**/*.test.ts"] },
});
