import type { IBufferRange, ILinkHandler, ILinkProvider, Terminal } from "@xterm/xterm";
import type { Settings } from "./settings";
import boundaries from "./locales/link-boundaries.json";
import { ipc } from "./ipc";
import { keyName, type Keymap } from "./keys";

const maxLength = 16384;
const absolute = /^(?:[a-z]:[\\/]|[\\/]|~[\\/])/i;
const scheme = /^[a-z][a-z0-9+.-]*:/i;
const extension = new RegExp(
  String.raw`\.(?:png|jpe?g|webp|gif)(?::\d+(?::\d+)?)?(?=$|[.:](?![\p{L}\d_])|(?!\p{ASCII})\p{L}|[\s,!?;*|\x60)\]}"'<>${boundaries.extensionPunctuation}])`, "giu",
);
const webTrailing = new RegExp(`[.,;:!?${boundaries.webTrailingPunctuation}]`);
const pathDelimiters = new RegExp(String.raw`[\t\r\n"<>|*?=\x60${boundaries.pathDelimiters}]`);
const pathSeparators = new RegExp(`['${boundaries.pathSeparators}]`);
const absoluteStart = new RegExp(String.raw`(?:^|[\s:'${boundaries.pathColon}${boundaries.pathSeparators}])(?=[a-z]:[\\/]|[\\/])`, "i");
const pathBoundary = new RegExp(
  String.raw`(?<=[\s'${boundaries.pathSeparators}])(?=\S)|(?<![a-z0-9])(?=[a-z]:[\\/])|(?=~[\\/]|\.{1,2}[\\/]|\/|\\\\)|(?<=[^\x00-\x7f])(?=[!-~])(?!\.(?:png|jpe?g|webp|gif)\b)`, "gi",
);
const closingPairs: Record<string, string> = boundaries.closingPairs;

export type Target = "web" | "file" | "relative" | "refused";

// Pass file and path targets unchanged to the resolver. It knows the session
// hostname, installed distributions and the directory at the time of printing.
export function classifyTarget(text: string): Target {
  if (!text || text.length > maxLength || /\p{Cc}/u.test(text)) return "refused";
  if (/^https?:\/\//i.test(text)) {
    if (/\s|\\/.test(text)) return "refused";
    try {
      const url = new URL(text);
      return url.hostname && !url.username && !url.password ? "web" : "refused";
    } catch {
      return "refused";
    }
  }
  if (/^file:.+/i.test(text)) return "file";
  if (/^[\\/]{2}/.test(text) && !/^[\\/]{2}wsl(?:\.localhost|\$)[\\/]/i.test(text)) {
    return "refused";
  }
  if (absolute.test(text)) return "file";
  const label = scheme.exec(text);
  if (label) {
    if (/^(?:[a-z]|data|javascript|blob|about):/i.test(text) || text.startsWith("//", label[0].length)) return "refused";
    if (!/\.(?:png|jpe?g|gif|webp)(?::\d+(?::\d+)?)?$/i.test(text)) return "refused";
  }
  return "relative";
}

export type RepositoryLink = "commit" | "text";

type Extensions = Settings["link_extensions"];

