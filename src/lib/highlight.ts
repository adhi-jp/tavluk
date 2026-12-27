import type { IDisposable, IMarker, Terminal } from "@xterm/xterm";
import type { Place } from "./search";

// Colours one match. A selection would change what Ctrl+C and the right click do.
export class Highlight {
  private marks: { marker: IMarker; place: Place; text: string }[] = [];
  private readonly listeners: IDisposable[];
  // A full-screen program repaints a moment after its tab is shown with another width.
  private readonly until = performance.now() + 1000;

  constructor(private readonly terminal: Terminal, private readonly find: () => Place[]) {
    const check = () => this.check();
    this.listeners = [
      terminal.onWriteParsed(check), terminal.onResize(check),
      terminal.buffer.onBufferChange(() => this.dispose()),
    ];
  }

  // Finds the match, colours it and scrolls to it.
  show() {
    const places = this.find();
    if (!places.length) return false;
    const { terminal } = this;
    const { baseY, cursorY } = terminal.buffer.active;
    for (const place of places) {
      const marker = terminal.registerMarker(place.row - baseY - cursorY);
      terminal.registerDecoration({ marker, x: place.x, width: place.width, layer: "top",
        backgroundColor: "#f0a63a", foregroundColor: "#10161d" });
      this.marks.push({ marker, place, text: this.text(place.row, place) });
    }
    const { row } = places[0]!;
    terminal.scrollToLine(row >= baseY ? baseY : Math.max(0, row - Math.floor(terminal.rows / 2)));
    return true;
  }

  private text(row: number, { x, width }: Place) {
    return this.terminal.buffer.active.getLine(row)?.translateToString(false, x, x + width) ?? "";
  }

  private check() {
    if (this.marks.length && this.marks.every(({ marker, place, text }) =>
      !marker.isDisposed && this.text(marker.line, place) === text)) return;
    this.clear();
    if (performance.now() >= this.until) this.dispose();
    else this.show();
  }

  private clear() {
    // The decoration goes with its marker.
    for (const { marker } of this.marks) marker.dispose();
    this.marks = [];
  }

  dispose() {
    for (const listener of this.listeners) listener.dispose();
    this.clear();
  }
}
