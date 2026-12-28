import { expect, test } from "vitest";
import { allowedKey, createKeymap, defaultKeys, globalAction, keyName, readKey, reloadKey, sidebarAction, terminalAction,
  type Action } from "../../src/lib/keys";
import fixture from "../fixtures/keys.json";

type Press = Parameters<typeof keyName>[0];
const standard = createKeymap({});
const shortcut = (event: Press, selected: boolean) => terminalAction(standard, keyName(event), selected);
const workspaceKey = (event: Press) => globalAction(standard, keyName(event));

const key = { key: "Enter", shiftKey: true, ctrlKey: false, altKey: false,
  metaKey: false, isComposing: false, keyCode: 13 };

test("Shift+Enter sends LF outside composition", () => {
  expect(shortcut(key, false)).toBe("line_break");
  expect(shortcut({ ...key, isComposing: true }, false)).toBeUndefined();
  expect(shortcut({ ...key, keyCode: 229 }, false)).toBeUndefined();
});

test("clipboard chords preserve interrupts and Alt combinations", () => {
  const ctrl = { ...key, key: "c", ctrlKey: true, shiftKey: false };
  expect(shortcut(ctrl, true)).toBe("copy");
  expect(shortcut(ctrl, false)).toBeUndefined();
  const paste = { ...ctrl, key: "v" };
  expect(shortcut(paste, false)).toBe("paste");
  expect(shortcut({ ...paste, altKey: true }, false)).toBeUndefined();
  expect(shortcut({ ...paste, ctrlKey: false, altKey: true }, false)).toBeUndefined();
  expect(reloadKey({ ...ctrl, key: "r" })).toBe(true);
  expect(reloadKey({ ...key, key: "F5" })).toBe(true);
});

test("workspace chords use physical digit positions and leave Alt, composition and terminal keys alone", () => {
  const ctrl = { ...key, ctrlKey: true };
  expect(workspaceKey({ ...ctrl, key: "!", code: "Digit1" })).toBe("tab_1");
  expect(workspaceKey({ ...ctrl, key: ")", code: "Digit9" })).toBe("tab_9");
  expect(workspaceKey({ ...ctrl, key: "Tab" })).toBe("previous_tab");
  const plain = { ...ctrl, shiftKey: false };
  expect(workspaceKey({ ...plain, key: "Tab" })).toBe("next_tab");
  expect(workspaceKey({ ...plain, key: "-" })).toBe("smaller_text");
  expect(workspaceKey({ ...plain, key: "0" })).toBe("reset_text");
  expect(workspaceKey({ ...ctrl, key: "+" })).toBe("larger_text");
  for (const k of ["a", "w", "t", "o", "d", "f"]) {
    expect(workspaceKey({ ...plain, key: k })).toBeUndefined();
    expect(workspaceKey({ ...ctrl, key: k, isComposing: true })).toBeUndefined();
    expect(workspaceKey({ ...ctrl, key: k, altKey: true })).toBeUndefined();
  }
  expect(workspaceKey({ ...ctrl, key: "A" })).toBe("next_attention");
  expect(workspaceKey({ ...ctrl, key: "T" })).toBe("new_tab");
  expect(workspaceKey({ ...ctrl, key: "D" })).toBe("duplicate_tab");
  expect(workspaceKey({ ...ctrl, key: "W" })).toBe("close_tab");
  expect(workspaceKey({ ...ctrl, key: "O" })).toBe("open_image");
  expect(workspaceKey({ ...ctrl, key: "F" })).toBe("search");
  expect(shortcut({ ...ctrl, key: "V" }, false)).toBe("paste_text");
  expect(shortcut({ ...ctrl, key: "C" }, false)).toBe("copy");
});

const plain: Press = { key: "", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, isComposing: false, keyCode: 0 };
const ctrl = (key: string, code: string, shiftKey = false): Press => ({ ...plain, key, code, shiftKey, ctrlKey: true });