export function linkAction(settings: Settings, text: string, preview?: RepositoryLink) {
  if (!preview && repositoryTarget(text, settings.link_extensions)) preview = "text";
  const path = /^file:/i.test(text) ? text.split(/[?#]/, 1)[0]! : text;
  const extension = /\.([a-z0-9]+)(?::\d+(?::\d+)?)?$/i.exec(path)?.[1]?.toLowerCase() ?? "";
  const kind = preview === "commit" ? "commit" : classifyTarget(text) === "web" ? "web"
    : preview !== "text" ? "image"
    : /^html?$/.test(extension) ? "html"
    : /^(md|mdx|markdown)$/.test(extension) ? "markdown" : "text";
  const overrides = settings.link_extensions;
  const override = kind !== "web" && kind !== "commit" && overrides && Object.hasOwn(overrides, extension)
    ? overrides[extension] : undefined;
  return { kind, preview, extension, rule: override ?? settings.links?.[kind] ?? [kind === "web" ? "windows" : "tavluk"] };
}

export type TextLink = {
  start: number;
  end: number;
  text: string;
  kind: Exclude<Target, "refused"> | RepositoryLink;
  candidates: string[];
};

function stripPunctuation(text: string) {
  const pairs: Record<string, string> = { ")": "(", "]": "[", "}": "{" };
  const excess: Record<string, number> = {};
  for (const [close, open] of Object.entries(pairs)) {
    excess[close] = text.split(close).length - text.split(open).length;
  }
  let end = text.length;
  while (end) {
    const c = text[end - 1]!;
    if (pairs[c]) {
      const count = excess[c] ?? 0;
      if (count <= 0) break;
      excess[c] = count - 1;
    } else if (!webTrailing.test(c)) break;
    end--;
  }
  return text.slice(0, end);
}

// A closing bracket can be followed by prose or another Markdown link.
// Keep pairs inside the URL, including the brackets of IPv6 addresses.
function webEnd(text: string, start: number, afterScheme: number) {
  // Never split a possible username off its host and offer it as a link.
  const userInfo = /^[^\\/?#\s"'<>\x60「」『』【】（）〈〉《》“”‘’、。，！？；：…]*@/.exec(text.slice(afterScheme));
  const open = text[start - 1];
  let depth = 0;
  // A Japanese conjunction can separate two URLs without whitespace.
  const boundary = /([()[\]{}])|[\s"'<>\x60「」『』【】（）〈〉《》“”‘’、。，！？；：…]|(?<=[^\x00-\x7f])https?:\/\//gi;
  boundary.lastIndex = afterScheme + (userInfo?.[0].length ?? 0);
  for (let match; (match = boundary.exec(text));) {
    const bracket = match[1];
    if (!bracket) return match.index;
    if (bracket === open) depth++;
    else if (open && closingPairs[bracket] === open) {
      if (!depth) return match.index;
      depth--;
    }
  }
  return text.length;
}

function webTarget(text: string): string {
  const token = stripPunctuation(text);
  const start = token.indexOf("://") + 3;
  const authority = token.slice(start).split(/[\\/?#]/, 1)[0]!;
  // Leave the whole authority for classifyTarget to reject when it contains userinfo.
  if (authority.includes("@")) return token;
  const bare = start + authority.length === token.length;
  const firstDot = authority.indexOf(".");
  const lastDot = authority.lastIndexOf(".");
  const port = authority.indexOf(":", authority.indexOf("]") + 1);
  for (const { index } of authority.matchAll(/[a-z0-9\]](?=[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}])/giu)) {
    const end = index + 1;
    const afterPort = port !== -1 && end > port;
    // An ASCII suffix can be followed by prose and a local path. Preserve
    // mixed labels before the suffix, including mixed ASCII and CJK authority labels.
    const afterSuffix = firstDot !== -1 && end > firstDot;
    const prose = bare && afterSuffix && boundaries.afterHost.some(part => authority.startsWith(part, end));
    if (authority[index] === "]" || afterPort || (end > lastDot && (bare || afterSuffix)) || prose) {
      return stripPunctuation(token.slice(0, start + end));
    }
  }
  return token;
}

function pathText(prefix: string, next: string): string {
  const opener = closingPairs[next];
  if (opener) {
    let depth = 1;
    for (let i = prefix.length - 1; i >= 0; i--) {
      if (prefix[i] === opener) {
        if (--depth === 0) return prefix.slice(i + 1);
      } else if (prefix[i] === next) depth++;
    }
  }
  const tail = prefix.split(pathDelimiters).at(-1)!.trimStart();
  const value = tail.split(pathSeparators).at(-1)!.trimStart();
  // These punctuation marks can also be part of an absolute filename.
  const absolutePath = absoluteStart.exec(tail);
  if (absolutePath) {
    const start = absolutePath.index + absolutePath[0].length;
    if (start < tail.length - value.length) return tail.slice(start);
  }
  const anchor = /(?:^|\s)(?=[a-z]:[\\/]|[\\/]|~[\\/]|\.{1,2}[\\/]|file:)/i.exec(value);
  if (anchor) return value.slice(anchor.index + anchor[0].length);
  return value.split(": ").at(-1)!;
}

function pathCandidates(prefix: string, next: string): string[] {
  const path = pathText(prefix.replace(/^(?:[,;!?)\]}>]|\.(?!\.?[\\/]))+\s*/, ""), next);
  // A rejected UNC host must not turn into a local path by dropping the host.
  const unc = /^[\\/]{2}\S/.test(path);
  const rejected = unc && classifyTarget(path) === "refused";
  const skip = rejected ? /^\S*/.exec(path)![0].length : 0;
  const allowed = (index: number) => index === 0 || /[\s:=(\[{,;'"\x60<>|*@]|[^\x00-\x7f]/.test(prefix[index - 1]!);
  const base = prefix.length - path.length;
  const starts = allowed(base) || !/^(?:~[\\/]|\.{1,2}[\\/]|\/|\\\\)/.test(path) ? [0] : [];
  const labels = /^(?:[a-z][a-z0-9+.-]*:)+/i.exec(path);
  if (labels && classifyTarget(path) === "relative" && !/\s/.test(path)) {
    const rest = path.slice(labels[0].length);
    // Keep timestamps intact and leave explicit paths to the boundary scan.
    if (!/^\d+:/.test(rest) && !absolute.test(rest) && !/^\.{1,2}[\\/]/.test(rest)) {
      starts.push(labels[0].length);
    }
  }
  for (const match of path.matchAll(pathBoundary)) {
    if (match.index <= skip || (unc && pathSeparators.test(path[match.index - 1]!))) continue;
    if (allowed(base + match.index) || /^[a-z]:[\\/]/i.test(path.slice(match.index))) {
      starts.push(match.index);
    }
  }
  const kept = starts.length > 64 ? [starts[0]!, ...starts.slice(-63)] : starts;
  return kept.map(start => path.slice(start)).filter(value => {
    // A label before a path or log message is separate from a bare timestamped name.
    const label = scheme.exec(value);
    if (!label || absolute.test(value)) return true;
    const rest = value.slice(label[0].length);
    return !/\s/.test(rest) && !absolute.test(rest) && !/^\.{1,2}[\\/]/.test(rest);
  });
}

// Only recognize a complete relative token. In particular, never turn the
// tail of an absolute path or a URL into a request for a different file.
const repositoryPath = /(?<![^\s(\[{"'\x60<「『（【、。：])(?:[\p{L}\p{M}\p{N}_.-]+\/)*[\p{L}\p{M}\p{N}_.-]+\.[a-z0-9]+(?=$|[\s)\]}"'\x60>,;!?」』）】、。，：]|[.:](?![a-z0-9_]))/giu;

// Text offsets are UTF-16, end exclusive. Match complete URLs before looking
// for extensions so that a URL containing an image yields just one link.
export function findLinks(text: string, extensions?: Extensions): TextLink[] {
  if (text.length > maxLength) return [];
  const links: TextLink[] = [];
  let offset = 0;
  function add(end: number, options: string[]) {
    const candidates: string[] = [];
    let first: TextLink | undefined;
    for (const value of options) {
      const kind = classifyTarget(value);
      if (kind === "refused") continue;
      first ??= { start: end - value.length, end, text: value, kind, candidates };
      candidates.push(value);
    }
    if (first) links.push(first);
    offset = end;
  }
  function pathsUntil(stop: number) {
    // After a URL, a Japanese connective before an absolute image path
    // belongs to the sentence, not the directory.
    if (links.at(-1)?.kind === "web") {
      const prose = /^\p{Script=Hiragana}+(?=[a-z]:[\\/]|[\\/])/iu.exec(text.slice(offset, stop));
      if (prose) offset += prose[0].length;
    }
    function imagesUntil(end: number) {
      const start = offset;
      for (const match of text.slice(start, end).matchAll(extension)) {
        const at = start + match.index + match[0].length;
        const options = pathCandidates(text.slice(offset, at), text[at] ?? "");
        // A preceding document can also be part of an unquoted image name.
        // Keep both links clickable and try the longer spelling as a fallback.
        const previous = links.at(-1);
        if (previous?.kind === "text" && previous.end === offset && text[offset] === " " &&
            options.length && options.length < 64 && options[0] === text.slice(offset, at).trimStart() &&
            classifyTarget(options[0]) === "relative") {
          options.push(text.slice(previous.start, at));
        }
        add(at, options);
      }
    }
    const start = offset;
    const segment = text.slice(start, stop);
    const quotes = segment.matchAll(quotedText);
    let quoted = quotes.next().value;
    for (const match of segment.matchAll(repositoryPath)) {
      const path = match[0];
      if (!path.includes("/") && !(extensions && Object.hasOwn(extensions, path.slice(path.lastIndexOf(".") + 1).toLowerCase())) &&
          !/\.(?:html?|md|mdx|markdown|txt|toml|json|ya?ml)$/i.test(path)) continue;
      if (/\.(?:png|jpe?g|webp|gif)$/i.test(path) ||
          path.replace(/^\.\//, "").split("/").some(part => part.endsWith(".") || part.toLowerCase() === ".git")) continue;
      // Never split a quoted path at a space and open only part of it.
      while (quoted && quoted.index + quoted[0].length <= match.index) quoted = quotes.next().value;
      if (quoted && quoted.index < match.index &&
          (quoted.index + 1 !== match.index || quoted[0].length !== path.length + 2)) continue;
      const at = start + match.index;
      imagesUntil(at);
      offset = at + path.length;
      links.push({ start: at, end: offset, text: path, kind: "text", candidates: [path] });
    }
    imagesUntil(stop);
  }
  const targets = /(?<![a-z0-9+.-])(?:https?:\/\/|file:(?=[^\s"'<>\x60]))/gi;
  for (let match; (match = targets.exec(text));) {
    if (match.index < offset) continue;
    pathsUntil(match.index);
    if (/^file:/i.test(match[0])) {
      const rest = text.slice(match.index);
      const token = /^[^\s"'<>\x60]+/.exec(rest)![0];
      const image = /^[^\r\n"'<>\x60]*?\.(?:png|jpe?g|webp|gif)(?::\d+(?::\d+)?)?(?=$|[.:](?![\p{L}\d_])|[\s<>|\x60]|(?![\\/.:_])\p{P}|(?!\p{ASCII})\p{L})/iu.exec(rest);
      const url = image && !image[0].slice(token.length).includes("://") ? image[0] : stripPunctuation(token);
      add(match.index + url.length, [url]);
      continue;
    }
    targets.lastIndex = webEnd(text, match.index, targets.lastIndex);
    const url = webTarget(text.slice(match.index, targets.lastIndex));
    add(match.index + url.length, [url]);
  }
  pathsUntil(text.length);
  return links;
}

// OSC 8 provides a destination separately. Only accept a whole file path.
export function repositoryTarget(text: string, extensions?: Extensions) {
  if (classifyTarget(text) !== "relative") return false;
  const link = findLinks(text, extensions)[0];
  return link?.kind === "text" && link.text === text;
}

export function isCommitToken(token: string) {
  return token.length >= 4 && token.length <= 64 && !/[^a-f0-9]/i.test(token);
}

const commitBoundaries = /[()[\]{}<>,;!?"'`“”‘’「」『』【】（）〈〉《》]/u;
const commitPath = /[\\/:@%#~^&$=+_-]|\.(?=[\p{L}\p{N}])/u;
const japaneseLetter = String.raw`[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}${boundaries.prolongedSoundMark}]`;
const japaneseBefore = new RegExp(japaneseLetter + "$", "u");
const japaneseAfter = new RegExp("^" + japaneseLetter, "u");
const quotedText = new RegExp(
  String.raw`"[^"\r\n]*"|(?<!(?!${japaneseLetter})[\p{L}\p{N}_"\x60])'[^'\r\n]*'(?!(?!${japaneseLetter})[\p{L}\p{N}_])|\x60[^\x60\r\n]*\x60`, "gu"
);
const commitRange = /^([a-f0-9]{7,64})(\.{2,3})([a-f0-9]{7,64})$/i;
const diffIndex = /^[\t |\u2502]*index [a-f0-9]+(?:,[a-f0-9]+)*\.\.[a-f0-9]+(?: [0-7]{6})?[\t ]*$/gim;

export function findCommitLinks(text: string, links = findLinks(text)): TextLink[] {
  if (text.length > maxLength || /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(text)) return [];
  const protectedRanges: Pick<TextLink, "start" | "end">[] = [...links];
  for (const { 0: header, index } of text.matchAll(diffIndex)) {
    protectedRanges.push({ start: index, end: index + header.length });
  }
  for (const { 0: quoted, index } of text.matchAll(quotedText)) {
    if (/[\\/]|\.[\p{L}\p{N}]/u.test(quoted)) {
      protectedRanges.push({ start: index, end: index + quoted.length });
    }
  }

  const found: TextLink[] = [];
  function add(start: number, token: string) {
    const end = start + token.length;
    if (protectedRanges.some(link => link.start < end && start < link.end)) return;
    found.push({ start, end, text: token, kind: "commit", candidates: [token] });
  }

  for (const { 0: field, index } of text.matchAll(/(?:\\[^\S\r\n]|\S)+/gu)) {
    const range = commitRange.exec(field);
    if (range) {
      const [, first, dots, last] = range;
      add(index, first!);
      add(index + first!.length + dots!.length, last!);
      continue;
    }
    for (const { 0: part, index: offset } of field.matchAll(/[^、。，！？；：…]+/gu)) {
      const value = field.endsWith(":") && offset + part.length === field.length ? part.slice(0, -1) : part;
      if (commitPath.test(value)) {
        // Keep a path and its suffix together. A hyphen or percentage
        // in earlier prose need not suppress a later sentence.
        if (/[\\/:]|\.(?=\p{L})|(?<!\p{N})\.(?=\p{N})/u.test(value)) break;
        continue;
      }
      for (const { 0: token, index: start } of value.matchAll(/[a-f0-9]+/gi)) {
        if (!isCommitToken(token)) continue;
        const end = start + token.length;
        const before = start > 0 && !commitBoundaries.test(value[start - 1]!);
        const after = end < value.length && value[end] !== "." && !commitBoundaries.test(value[end]!);
        if ((before && !japaneseBefore.test(value.slice(Math.max(0, start - 2), start))) ||
            (after && !japaneseAfter.test(value.slice(end, end + 2)))) continue;
        const full = token.length === 40 || token.length === 64;
        if ((before || after) && !full &&
            (token.length < 7 || !/[a-f]/i.test(token) || /^\d+b$/i.test(token))) continue;
        add(index + offset + start, token);
      }
    }
  }
  return found;
}

export type Cell = { text: string; width: number };
export type CellLink = TextLink & { range: IBufferRange };

export type LinkHint = "copiedCommit" | "copiedPath" | "copiedLink" | "copyLinkHint" | "copySelectionHint" |
  "commitLinkHint" | "commitSelectionHint" | "fileLinkHint" | "fileSelectionHint";

const dragThreshold = 4;

export function bindLinks(terminal: Terminal, show: (target: string, hint?: LinkHint) => void,
                          open: (candidates: string[], row: number, osc: boolean, preview?: RepositoryLink) => void,
                          report: (error: unknown) => void, keymap: () => Keymap,
                          images?: { available(): boolean; at(x: number, y: number): boolean; choose(): void },
                          extensions?: () => Extensions) {
  type Hit = { candidates: string[]; row: number; osc: boolean; range: IBufferRange; preview?: RepositoryLink };
  type Hover = Hit & { viewportY: number; bufferType: Terminal["buffer"]["active"]["type"] };
  let hovered: Hover | undefined;
  type Press = { x: number; y: number; canceled: boolean };
  let pressed: { hit: Hover; guard: Press } | { hit?: undefined; guard: Press; graphic: string } | undefined;
  // The key for copying keeps copying selected text, except a part of an OSC 8 link:
  // only there do the selected cells and the target certainly belong together.
  const copiesTarget = ({ osc, range }: Hit) => {
    if (!terminal.hasSelection()) return true;
    const selected = terminal.getSelectionPosition();
    if (!osc || !selected) return false;
    // Selections count from 0 with an exclusive end, links from 1 inclusive.
    const cell = (x: number, y: number) => y * terminal.cols + x;
    return cell(selected.start.x, selected.start.y) >= cell(range.start.x - 1, range.start.y - 1) &&
      cell(selected.end.x, selected.end.y) <= cell(range.end.x, range.end.y - 1);
  };
  const describe = (hit: Hit, copied = false) => {
    const hint = copied ? (hit.preview === "commit" ? "copiedCommit" : hit.preview === "text" ? "copiedPath" : "copiedLink")
      : hit.preview === "commit" ? (copiesTarget(hit) ? "commitLinkHint" : "commitSelectionHint")
      : hit.preview === "text" ? (copiesTarget(hit) ? "fileLinkHint" : "fileSelectionHint")
      : copiesTarget(hit) ? "copyLinkHint" : "copySelectionHint";
    show(hit.candidates[0]!.slice(0, maxLength), hint);
  };
  const hover = (hit: Hit) => {
    const { viewportY, type } = terminal.buffer.active;
    hovered = { ...hit, viewportY, bufferType: type };
    describe(hit);
  };
  const leave = () => { hovered = undefined; show(""); };
  const currentScreen = (hit: Hover) => hit.viewportY === terminal.buffer.active.viewportY &&
    hit.bufferType === terminal.buffer.active.type;
  const render = terminal.onRender(() => {
    if (hovered && !currentScreen(hovered)) leave();
  });
  const selection = terminal.onSelectionChange(() => { if (hovered) describe(hovered); });
  const handler: ILinkHandler = {
    allowNonHttpProtocols: true,
    activate() {},
    hover(_, text, range) { hover({ candidates: [text], row: range.start.y, osc: true, range, preview: repositoryTarget(text, extensions?.()) ? "text" : undefined }); },
    leave,
  };
  terminal.options.linkHandler = handler;
  terminal.registerLinkProvider(linkProvider(terminal, {
    hover({ candidates, range, kind }) {
      hover({ candidates, row: range.start.y, osc: false, range, preview: kind === "commit" || kind === "text" ? kind : undefined });
    },
    leave, extensions,
  }));

  // Mouse-tracking programs may open the link themselves on mouse down.
  // Own both halves of a Ctrl+click while leaving ordinary clicks untouched.
  const element = terminal.element;
  const view = element?.ownerDocument?.defaultView;
  function sameRange(a: IBufferRange, b: IBufferRange) {
    return a.start.x === b.start.x && a.start.y === b.start.y && a.end.x === b.end.x && a.end.y === b.end.y;
  }
  function plainClick(event: MouseEvent) {
    return !event.shiftKey && !event.altKey && !event.metaKey && !terminal.hasSelection();
  }
  // xterm replaces the hover on a repaint, even when the target stays put.
  function sameTarget(start: Hover, hit: Hover) {
    return start.preview === hit.preview && start.osc === hit.osc && start.candidates[0] === hit.candidates[0] &&
      currentScreen(start) && currentScreen(hit) && sameRange(start.range, hit.range);
  }
  function canPreview(hit: Hover, event: MouseEvent) {
    return plainClick(event) &&
      currentScreen(hit) &&
      (hit.osc || linksOnLine(terminal, hit.row, extensions?.()).some(link =>
        link.kind === hit.preview && link.text === hit.candidates[0] && sameRange(link.range, hit.range)));
  }
  // A styled label without a destination is not evidence of an image.
  function graphicAt(event: MouseEvent) {
    const buffer = terminal.buffer.active;
    if (!images?.available() || buffer.type !== "alternate" || terminal.modes.mouseTrackingMode === "none" ||
        !plainClick(event)) return;
    const rect = element?.querySelector(".xterm-screen")?.getBoundingClientRect();
    if (!rect?.width || !rect.height) return;
    const x = Math.floor((event.clientX - rect.left) * terminal.cols / rect.width);
    const y = Math.floor((event.clientY - rect.top) * terminal.rows / rect.height);
    if (x < 0 || y < 0 || x >= terminal.cols || y >= terminal.rows) return;
    const row = buffer.viewportY + y;
    // A graphic covers cells that can be empty in the text buffer.
    if (!images.at(x, row)) return;
    // Hover can be absent during a repaint. Don't intercept a link underneath.
    if (linksOnLine(terminal, row + 1, extensions?.()).some(({ range: { start, end } }) =>
      (start.y < row + 1 || start.x <= x + 1) && (end.y > row + 1 || end.x >= x + 1))) return;
    return `${x},${y}`;
  }
  function dragged({ x, y }: Press, event: MouseEvent) {
    return Math.abs(event.clientX - x) >= dragThreshold || Math.abs(event.clientY - y) >= dragThreshold;
  }
  const down = (event: MouseEvent) => {
    pressed = undefined;
    const hit = hovered;
    if (event.button || !event.ctrlKey || (hit?.preview && !canPreview(hit, event))) return;
    const guard = { x: event.clientX, y: event.clientY, canceled: false };
    if (hit) pressed = { hit, guard };
    else {
      const graphic = graphicAt(event);
      if (!graphic) return;
      pressed = { graphic, guard };
    }
    event.stopImmediatePropagation();
    event.preventDefault();
    terminal.focus();
  };
  const move = (event: MouseEvent) => {
    const guard = pressed?.guard;
    if (!guard) return;
    if (!(event.buttons & 1)) pressed = undefined;
    else if (dragged(guard, event)) guard.canceled = true;
  };
  const blur = () => {
    if (pressed) pressed.guard.canceled = true;
  };
  const up = (event: MouseEvent) => {
    if (!pressed || event.button) return;
    const press = pressed;
    pressed = undefined;
    // The terminal did not get the down, so keep the up even after cancellation.
    event.stopImmediatePropagation();
    const { hit: start, guard } = press;
    if (!event.ctrlKey || guard.canceled || dragged(guard, event)) return;
    const hit = hovered;
    if (!start) {
      if (!hit && graphicAt(event) === press.graphic) images?.choose();
      return;
    }
    if (!hit) return;
    if (hit.preview) {
      if (sameTarget(start, hit) && canPreview(hit, event)) open(hit.candidates, hit.row, hit.osc, hit.preview);
    } else if (!start.preview && sameTarget(start, hit) &&
        start.candidates.length === hit.candidates.length &&
        start.candidates.every((value, i) => value === hit.candidates[i])) {
      open(hit.candidates, hit.row, hit.osc);
    }
  };
  const key = (event: KeyboardEvent) => {
    const hit = hovered;
    if (!hit || keymap().owner(keyName(event)) !== "copy" || !copiesTarget(hit)) return;
    event.stopImmediatePropagation();
    event.preventDefault();
    // A held key must not replace the selection that its first press copied.
    if (event.repeat) return;
    void ipc.copy(hit.candidates[0]!).then(() => {
      if (!hovered || !copiesTarget(hovered)) return;
      if (hit.preview ? sameTarget(hit, hovered) : hovered === hit) describe(hovered, true);
    }, report);
  };
  element?.addEventListener("keydown", key, true);
  element?.addEventListener("mousedown", down, true);
  element?.addEventListener("mouseup", up, true);
  view?.addEventListener("mousemove", move, true);
  view?.addEventListener("blur", blur);
  return () => {
    render.dispose();
    selection.dispose();
    element?.removeEventListener("keydown", key, true);
    element?.removeEventListener("mousedown", down, true);
    element?.removeEventListener("mouseup", up, true);
    view?.removeEventListener("mousemove", move, true);
    view?.removeEventListener("blur", blur);
  };
}

export function cellLinks(rows: readonly Cell[][], firstRow: number, extensions?: Extensions): CellLink[] {
  let text = "";
  const positions: { x: number; y: number; width: number }[] = [];
  for (const [index, row] of rows.entries()) {
    let x = 1;
    for (const { text: chars, width } of row) {
      if (!width) continue;
      const value = chars || " ";
      if (text.length + value.length > maxLength) return [];
      for (let i = 0; i < value.length; i++) positions.push({ x, y: firstRow + index, width });
      text += value;
      x += width;
    }
  }
  const links = findLinks(text, extensions);
  return [...links, ...findCommitLinks(text, links)].sort((a, b) => a.start - b.start).map(link => {
    const start = positions[link.start]!;
    const end = positions[link.end - 1]!;
    return {
      ...link,
      range: { start: { x: start.x, y: start.y }, end: { x: end.x + end.width - 1, y: end.y } },
    };
  });
}

export function linksOnLine(terminal: Terminal, line: number, extensions?: Extensions): CellLink[] {
  const buffer = terminal.buffer.active;
  let first = line - 1;
  while (first > 0 && buffer.getLine(first)?.isWrapped) {
    first--;
    if ((line - first) * terminal.cols > maxLength) return [];
  }
  const rows: Cell[][] = [];
  for (let y = first; y < buffer.length; y++) {
    const row = buffer.getLine(y);
    if (!row || (y > first && !row.isWrapped)) break;
    if ((y - first + 1) * terminal.cols > maxLength) return [];
    const cells: Cell[] = [];
    for (let x = 0; x < row.length; x++) {
      const cell = row.getCell(x);
      if (!cell || !cell.getWidth()) continue;
      // A wide grapheme may have moved to the next line with an empty
      // cell left at the right margin. A real space has getChars() == " ".
      if (x === row.length - 1 && !cell.getChars() && buffer.getLine(y + 1)?.isWrapped) continue;
      cells.push({ text: cell.getChars(), width: cell.getWidth() });
    }
    rows.push(cells);
  }
  const links = cellLinks(rows, first + 1, extensions);
  // With its workspace disabled Codex prints a bold label, then " (path)".
  // Only replace a filename link when it is the entire bold label.
  if (buffer.type === "alternate") {
    for (let i = 0; i < links.length; i++) {
      const link = links[i]!;
      if (link.kind !== "text") continue;
      const { start, end } = link.range;
      if (start.y !== end.y) continue;
      const row = buffer.getLine(start.y - 1)!;
      const left = start.x - 1;
      if (left < 3 || row.getCell(left - 1)?.getChars() !== "(" || row.getCell(end.x)?.getChars() !== ")" ||
          row.getCell(left - 2)?.getChars().trim()) continue;
      let x = left - 2;
      while (x > 0 && row.getCell(x - 1)?.isBold()) x--;
      if (x === left - 2) continue;
      const previous = links[i - 1];
      if (previous && previous.range.end.y === start.y && previous.range.end.x > x) {
        if (previous.kind !== "text" || previous.range.start.y !== start.y ||
            previous.range.start.x !== x + 1 || previous.range.end.x !== left - 2) continue;
        links.splice(i - 1, 1);
        i--;
      }
      start.x = x + 1;
    }
  }
  return links.filter(({ range }) =>
    range.start.y <= line && line <= range.end.y
  );
}

export function linkProvider(terminal: Terminal, handlers: {
  extensions?(): Extensions;
  hover?(link: CellLink, event: MouseEvent): void;
  leave?(): void;
}): ILinkProvider {
  return {
    provideLinks(line, callback) {
      callback(linksOnLine(terminal, line, handlers.extensions?.()).map(link => ({
        range: link.range,
        text: link.text,
        activate() {},
        hover(event) { handlers.hover?.(link, event); },
        leave() { handlers.leave?.(); },
      })));
    },
  };
}
