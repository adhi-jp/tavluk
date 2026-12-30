import { expect, test } from "vitest";
import { glyphIcon, readIcon } from "../../src/lib/custom-icon";

test("a typed character and its Unicode code point give the same font icon", () => {
  const icon = glyphIcon("U+F0123", " NF ");
  expect(icon).toBe(glyphIcon("\u{f0123}", "NF"));
  expect(readIcon(icon)).toEqual({ symbol: "\u{f0123}", font: "NF" });
  expect(glyphIcon("A", "NF\u0000X")).toBeUndefined();
  expect(readIcon(glyphIcon("a\u0301", ""))).toEqual({ symbol: "a\u0301", font: "" });
  for (const value of ["", "AB", "U+D800", "U+110000", "U+0000"]) expect(glyphIcon(value, "")).toBeUndefined();
});

test("only one character or a complete square of pixels is displayed", () => {
  const data = "\xff\x7f\x00\xff".repeat(32 * 32);
  const image = readIcon("rgba:" + btoa(data));
  expect(image && "pixels" in image && [...image.pixels.slice(0, 4)]).toEqual([255, 127, 0, 255]);
  for (const value of ["rgba:" + btoa(data + "x"), "rgba:!", "glyph:[", 'glyph:["AB",""]', 'glyph:["A",1]', "file:///a"]) {
    expect(readIcon(value)).toBeUndefined();
  }
});
