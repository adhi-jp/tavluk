import type { IBufferLine, Terminal } from "@xterm/xterm";
import { invalidRegExp } from "./locales/runtime-formats.json";

export type Range = [start: number, end: number];
export type Place = { row: number; x: number; width: number };
export type Options = { matchCase: boolean; wholeWord: boolean; regex: boolean };
export type Matches = { total: number; newest: { index: number; ranges: Range[] }[] };
export type Request = { tabs: string[][]; source: string; flags: string; limit: number };

// xterm leaves the last cell empty when a wide character does not fit into it.
// The second half of a wide character is empty too, but has no width.
function endsWithGap(row: IBufferLine, next: IBufferLine) {
  const last = row.getCell(row.length - 1);
  return last?.getWidth() === 1 && !last.getChars() && next.getCell(0)?.getWidth() === 2;
}

// With a full history, getLine starts again at the first row instead of returning nothing.
function rowAt(terminal: Terminal, y: number) {
  const buffer = terminal.buffer.active;
  return y < buffer.length ? buffer.getLine(y) : undefined;
}

// The lines of the active buffer as they were before wrapping, and the first row of each.
export function readLines(terminal: Terminal) {
  const texts: string[] = [];
  const rows: number[] = [];
  let text = "";
  let first = 0;
  let row = rowAt(terminal, 0);
  for (let y = 0; row; y++) {
    const next = rowAt(terminal, y + 1);
    if (next?.isWrapped) {
      const whole = row.translateToString();
      text += endsWithGap(row, next) ? whole.slice(0, -1) : whole;
    } else {
      texts.push((text + row.translateToString(true)).trimEnd());
      rows.push(first);
      text = "";
      first = y + 1;
    }
    row = next;
  }
  return { texts, rows };
}

const word = String.raw`[\p{L}\p{M}\p{N}_]`;

// Returns the reason if the pattern is wrong.
export function expression(query: string, { matchCase, wholeWord, regex }: Options) {
  let source = regex ? query : query.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&");
  try { new RegExp(source, "u"); }
  catch (error) {
    const { message } = error as Error;
    // V8 includes the pattern before its diagnostic reason.
    const prefix = invalidRegExp.beforePattern + source + invalidRegExp.afterPattern;
    return message.startsWith(prefix) ? message.slice(prefix.length) : message;
  }
  // \b knows only ASCII letters.
  if (wholeWord) source = `(?<!${word}(?=${word}))(?:${source})(?!(?<=${word})${word})`;
  return new RegExp(source, matchCase ? "gu" : "giu");
}

function ranges(line: string, pattern: RegExp, most: number) {
  const found: Range[] = [];
  // matchAll steps over an empty match by itself, also in front of a surrogate pair.
  for (const match of line.matchAll(pattern)) {
    if (!match[0]) continue;
    found.push([match.index, match.index + match[0].length]);
    if (found.length === most) break;
  }
  return found;
}

// Counts all lines with a match, and returns the last ones, newest first.
export function matches(lines: string[], source: string, flags: string, limit: number): Matches {
  const pattern = new RegExp(source, flags);
  const newest: Matches["newest"] = [];
  let total = 0;
  for (let index = lines.length - 1; index >= 0; index--) {
    const full = newest.length >= limit;
    const found = ranges(lines[index]!, pattern, full ? 1 : 50);
    if (!found.length) continue;
    total++;
    if (!full) newest.push({ index, ranges: found });
  }
  return { total, newest };
}

// Finds a line again after more output, a new width or a shorter history.
// A log can repeat itself, so many neighbours decide, not only the nearest. Their number
// counts: at the edge of the history an equal line has few neighbours that could differ.
export function relocate(now: string[], then: string[], index: number) {
  let best: number | undefined;
  let most = 0;
  for (const [j, text] of now.entries()) {
    if (text !== then[index]) continue;
    let same = 0;
    let all = 0;
    for (let d = -50; d <= 50; d++) {
      const a = now[j + d];
      const b = then[index + d];
      if (!d || a === undefined || b === undefined) continue;
      all++;
      if (a === b) same++;
    }
    if (same < all / 2) continue;
    if (best === undefined || same > most || (same === most && Math.abs(j - index) < Math.abs(best - index))) {
      best = j;
      most = same;
    }
  }
  return best;
}

// The cells that hold these characters of a joined line. Counts as translateToString does.
export function cells(terminal: Terminal, firstRow: number, start: number, end: number): Place[] {
  const places: Place[] = [];
  let offset = 0;
  let row = rowAt(terminal, firstRow);
  for (let y = firstRow; row && offset < end; y++) {
    const following = rowAt(terminal, y + 1);
    const next = following?.isWrapped ? following : undefined;
    const length = next && endsWithGap(row, next) ? row.length - 1 : row.length;
    let place: Place | undefined;
    for (let x = 0; x < length && offset < end;) {
      const cell = row.getCell(x)!;
      const width = cell.getWidth() || 1;
      offset += cell.getChars().length || 1;
      if (offset > start) {
        place ??= { row: y, x, width: 0 };
        place.width = x + width - place.x;
      }
      x += width;
    }
    if (place) places.push(place);
    row = next;
  }
  return places;
}

// What the list shows of a line: the first match has to be in it.
export function excerpt(text: string, found: Range[]) {
  // Never show half of a surrogate pair.
  const whole = (i: number) => /[\udc00-\udfff]/.test(text[i] ?? "") ? i + 1 : i;
  const first = found[0]![0];
  const from = first > 40 ? whole(first - 20) : 0;
  const to = whole(Math.min(text.length, from + 300));
  const parts: { text: string; match: boolean }[] = [];
  const add = (start: number, end: number, match: boolean) => {
    if (start < end) parts.push({ text: text.slice(start, end), match });
  };
  if (from) parts.push({ text: "…", match: false });
  let at = from;
  for (const [start, end] of found) {
    if (start >= to) break;
    add(at, start, false);
    add(start, Math.min(end, to), true);
    at = Math.min(end, to);
  }
  add(at, to, false);
  if (to < text.length) parts.push({ text: "…", match: false });
  return parts;
}
