import { Terminal, type ITerminalOptions, type IDisposable } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { ImageAddon } from "@xterm/addon-image";
import { UnicodeGraphemesAddon } from "@xterm/addon-unicode-graphemes";
import { WebglAddon } from "@xterm/addon-webgl";
import { ipc, type Size } from "./ipc";
import type { InputQueue } from "./input";
import { defaults, terminalOptions, type Font } from "./settings";
import { keyName, terminalAction, type Keymap } from "./keys";

export const options: ITerminalOptions = {
  allowProposedApi: true,
  ...terminalOptions(defaults),
  rescaleOverlappingGlyphs: true,
  theme: { background: "#10161d", foreground: "#d9e1e8", cursor: "#f4f6f8" },
  // xterm enables ConPTY reflow at build 21376. The bundled host never repaints.
  windowsPty: { backend: "conpty", buildNumber: 21376 },
  reflowCursorLine: true,
  windowOptions: { getWinSizeChars: true, getWinSizePixels: true, getCellSizePixels: true },
  vtExtensions: { kittyKeyboard: false },
  linkHandler: { allowNonHttpProtocols: true, activate() {} },
};

export function createTerminal() {
  const terminal = new Terminal(options);
  terminal.loadAddon(new UnicodeGraphemesAddon());
  terminal.unicode.activeVersion = "15-graphemes";
  return terminal;
}

// In this xterm release onUserInput fires immediately before onData for keys,
// composition, paste and mouse events. The public onData omits that flag.
type InputSource = {
  _core: { coreService: { onUserInput(listener: () => void): IDisposable } };
};

export type AskPaste = (text: string, runs: boolean) => Promise<boolean>;
type ObserveKey = (event: KeyboardEvent) => (() => void) | undefined;

export function bindInput(terminal: Terminal, input: InputQueue, error: (reason: unknown) => void,
                          ask: AskPaste, host: EventTarget, keymap: () => Keymap, observeKey?: ObserveKey) {
  let user = false;
  let capture: string | undefined;
  const source = terminal as unknown as InputSource;
  // xterm fires onKey immediately before the corresponding user data.
  let observed: { key: string; accepted: () => void } | undefined;
  if (observeKey) terminal.onKey(({ key, domEvent }) => {
    const accepted = observeKey(domEvent);
    observed = accepted && { key, accepted };
    if (observed) queueMicrotask(() => { observed = undefined; });
  });
  source._core.coreService.onUserInput(() => { user = true; });
  terminal.onData(data => {
    const reply = !user;
    user = false;
    const accepted = !reply && observed?.key === data ? observed.accepted : undefined;
    observed = undefined;
    if (capture !== undefined) capture += data;
    else input.push(data, reply, !reply && data === "\r", accepted);
  });
  terminal.onBinary(data => input.push(Array.from(data, c => c.charCodeAt(0))));
  let selection = 0;
  let copying: { version: number; write?: Promise<void> } | undefined;
  terminal.onSelectionChange(() => { selection++; });
  const copy = async (text: string, version = selection) => {
    // Another tab or a link may have queued a write between two copies of the same selection.
    if (copying?.version === version && copying.write === ipc.pendingCopy) return;
    const write = ipc.copy(text);
    const request = { version, write: ipc.pendingCopy };
    if (selection === version) copying = request;
    try {
      await write;
      if (copying === request && selection === version) terminal.clearSelection();
    } catch (reason) {
      error(reason);
    } finally {
      if (copying === request) copying = undefined;
    }
  };
  const paste = (withoutText: string, askAlways: boolean) => {
    const read = ipc.paste();
    // The queue reports a failure when the turn of this paste comes.
    read.catch(() => {});
    input.paste(async () => {
      const text = await read;
      if (!text) return { data: withoutText };
      const runs = () => !terminal.modes.bracketedPasteMode;
      if (/[\r\n]/.test(text)) {
        const warned = runs();
        if ((warned || askAlways) && !await ask(text, warned)) return undefined;
        // The program can turn bracketed paste off while the question is open.
        if (!warned && runs() && !await ask(text, true)) return undefined;
      }
      // Let xterm do newline conversion, escaping and bracketed paste framing.
      const bracketed = terminal.modes.bracketedPasteMode && !terminal.options.ignoreBracketedPasteMode;
      capture = "";
      try {
        terminal.paste(text);
        return { data: capture, bracketed };
      } finally {
        capture = undefined;
      }
    });
  };
  // The key that copied is still held down: its repeats must not interrupt the program.
  let copiedBy: string | undefined;
  terminal.attachCustomKeyEventHandler(event => {
    if (event.type !== "keydown") {
      if (event.type === "keyup" && event.code === copiedBy) copiedBy = undefined;
      return true;
    }
    if (copiedBy && event.code === copiedBy) {
      if (event.repeat) {
        event.preventDefault();
        return false;
      }
      copiedBy = undefined;
    }
    const name = keyName(event);
    // A fresh Ctrl+C can interrupt even while the clipboard is still busy.
    if (name === "Ctrl+C" && copying?.version === selection) {
      terminal.clearSelection();
      return true;
    }
    const action = terminalAction(keymap(), name, terminal.hasSelection());
    // Windows treats Ctrl+Alt as AltGr and xterm would discard this chord.
    const image = !action && name === "Ctrl+Alt+V";
    // Without an action the program gets this key, but the browser would paste.
    if (action || image || name === "Ctrl+Shift+V") event.preventDefault();
    if (action === "line_break") input.push("\n");
    if (action === "copy" && terminal.hasSelection()) {
      void copy(terminal.getSelection());
      copiedBy = event.code || undefined;
    }
    if (action === "paste") paste("\x16", false);
    if (action === "paste_text") paste("", false);
    if (image) input.push("\x1b\x16");
    return !action && !image;
  });
  // Shift+Insert, for example. xterm would send the text without a question.
  host.addEventListener("paste", event => {
    event.stopPropagation();
    event.preventDefault();
    paste("", false);
  }, true);

  // The program can change its mouse mode or the selection before the release.
  let click: { selected?: string; version: number } | undefined;
  // Count a drag before mouseup, but only if the link handler let the press reach xterm.
  terminal.element?.addEventListener("mousedown", event => {
    if (event.button === 0) selection++;
  });
  host.addEventListener("mousedown", e => {
    const event = e as MouseEvent;
    if (event.button !== 2) return;
    const selected = terminal.hasSelection() ? terminal.getSelection() : undefined;
    const owned = event.shiftKey || selected !== undefined || terminal.modes.mouseTrackingMode === "none";
    click = owned ? { selected, version: selection } : undefined;
    if (!owned) return;
    event.stopPropagation();
    event.preventDefault();
  }, true);
  host.addEventListener("contextmenu", e => {
    // The menu key sends button 0.
    if ((e as MouseEvent).button !== 2 || !click) return;
    const { selected, version } = click;
    click = undefined;
    e.stopPropagation();
    e.preventDefault();
    if (selected === undefined) paste("", true);
    else void copy(selected, version);
    terminal.focus();
  }, true);
}

