import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";
import { validateFrontendCatalogs } from "./src/lib/locales/resources.ts";

validateFrontendCatalogs();

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 14207, strictPort: true, watch: { ignored: ["**/src-tauri/**"] } },
  // xterm.js 6 breaks when it is lowered to ES2020 or older.
  // WebView2 needs no polyfill, and with it the page would contain code of Vite.
  build: { target: "es2023", modulePreload: { polyfill: false } },
  test: { include: ["tests/unit/**/*.test.ts"] },
});
