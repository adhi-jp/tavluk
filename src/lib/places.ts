import type { Shell } from "./ipc";
import type { Entry, Profile } from "./model";
import type { Tab } from "./sessions.svelte";

// reported: the folder came from the shell of a running tab.
export type Place = Profile & { reported?: boolean };

export function isPath(text: string) {
  return /^(~$|~[\\/]|\/|[a-z]:[\\/]|\\\\)/i.test(text);
}

// The page does not know which distribution "wsl" stands for.
export function environment(shell: Shell) {
  return shell.startsWith("wsl") ? shell.toLowerCase() : "windows";
}

export function placeOf(entry: Entry, tab?: Pick<Tab, "shell" | "cwd" | "started" | "exited" | "stale">): Place {
  if (tab?.started && !tab.exited && !tab.stale) return { shell: tab.shell, directory: tab.cwd, reported: true };
  return { shell: entry.shell, directory: entry.directory };
}

// wsl: the default distribution, once a check has named it.
export function candidates(places: Place[], wsl: Shell = "wsl") {
  const seen = new Set<string>();
  return places.filter(({ shell, directory }) => {
    const where = environment(shell === "wsl" ? wsl : shell);
    const path = where === "windows" ? directory.replaceAll("/", "\\").replace(/\\+$/, "").toLowerCase() : directory;
    const key = where + "\n" + path;
    if (directory === "~" || seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function filter(places: Place[], text: string) {
  const plain = (value: string) => value.replaceAll("/", "\\").toLowerCase();
  const wanted = plain(text.replace(/^~/, ""));
  return places.filter(({ directory }) => plain(directory).includes(wanted));
}