// In addon-image beta.335 the Kitty handler rounds a placement to whole
// pixels, then ImageStorage rounds it *up* to whole cells. At 125% zoom,
// 3 rows of 17.6 px become 53 px and then 4 rows, scrolling a full screen.
// Trim only the rounding excess before the addon writes to the buffer.
function fitGraphics(terminal: Terminal, images: ImageAddon) {
  type Raster = ImageBitmap | HTMLCanvasElement;
  type Storage = { addImage(image: Raster, options: unknown): number };
  const { _storage } = images as unknown as { _storage: Storage };
  const add = _storage.addImage.bind(_storage);
  const fit = (pixels: number, cell: number) => {
    const span = Math.round(pixels / cell) * cell;
    return span >= 1 && pixels > span && pixels - span <= 0.5 ? Math.floor(span) : pixels;
  };
  _storage.addImage = (image, options) => {
    const cell = terminal.dimensions?.css.cell;
    if (!cell) return add(image, options);
    const width = fit(image.width, cell.width);
    const height = fit(image.height, cell.height);
    if (width === image.width && height === image.height) return add(image, options);
    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext("2d");
    if (!context) return add(image, options);
    context.drawImage(image, 0, 0);
    if ("close" in image) image.close();
    return add(canvas, options);
  };
}

// The addon leaves tiles behind to draw placeholders for evicted images.
// Moving or deleting a thumbnail should reveal the underlying text.
function clearPlacement(terminal: Terminal, storageId: number) {
  type Line = { getExtended(x: number): { payload?: { imageId: number } } };
  const buffer = terminal.buffer.active;
  let first = terminal.rows;
  let last = -1;
  for (let row = 0; row < terminal.rows; row++) {
    const line = buffer.getLine(buffer.baseY + row) as unknown as Line | undefined;
    if (!line) continue;
    for (let x = 0; x < terminal.cols; x++) {
      const attrs = line.getExtended(x);
      if (attrs?.payload?.imageId !== storageId) continue;
      attrs.payload = undefined;
      first = Math.min(first, row);
      last = row;
    }
  }
  if (last >= first) terminal.refresh(first, last);
}