test.each([
  [fixture.layouts.us, "!", "Digit1", true, "Ctrl+Shift+1"],
  [fixture.layouts.us, "+", "Equal", true, "Ctrl++"],
  [fixture.layouts.us, "=", "Equal", false, "Ctrl+="],
  [fixture.layouts.us, "_", "Minus", true, "Ctrl+_"],
  [fixture.layouts.japanese, "\"", "Digit2", true, "Ctrl+Shift+2"],
  [fixture.layouts.japanese, "+", "Semicolon", true, "Ctrl++"],
  [fixture.layouts.japanese, "=", "Minus", true, "Ctrl+="],
  [fixture.layouts.japanese, ";", "Semicolon", false, "Ctrl+;"],
  [fixture.layouts.german, "/", "Digit7", true, "Ctrl+Shift+7"],
  [fixture.layouts.german, "+", "BracketRight", false, "Ctrl++"],
  [fixture.layouts.german, fixture.german.umlautLowercase, "Quote", false, fixture.german.normalizedLowercase],
  [fixture.layouts.german, fixture.german.umlautUppercase, "Quote", true, fixture.german.normalizedUppercase],
  [fixture.layouts.german, fixture.german.sharpS, "Minus", false, fixture.german.normalizedSharpS],
  [fixture.layouts.german, "?", "Minus", true, "Ctrl+?"],
  [fixture.layouts.french, "-", "Digit6", false, "Ctrl+-"],
  [fixture.layouts.french, "6", "Digit6", true, "Ctrl+Shift+6"],
  [fixture.layouts.french, "&", "Digit1", false, "Ctrl+&"],
  [fixture.layouts.french, "1", "Digit1", true, "Ctrl+Shift+1"],
  [fixture.layouts.french, fixture.french.graveAccent, "Digit0", false, fixture.french.normalizedGraveAccent],
  [fixture.layouts.usInternational, "Dead", "Digit6", true, "Ctrl+Shift+6"],
  [fixture.layouts.programmerDvorak, "7", "Digit2", true, "Ctrl+Shift+2"],
  [fixture.layouts.hungarian, "+", "Digit3", true, "Ctrl++"],
  [fixture.layouts.german, "=", "Digit0", true, "Ctrl+="],
  [fixture.layouts.numberPad, "+", "NumpadAdd", false, "Ctrl++"],
  [fixture.layouts.numberPad, "0", "Numpad0", false, "Ctrl+0"],
])("%s keyboard: %s from %s with Shift %s is %s", (_, key, code, shift, name) => {
  expect(keyName(ctrl(key, code, shift))).toBe(name);
  // The settings must be able to hold every name that a key press has.
  expect(readKey(name)).toBe(name);
});

test("named keys, modifiers and Caps Lock", () => {
  expect(keyName({ ...plain, key: "ArrowUp", ctrlKey: true, altKey: true, shiftKey: true })).toBe("Ctrl+Alt+Shift+Up");
  expect(keyName({ ...plain, key: "PageDown", altKey: true })).toBe("Alt+PageDown");
  expect(keyName({ ...plain, key: "F24", shiftKey: true })).toBe("Shift+F24");
  expect(keyName({ ...plain, key: " ", shiftKey: true })).toBe("Shift+Space");
  expect(keyName(ctrl("T", "KeyT"))).toBe("Ctrl+T");
  expect(keyName({ ...plain, key: "a" })).toBe("A");
});

test("AltGr, conversion, the Windows key and keys without a name have none", () => {
  const altGr = (held: boolean) => ({ ...plain, key: "v", ctrlKey: true, altKey: true,
    getModifierState: (key: string) => held && key === "AltGraph" });
  expect(keyName(altGr(false))).toBe("Ctrl+Alt+V");
  expect(keyName(altGr(true))).toBeUndefined();
  expect(keyName({ ...ctrl("t", "KeyT"), isComposing: true })).toBeUndefined();
  expect(keyName({ ...ctrl("t", "KeyT"), keyCode: 229 })).toBeUndefined();
  expect(keyName({ ...ctrl("t", "KeyT"), metaKey: true })).toBeUndefined();
  for (const key of ["Control", "Shift", "Alt", "Meta", "AltGraph", "Dead", "Process", "Unidentified", "Escape", "ContextMenu", "CapsLock", "F25"]) {
    expect(keyName(ctrl(key, "KeyE", true)), key).toBeUndefined();
  }
});

test.each([
  ["ctrl+shift+t", "Ctrl+Shift+T"], [" Shift + CTRL + t ", "Ctrl+Shift+T"], ["alt+ctrl+pageup", "Ctrl+Alt+PageUp"],
  ["Ctrl++", "Ctrl++"], ["ctrl + +", "Ctrl++"], ["+", "+"], ["Ctrl+=", "Ctrl+="], ["f13", "F13"], ["shift+SPACE", "Shift+Space"],
  ["Ctrl+Shift+6", "Ctrl+Shift+6"], [fixture.rule.germanModifiedInput, fixture.rule.germanModifiedOutput], ["up", "Up"],
  ["", undefined], ["Ctrl", undefined], ["Ctrl+", undefined], ["++", undefined], ["Ctrl+++", undefined], ["Ctrl+Ctrl+T", undefined],
  ["Strg+T", undefined], ["Ctrl+TT", undefined], ["Ctrl+Escape", undefined], ["Win+T", undefined], ["F25", undefined], ["Ctrl T", undefined],
  ["Ctrl+Shift++", undefined], ["Ctrl+Shift+!", undefined],
])("%j is read as %s", (text, name) => expect(readKey(text)).toBe(name));

