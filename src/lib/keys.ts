type Key = Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "shiftKey" | "metaKey" | "isComposing" | "keyCode">;

export function reloadKey(event: Key) {
  return event.key === "F5" || (event.ctrlKey && event.key.toLowerCase() === "r");
}

export function shortcut(event: Key, selected: boolean) {
  if (event.isComposing || event.keyCode === 229 || event.metaKey) return "pass";
  if (event.shiftKey) {
    return event.key === "Enter" && !event.ctrlKey && !event.altKey ? "lf" : "pass";
  }
  if (event.altKey || !event.ctrlKey) return "pass";
  const key = event.key.toLowerCase();
  if (key === "c" && selected) return "copy";
  return key === "v" ? "paste" : "pass";
}
