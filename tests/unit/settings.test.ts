import { expect, test } from "vitest";
import { appFontFamilies, defaults, fontFamily, monospaceFontFamilies, selectedPreset, terminalOptions } from "../../src/lib/settings";
import fixture from "../fixtures/settings.json";

test("the new tab dialog reuses a reloaded choice only if its icon still matches", () => {
  const first = { name: "A", command: "x", icon: 'glyph:["A",""]' };
  const chosen = { ...first, icon: 'glyph:["B",""]' };
  const reloaded = { ...chosen };
  expect(selectedPreset([first, reloaded], chosen)).toBe(reloaded);
  expect(selectedPreset([first], chosen)).toBe(chosen);
  expect(selectedPreset([reloaded, chosen], chosen)).toBe(chosen);
  expect(selectedPreset([first], { name: first.name })).toBeUndefined();
});

test("ordered fonts keep emoji before fallback, and quoted commas stay in a single family", () => {
  expect(terminalOptions(defaults).fontFamily).toBe(fixture.defaultFontFamily);
  expect(fontFamily(appFontFamilies)).toBe(fixture.appFontFamily);
  expect(fontFamily(monospaceFontFamilies)).toBe(fixture.monospaceFontFamily);
  expect(terminalOptions({ ...defaults, font_families: [fixture.fontWithComma, "monospace"] }).fontFamily).toBe(fixture.quotedFontFamily);
});
