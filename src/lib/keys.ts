type Key = { code?: string; getModifierState?(key: string): boolean } &
  Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "shiftKey" | "metaKey" | "isComposing" | "keyCode">;

export function reloadKey(event: Key) {
  return event.key === "F5" || (event.ctrlKey && event.key.toLowerCase() === "r");
}

// The order decides which action keeps a key that is written twice.
export const defaultKeys = {
  new_tab: ["Ctrl+Shift+T"],
  duplicate_tab: ["Ctrl+Shift+D"],
  close_tab: ["Ctrl+Shift+W"],
  next_tab: ["Ctrl+Tab"],
  previous_tab: ["Ctrl+Shift+Tab"],
  tab_1: ["Ctrl+Shift+1"],
  tab_2: ["Ctrl+Shift+2"],
  tab_3: ["Ctrl+Shift+3"],
  tab_4: ["Ctrl+Shift+4"],
  tab_5: ["Ctrl+Shift+5"],
  tab_6: ["Ctrl+Shift+6"],
  tab_7: ["Ctrl+Shift+7"],
  tab_8: ["Ctrl+Shift+8"],
  tab_9: ["Ctrl+Shift+9"],
  next_attention: ["Ctrl+Shift+A"],
  open_image: ["Ctrl+Shift+O"],
  search: ["Ctrl+Shift+F"],
  larger_text: ["Ctrl++", "Ctrl+="],
  smaller_text: ["Ctrl+-"],
  reset_text: ["Ctrl+0"],
  copy: ["Ctrl+Shift+C"],
  paste: ["Ctrl+V"],
  paste_text: ["Ctrl+Shift+V"],
  line_break: ["Shift+Enter"],
  rename: ["F2"],
  delete: ["Delete"],
};
export type Action = keyof typeof defaultKeys;
type TerminalAction = "copy" | "paste" | "paste_text" | "line_break";
type SidebarAction = "rename" | "delete";
type GlobalAction = Exclude<Action, TerminalAction | SidebarAction>;
export const actions = Object.keys(defaultKeys) as Action[];

export const inTerminal = (action: Action): action is TerminalAction =>
  ["copy", "paste", "paste_text", "line_break"].includes(action);
export const inSidebar = (action: Action): action is SidebarAction => action === "rename" || action === "delete";

export const enterKey = "Enter";

const names = new Map([
  enterKey, "Tab", "Backspace", "Delete", "Insert", "Home", "End", "PageUp", "PageDown",
  "Up", "Down", "Left", "Right", "Space", ...Array.from({ length: 24 }, (_, i) => "F" + (i + 1)),
].map(name => [name.toLowerCase(), name]));

const digit = /^[0-9]$/;
const single = (key: string) => [...key].length === 1;
const letter = (key: string) => key.toLowerCase() !== key.toUpperCase();

function upper(key: string) {
  const result = key.toUpperCase();
  // The upper case of ß is two letters, which no key press gives.
  return result.length === key.length ? result : key;
}

function join(ctrl: boolean, alt: boolean, shift: boolean, key: string) {
  return (ctrl ? "Ctrl+" : "") + (alt ? "Alt+" : "") + (shift ? "Shift+" : "") + key;
}

// The name of a key press as it is written in the settings, compared and shown.
export function keyName(event: Key) {
  if (event.isComposing || event.keyCode === 229 || event.metaKey || event.getModifierState?.("AltGraph")) return;
  const { ctrlKey, altKey, shiftKey } = event;
  let key = event.key === " " ? "Space" : event.key.replace(/^Arrow/, "");
  // Shift turns a digit into a sign that depends on the keyboard, on some into an accent for the next letter.
  // Where + or = is such a sign, it stays the key for larger text.
  const row = shiftKey && (single(key) ? key !== "+" && key !== "=" : key === "Dead") &&
    /^Digit(\d)$/.exec(event.code ?? "")?.[1];
  if (row) key = row;
  if (single(key)) {
    key = upper(key);
    // The sign already says whether Shift was held: + needs it on some keyboards only.
    if (!digit.test(key) && !letter(key)) return join(ctrlKey, altKey, false, key);
  } else if (names.get(key.toLowerCase()) !== key) return;
  return join(ctrlKey, altKey, shiftKey, key);
}