// Codex moves a thumbnail with d=i followed by a=p. In addon-image beta.335
// d=i also frees the encoded image, as if Codex had sent d=I. Let the addon
// remove the placement and clean up pending chunks, then restore only the data.
function preserveKittyImageData(terminal: Terminal, images: ImageAddon) {
  type KittyHandler = {
    _kittyStorage: {
      kittyIdToStorageId: ReadonlyMap<number, number>;
      getImage(id: number): unknown;
      storeImage(id: number, image: unknown): number;
    };
    _handleDelete(command: { deleteSelector?: string; id?: number }): boolean;
  };
  const { _handlers } = images as unknown as { _handlers: Map<string, KittyHandler> };
  const kitty = _handlers.get("kitty");
  if (!kitty) return;
  const storage = kitty._kittyStorage;
  const remove = kitty._handleDelete.bind(kitty);
  kitty._handleDelete = command => {
    const { id, deleteSelector } = command;
    if (id === undefined || (deleteSelector !== "i" && deleteSelector !== "I")) return remove(command);
    const image = deleteSelector === "i" ? storage.getImage(id) : undefined;
    const placement = storage.kittyIdToStorageId.get(id);
    const result = remove(command);
    if (image) storage.storeImage(id, image);
    if (placement !== undefined) clearPlacement(terminal, placement);
    return result;
  };
}

export class Display {
  readonly terminal = createTerminal();
  // Codex sends PNG data in Kitty graphics commands. This works in WSL
  // even when the pseudoterminal reports a pixel size of zero.
  readonly images = new ImageAddon({
    enableSizeReports: false, sixelSupport: false, iipSupport: false, kittySupport: true,
    pixelLimit: 4 * 1024 * 1024, kittySizeLimit: 8 * 1024 * 1024, storageLimit: 32,
  });
  private fit = new FitAddon();
  private gpu?: WebglAddon;
  private fallback = false;
  private observer: ResizeObserver;
  private visible = false;

  constructor(private readonly host: HTMLElement, input: InputQueue,
              resize: (size: Size) => void, error: (reason: unknown) => void, ask: AskPaste,
              keymap: () => Keymap, font = defaults, observeKey?: ObserveKey) {
    this.terminal.options = terminalOptions(font);
    this.terminal.loadAddon(this.fit);
    this.terminal.open(host);
    bindInput(this.terminal, input, error, ask, host, keymap, observeKey);
    // Keep the image store with the terminal when switching renderers.
    this.terminal.loadAddon(this.images);
    fitGraphics(this.terminal, this.images);
    preserveKittyImageData(this.terminal, this.images);
    if (getComputedStyle(host).visibility === "visible") this.loadRenderer();
    this.measure();
    this.terminal.onResize(resize);
    this.observer = new ResizeObserver(() => {
      if (this.visible) this.measure();
    });
    this.observer.observe(host);
  }

  configure(font: Font) {
    const options = terminalOptions(font);
    // xterm discards history immediately when scrollback shrinks.
    options.scrollback = Math.max(options.scrollback, this.terminal.options.scrollback ?? 0);
    this.terminal.options = options;
    // A hidden tab uses a different renderer. Fit once show() restores it.
    if (this.visible) this.measure();
  }

  private measure() {
    if (this.host.clientWidth && this.host.clientHeight) this.fit.fit();
  }

  show(visible: boolean) {
    this.visible = visible;
    if (!visible) {
      this.terminal.blur();
      this.gpu?.dispose();
      this.gpu = undefined;
      return;
    }
    this.loadRenderer();
    this.measure();
  }

  private loadRenderer() {
    if (!this.gpu && !this.fallback) {
      try {
        const gpu = this.gpu = new WebglAddon();
        gpu.onContextLoss(() => {
          this.fallback = true;
          gpu.dispose();
          this.gpu = undefined;
          if (this.visible) this.measure();
        });
        this.terminal.loadAddon(gpu);
      } catch {
        this.fallback = true;
        this.gpu?.dispose();
        this.gpu = undefined;
      }
    }
  }

  dispose() {
    this.observer.disconnect();
    this.terminal.dispose();
  }
}
