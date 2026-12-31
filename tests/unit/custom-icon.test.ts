import { expect, test } from "vitest";
import { render } from "svelte/server";
import CustomIcon from "../../src/components/CustomIcon.svelte";
import { glyphIcon, readIcon } from "../../src/lib/custom-icon";

test("a typed character and its Unicode code point give the same font icon", () => {
  const icon = glyphIcon("U+F0123", " NF ");
  expect(icon).toBe(glyphIcon("\u{f0123}", "NF"));
  expect(readIcon(icon)).toEqual({ symbol: "\u{f0123}", font: "NF" });
  expect(glyphIcon("A", "NF\u0000X")).toBeUndefined();
  expect(readIcon(glyphIcon("a\u0301", ""))).toEqual({ symbol: "a\u0301", font: "" });
  for (const value of ["", "AB", "U+D800", "U+110000", "U+0000"]) expect(glyphIcon(value, "")).toBeUndefined();
});

test("glyph position and size round-trip and reset to the original pair", () => {
  const original = 'glyph:["A","NF"]';
  expect(glyphIcon("A", "NF", { x: 0, y: 0, scale: 100 })).toBe(original);
  expect(readIcon(original)).toEqual({ symbol: "A", font: "NF" });
  for (const [x, y, scale] of [[-50, 50, 50], [1, 0, 100], [0, -8, 100], [0, 0, 85]] as const) {
    const value = glyphIcon("U+0041", " NF ", { x, y, scale });
    expect(readIcon(value)).toEqual({ symbol: "A", font: "NF", adjustment: { x, y, scale } });
  }
});

test("glyph adjustments require three bounded integers", () => {
  for (const fields of [
    [1], [0, 0], [0, 0, 100, 0], [null, 1, 100], [0, "2", 100], [0.5, 0, 100], [-51, 0, 100],
    [0, 51, 100], [0, 0, 49], [0, 0, 101], [0, 0, 75.5], [0, 0, "80"],
  ]) {
    expect(readIcon("glyph:" + JSON.stringify(["A", "", ...fields]))).toBeUndefined();
  }
  expect(glyphIcon("A", "", { x: NaN, y: 0, scale: 100 })).toBeUndefined();
  expect(glyphIcon("A", "", { x: 0, y: 0, scale: 0 })).toBeUndefined();
});

test("the tab and preview shift and scale only the character inside the square", () => {
  const value = glyphIcon("A", "", { x: -25, y: 10, scale: 80 });
  for (const size of [16, 32]) {
    const { body } = render(CustomIcon, { props: { value, size } });
    expect(body).toMatch(/<bdi[^>]*translate:\s*-0\.25em 0\.1em/);
    expect(body).toMatch(/<bdi[^>]*scale:\s*0\.8/);
  }
});

test("only one character or a complete square of pixels is displayed", () => {
  const data = "\xff\x7f\x00\xff".repeat(32 * 32);
  const image = readIcon("rgba:" + btoa(data));
  expect(image && "pixels" in image && [...image.pixels.slice(0, 4)]).toEqual([255, 127, 0, 255]);
  for (const value of ["rgba:" + btoa(data + "x"), "rgba:!", "glyph:[", 'glyph:["AB",""]', 'glyph:["A",1]', "file:///a"]) {
    expect(readIcon(value)).toBeUndefined();
  }
});