// Gives a written name the form of keyName.
export function readKey(text: string) {
  const parts = text.split("+").map(part => part.trim());
  // The key itself can be +.
  if (parts.length > 1 && !parts.at(-1) && !parts.at(-2)) parts.splice(-2, 2, "+");
  const written = parts.pop()!;
  const modifiers = new Set(parts.map(part => part.toLowerCase()));
  if (modifiers.size < parts.length) return;
  const [ctrl, alt, shift] = ["ctrl", "alt", "shift"].map(name => modifiers.delete(name)) as [boolean, boolean, boolean];
  if (modifiers.size) return;
  const name = names.get(written.toLowerCase());
  if (name) return join(ctrl, alt, shift, name);
  if (!single(written) || (shift && !digit.test(written) && !letter(written))) return;
  return join(ctrl, alt, shift, upper(written));
}

// Without Ctrl or Alt, a key that types a character must stay with the program.
export function allowedKey(action: Action, name: string) {
  if (name === "Ctrl+C") return false;
  return /^(?:Ctrl|Alt)\+./.test(name) || /^(?:Shift\+)?F\d/.test(name) || /^Shift\+(?!Space$)\w{2}/.test(name) ||
    (inSidebar(action) && ["Delete", "Backspace", "Insert"].includes(name));
}

export type KeyProblem =
  | { kind: "wrong"; action: Action }
  | { kind: "double"; first: Action; action: Action; key: string }
  | { kind: "unknown"; action: string };

export type Keymap = ReturnType<typeof createKeymap>;

export function createKeymap(written: Record<string, string[]>) {
  const keys = Object.fromEntries(actions.map(action => [action, []])) as unknown as Record<Action, string[]>;
  const owners = new Map<string, Action>();
  const problems: KeyProblem[] = [];
  const unwritten = new Set(actions);
  const give = (action: Action, name: string) => {
    owners.set(name, action);
    keys[action].push(name);
  };
  for (const action of actions) {
    const entry = written[action]?.map(readKey);
    if (!entry) continue;
    if (!entry.every(name => name !== undefined && allowedKey(action, name))) {
      problems.push({ kind: "wrong", action });
      continue;
    }
    unwritten.delete(action);
    for (const name of entry as string[]) {
      const first = owners.get(name);
      if (!first) give(action, name);
      else if (first !== action) problems.push({ kind: "double", first, action, key: name });
    }
  }
  for (const action of unwritten) {
    for (const name of defaultKeys[action]) if (!owners.has(name)) give(action, name);
  }
  for (const action of Object.keys(written)) {
    if (!(actions as string[]).includes(action)) problems.push({ kind: "unknown", action });
  }
  return {
    keys: keys as Readonly<Record<Action, readonly string[]>>,
    problems,
    owner: (name: string | undefined) => name === undefined ? undefined : owners.get(name),
  };
}

export function globalAction(keymap: Keymap, name: string | undefined): GlobalAction | undefined {
  const action = keymap.owner(name);
  return action && !inTerminal(action) && !inSidebar(action) ? action : undefined;
}

export function terminalAction(keymap: Keymap, name: string | undefined, selected: boolean): TerminalAction | undefined {
  if (name === "Ctrl+C" && selected) return "copy";
  const action = keymap.owner(name);
  return action && inTerminal(action) ? action : undefined;
}

export function sidebarAction(keymap: Keymap, name: string | undefined): SidebarAction | undefined {
  const action = keymap.owner(name);
  return action && inSidebar(action) ? action : undefined;
}
