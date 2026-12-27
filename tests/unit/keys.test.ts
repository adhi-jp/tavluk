import { expect, test } from "vitest";
import { reloadKey, shortcut, workspaceKey } from "../../src/lib/keys";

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

test("workspace chords use physical digit positions and leave Alt, composition and terminal keys alone", () => {
  const ctrl = { ...key, ctrlKey: true };
  expect(workspaceKey({ ...ctrl, key: "!", code: "Digit1" })).toBe(0);
  expect(workspaceKey({ ...ctrl, key: ")", code: "Digit9" })).toBe(8);
  expect(workspaceKey({ ...ctrl, key: "Tab" })).toBe("previous");
  const plain = { ...ctrl, shiftKey: false };
  expect(workspaceKey({ ...plain, key: "Tab" })).toBe("next");
  expect(workspaceKey({ ...plain, key: "-" })).toBe("smaller");
  expect(workspaceKey({ ...plain, key: "0" })).toBe("reset");
  expect(workspaceKey({ ...ctrl, key: "+" })).toBe("larger");
  for (const k of ["a", "w", "t", "o", "d", "f"]) {
    expect(workspaceKey({ ...plain, key: k })).toBeUndefined();
    expect(workspaceKey({ ...ctrl, key: k, isComposing: true })).toBeUndefined();
    expect(workspaceKey({ ...ctrl, key: k, altKey: true })).toBeUndefined();
  }
  expect(workspaceKey({ ...ctrl, key: "A" })).toBe("attention");
  expect(workspaceKey({ ...ctrl, key: "T" })).toBe("new");
  expect(workspaceKey({ ...ctrl, key: "D" })).toBe("duplicate");
  expect(workspaceKey({ ...ctrl, key: "W" })).toBe("close");
  expect(workspaceKey({ ...ctrl, key: "O" })).toBe("image");
  expect(workspaceKey({ ...ctrl, key: "F" })).toBe("search");
  expect(shortcut({ ...ctrl, key: "V" }, false)).toBe("paste");
  expect(shortcut({ ...ctrl, key: "C" }, false)).toBe("copy");
});
