type Key = { code?: string } & Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "shiftKey" | "metaKey" | "isComposing" | "keyCode">;

export function reloadKey(event: Key) {
  return event.key === "F5" || (event.ctrlKey && event.key.toLowerCase() === "r");
}

export function shortcut(event: Key, selected: boolean) {
  if (event.isComposing || event.keyCode === 229 || event.metaKey) return "pass";
  if (event.ctrlKey && event.shiftKey && !event.altKey) {
    if (event.key.toLowerCase() === "c") return "copy";
    if (event.key.toLowerCase() === "v") return "paste";
  }
  if (event.shiftKey) {
    return event.key === "Enter" && !event.ctrlKey && !event.altKey ? "lf" : "pass";
  }
  if (event.altKey || !event.ctrlKey) return "pass";
  const key = event.key.toLowerCase();
  if (key === "c" && selected) return "copy";
  return key === "v" ? "paste" : "pass";
}

export function workspaceKey(e: Key) {
  if (!e.ctrlKey || e.altKey || e.metaKey || e.isComposing || e.keyCode === 229) return;
  const k = e.key.toLowerCase();
  if (k === "tab") return e.shiftKey ? "previous" : "next";
  if (k === "+" || k === "=" || e.code === "NumpadAdd") return "larger";
  if (!e.shiftKey && k === "-") return "smaller";
  if (!e.shiftKey && k === "0") return "reset";
  if (!e.shiftKey) return;
  if (k === "a") return "attention";
  if (k === "t") return "new";
  if (k === "d") return "duplicate";
  if (k === "o") return "image";
  if (k === "f") return "search";
  if (k === "w") return "close";
  const digit = e.code?.match(/^Digit([1-9])$/)?.[1] ?? k;
  if (/^[1-9]$/.test(digit)) return Number(digit) - 1;
}
