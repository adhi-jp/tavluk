import { expect, test } from "vitest";
import { reloadKey, shortcut } from "../../src/lib/keys";

const key = { key: "Enter", shiftKey: true, ctrlKey: false, altKey: false,
  metaKey: false, isComposing: false, keyCode: 13 };

test("Shift+Enter sends LF outside composition", () => {
  expect(shortcut(key, false)).toBe("lf");
  expect(shortcut({ ...key, isComposing: true }, false)).toBe("pass");
  expect(shortcut({ ...key, keyCode: 229 }, false)).toBe("pass");
});

test("clipboard chords preserve interrupts and Alt combinations", () => {
  const ctrl = { ...key, key: "c", ctrlKey: true, shiftKey: false };
  expect(shortcut(ctrl, true)).toBe("copy");
  expect(shortcut(ctrl, false)).toBe("pass");
  const paste = { ...ctrl, key: "v" };
  expect(shortcut(paste, false)).toBe("paste");
  expect(shortcut({ ...paste, altKey: true }, false)).toBe("pass");
  expect(shortcut({ ...paste, ctrlKey: false, altKey: true }, false)).toBe("pass");
  expect(reloadKey({ ...ctrl, key: "r" })).toBe(true);
  expect(reloadKey({ ...key, key: "F5" })).toBe(true);
});
