import { tick } from "svelte";

// Moving or removing a row in the page takes the focus away from its button.
export async function keepFocus(button: HTMLButtonElement, change: () => void) {
  const row = button.closest("li")!;
  const list = row.parentElement!;
  const index = [...list.children].indexOf(row);
  change();
  await tick();
  if (button.isConnected && !button.disabled) return button.focus();
  const next = row.isConnected ? row : list.children[Math.min(index, list.children.length - 1)];
  next?.querySelector<HTMLButtonElement>("button:enabled")?.focus();
}
