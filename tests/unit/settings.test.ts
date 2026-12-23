import { expect, test } from "vitest";
import { defaults, terminalOptions } from "../../src/lib/settings";

test("ordered fonts keep emoji before fallback, and quoted commas stay in a single family", () => {
  expect(terminalOptions(defaults).fontFamily).toBe('"Cascadia Mono", Consolas, "BIZ UDGothic", "MS Gothic", "Segoe UI Emoji", monospace');
  expect(terminalOptions({ ...defaults, font_families: ["One, Two", "monospace"] }).fontFamily).toBe('"One, Two", monospace');
});