test("a key needs Ctrl or Alt unless it types nothing", () => {
  for (const name of ["Ctrl+T", "Alt++", "Ctrl+Space", "F1", "Shift+F12", "Shift+Up", "Shift+Enter", "Ctrl+Shift+C", "Ctrl+Alt+C"]) {
    expect(allowedKey("copy", name), name).toBe(true);
  }
  for (const name of ["Ctrl+C", "T", "Shift+T", "Shift+F", "Shift+1", "+", "Space", "Shift+Space", "Enter", "Up", "Delete", "Backspace", "Insert"]) {
    expect(allowedKey("copy", name), name).toBe(false);
  }
  for (const action of ["rename", "delete"] as const) {
    for (const name of ["Delete", "Backspace", "Insert", "F3"]) expect(allowedKey(action, name), name).toBe(true);
    for (const name of ["Ctrl+C", "Enter", "Up", "T"]) expect(allowedKey(action, name), name).toBe(false);
  }
});

test("every default can be written in the settings and belongs to its action", () => {
  expect(standard.problems).toEqual([]);
  expect(standard.keys).toEqual(defaultKeys);
  for (const [action, names] of Object.entries(defaultKeys)) {
    for (const name of names) {
      expect(readKey(name)).toBe(name);
      expect(allowedKey(action as Action, name)).toBe(true);
      expect(standard.owner(name)).toBe(action);
    }
  }
});

test("written keys replace the defaults, several work and none leaves the action without a key", () => {
  const map = createKeymap({ new_tab: ["alt+n", "F9"], search: [] });
  expect(map.problems).toEqual([]);
  expect(map.keys.new_tab).toEqual(["Alt+N", "F9"]);
  expect(map.owner("F9")).toBe("new_tab");
  expect(map.owner("Ctrl+Shift+T")).toBeUndefined();
  expect(map.keys.search).toEqual([]);
  expect(map.owner("Ctrl+Shift+F")).toBeUndefined();
  expect(map.keys.copy).toEqual(["Ctrl+Shift+C"]);
});

test("of two actions with the same key the earlier one in the fixed order keeps it", () => {
  const map = createKeymap({ paste: ["F9", "F10"], search: ["F9", "f9"] });
  expect(map.owner("F9")).toBe("search");
  expect(map.keys.search).toEqual(["F9"]);
  expect(map.keys.paste).toEqual(["F10"]);
  expect(map.problems).toEqual([{ kind: "double", first: "search", action: "paste", key: "F9" }]);
  // Nothing remains here, and the default does not come back.
  expect(createKeymap({ paste: ["F9"], search: ["F9"] }).keys.paste).toEqual([]);
});

test("a wrong key brings back the default of its action, and an unknown action is reported", () => {
  const map = createKeymap({ nothing: ["F9"], new_tab: ["F9", "T"], copy: ["Ctrl+C"] });
  expect(map.keys.new_tab).toEqual(["Ctrl+Shift+T"]);
  expect(map.keys.copy).toEqual(["Ctrl+Shift+C"]);
  expect(map.owner("F9")).toBeUndefined();
  expect(map.problems).toEqual([
    { kind: "wrong", action: "new_tab" }, { kind: "wrong", action: "copy" }, { kind: "unknown", action: "nothing" },
  ]);
});

test("a default gives way to a written key without a problem", () => {
  const map = createKeymap({ rename: ["Ctrl+Shift+T"], paste: ["Ctrl++"] });
  expect(map.owner("Ctrl+Shift+T")).toBe("rename");
  expect(map.keys.new_tab).toEqual([]);
  expect(map.owner("Ctrl++")).toBe("paste");
  expect(map.keys.larger_text).toEqual(["Ctrl+="]);
  expect(map.problems).toEqual([]);
});

test("an action is found only where it acts, and Ctrl+C copies a selection whatever is written", () => {
  const map = createKeymap({ delete: ["Backspace", "Ctrl+Shift+T"], copy: [] });
  expect(sidebarAction(map, "Backspace")).toBe("delete");
  expect(sidebarAction(map, "F2")).toBe("rename");
  expect(sidebarAction(map, "Delete")).toBeUndefined();
  expect(sidebarAction(map, "Ctrl+V")).toBeUndefined();
  expect(globalAction(map, "Ctrl+Shift+T")).toBeUndefined();
  expect(globalAction(map, "Ctrl+V")).toBeUndefined();
  expect(terminalAction(map, "F2", false)).toBeUndefined();
  expect(terminalAction(map, "Ctrl+Tab", false)).toBeUndefined();
  expect(terminalAction(map, "Ctrl+C", true)).toBe("copy");
  expect(terminalAction(map, "Ctrl+C", false)).toBeUndefined();
});
