import { expect, test } from "vitest";
import { defaults, terminalOptions } from "../../src/lib/settings";
import fixture from "../fixtures/settings.json";

test("ordered fonts keep emoji before fallback, and quoted commas stay in a single family", () => {
  expect(terminalOptions(defaults).fontFamily).toBe(fixture.defaultFontFamily);
  expect(terminalOptions({ ...defaults, font_families: [fixture.fontWithComma, "monospace"] }).fontFamily).toBe(fixture.quotedFontFamily);
});
