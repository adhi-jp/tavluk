import type { IMarker, Terminal } from "@xterm/xterm";
import type { Directory, Shell } from "./ipc";
import { directory } from "./model";

export function reported(shell: Shell, raw: string): Directory | undefined {
  if (!raw || raw.length > 4096 || /\p{Cc}/u.test(raw)) return;
  if (!shell.startsWith("wsl")) {
    if (/^[a-z]:[\\/]/i.test(raw)) return { directory: raw };
    return;
  }
  const host = /^file:\/\/([^/]*)(?=\/)/.exec(raw)?.[1];
  if (host && !/^[a-z0-9_.-]+$/i.test(host)) return;
  const path = directory(raw);
  if (!/^\/(?!\/)/.test(path) || /\p{Cc}/u.test(path) || path.split("/").includes("..")) return;
  return { directory: path, hostname: host || undefined };
}

type Mark = { marker: IMarker; line: number; directory: Directory };

// Stream events reach the tab before xterm has necessarily parsed those bytes.
// Register markers inside the parser so each one uses the cursor at that OSC.
export class DirectoryHistory {
  private marks = new Set<Mark>();
  private current: Directory;
  private bottom?: Mark;

  constructor(private terminal: Terminal, shell: Shell, private first: Directory) {
    this.current = first;
    const record = (raw: string) => {
      if (raw.length > 4096) return false;
      const next = reported(shell, raw.replace(/^"+|"+$/g, ""));
      if (next) this.change(next);
      return false;
    };
    terminal.parser.registerOscHandler(7, record);
    terminal.parser.registerOscHandler(9, data => data.startsWith("9;") && record(data.slice(2)));
    terminal.parser.registerCsiHandler({ final: "J" }, ([mode]) => {
      const buffer = terminal.buffer.active;
      if (buffer.type === "normal") {
        if (mode === 2) this.erase(buffer.baseY);
        if (mode === 0) this.erase(buffer.baseY + buffer.cursorY + (buffer.cursorX ? 1 : 0));
      }
      return false;
    });
    terminal.parser.registerEscHandler({ final: "c" }, () => {
      this.erase(0);
      return false;
    });
  }

  private change(next: Directory) {
    this.current = next;
    const buffer = this.terminal.buffer.active;
    if (buffer.type !== "normal") return;
    const line = buffer.baseY + buffer.cursorY;
    if (!this.known(line)) this.mark(line);
  }

  private known(line: number) {
    const here = this.at(line + 1);
    return here.directory === this.current.directory && here.hostname === this.current.hostname;
  }

  private remove(mark: Mark) {
    this.marks.delete(mark);
    if (this.bottom === mark) this.bottom = undefined;
    mark.marker.dispose();
  }

  private erase(line: number) {
    for (const mark of this.marks) {
      if (mark.line >= line) this.remove(mark);
    }
    // xterm disposes markers on erased lines. Anchor the change just above
    // the cleared region so the last surviving line keeps its own directory.
    if (line === 0) this.first = this.current;
    else if (!this.known(line)) this.mark(line, 1);
  }

  private mark(line: number, offset = 0) {
    const buffer = this.terminal.buffer.active;
    const marker = this.terminal.registerMarker(line - offset - buffer.baseY - buffer.cursorY);
    if (!marker) return;
    const mark = { marker, directory: this.current, get line() { return marker.line + offset; } };
    // Appending a prompt should cost the same even with a long history.
    if (!this.bottom || this.bottom.line >= line) {
      for (const previous of this.marks) {
        if (previous.line === line) this.remove(previous);
      }
    }
    if (!this.bottom || this.bottom.line <= line) this.bottom = mark;
    this.marks.add(mark);
    marker.onDispose(() => {
      if (this.marks.values().next().value === mark) this.first = mark.directory;
      if (!this.marks.delete(mark)) return;
      if (this.bottom === mark) this.bottom = undefined;
      if (!this.marks.size) this.first = this.current;
    });
  }

  at(row: number): Directory {
    if (this.terminal.buffer.active.type === "alternate") return this.current;
    if (this.bottom && this.bottom.line < row) return this.bottom.directory;
    let value = this.first;
    let best = -1;
    for (const { line, directory } of this.marks) {
      if (line >= best && line < row) {
        best = line;
        value = directory;
      }
    }
    return value;
  }
}
