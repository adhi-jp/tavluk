import type { Key } from "./ipc";

const RETRY_MS = 8;
// Keep each IPC message small enough for other tabs to remain responsive.
const CHUNK = 64 * 1024;
const encoder = new TextEncoder();
type Send = (epoch: number, key: Key, data: string | number[], reply: boolean, remaining?: number,
             bracketedPaste?: boolean, explicitEnter?: true) => Promise<boolean>;
// Gives xterm's output and its effective paste mode, or undefined to send nothing.
type PastedText = { data: string; bracketed?: boolean };
type Paste = () => Promise<PastedText | undefined>;
type Item = {
  data: string | number[]; reply: boolean; paste?: Paste; bracketedPaste?: boolean; explicitEnter?: true;
  accepted?: { end: number; run: () => void }[];
};

export class InputQueue {
  private items: Item[] = [];
  private deciding = false;
  private held?: Item[];

  waitForPrompt() {
    this.held = [];
  }

  release(command?: string) {
    const held = this.held;
    this.held = undefined;
    if (command) this.push(command + "\r");
    this.items.push(...held ?? []);
    this.wake();
  }
  private sending = false;
  private stopped = false;

  constructor(
    private readonly epoch: number,
    private readonly key: Key,
    private readonly send: Send,
    private readonly report: (error: unknown) => void,
    private ready = true,
  ) {}

  start() {
    this.ready = true;
    this.wake();
  }

  push(data: Item["data"], reply = false, explicitEnter = false, onAccepted?: () => void) {
    if (this.stopped) return;
    // The shell may ask for a cursor report before it prints its first prompt.
    const queue = !reply && this.held ? this.held : this.items;
    let last = queue.at(-1);
    const enter = !reply && data === "\r" && explicitEnter ? true : undefined;
    if (last && !last.paste && last.bracketedPaste === undefined && last.reply === reply &&
        typeof last.data === "string" && typeof data === "string") {
      last.data += data;
      last.explicitEnter = enter;
    } else {
      last = { data, reply, explicitEnter: enter };
      queue.push(last);
    }
    // Track the end of each observed key without changing packet boundaries or Enter marks.
    if (onAccepted) (last.accepted ??= []).push({ end: last.data.length, run: onAccepted });
    this.wake();
  }

  // Decided when its turn comes: until then the program can change how it takes a paste.
  paste(paste: Paste) {
    if (this.stopped) return;
    (this.held ?? this.items).push({ data: "", reply: false, paste });
    this.wake();
  }

  stop() {
    const dropped = !!this.held?.length || this.items.some(item => !item.reply);
    this.stopped = true;
    this.held = undefined;
    this.items = [];
    return dropped;
  }

  private wake() {
    if (this.ready && !this.sending) void this.drain();
  }

  private next() {
    const first = this.items[0];
    if (!first?.paste) return this.items.shift();
    if (!this.deciding) void this.decide(first, first.paste);
    // Keys wait behind the paste. The program can need a reply of the terminal before it goes on.
    const reply = this.items.findIndex(item => item.reply);
    return reply < 0 ? undefined : this.items.splice(reply, 1)[0];
  }

  private async decide(item: Item, paste: Paste) {
    this.deciding = true;
    let result: PastedText | undefined;
    try {
      result = await paste();
    } catch (error) {
      if (!this.stopped) this.report(error);
    }
    this.deciding = false;
    if (result === undefined) {
      // An Enter meant for the paste must not run what already stands in the command line.
      this.items = this.items.filter(item => item.reply);
    } else {
      const { data, bracketed } = result;
      item.data = data;
      const start = "\x1b[200~";
      const end = "\x1b[201~";
      // A decided paste remains separate from keystrokes, even without framing.
      item.bracketedPaste = !!bracketed && data.startsWith(start) && data.endsWith(end) &&
        !data.slice(start.length, -end.length).includes("\x1b");
      item.paste = undefined;
    }
    this.wake();
  }

  private async drain() {
    this.sending = true;
    for (let item; !this.stopped && (item = this.next());) {
      try {
        const { data, accepted } = item;
        if (typeof data === "string" && data.length > CHUNK && !item.reply) {
          let remaining = encoder.encode(data).length;
          let next = 0;
          for (let offset = 0; !this.stopped && offset < data.length;) {
            let end = Math.min(offset + CHUNK, data.length);
            if (end < data.length && /[\uD800-\uDBFF]/.test(data[end - 1]!)) end--;
            const part = data.slice(offset, end);
            remaining -= encoder.encode(part).length;
            await this.transmit(part, false, remaining, item.bracketedPaste);
            while (!this.stopped && accepted && next < accepted.length && accepted[next]!.end <= end) {
              accepted[next++]!.run();
            }
            offset = end;
          }
        } else if (data.length) {
          await this.transmit(data, item.reply, 0, item.bracketedPaste, item.explicitEnter);
          if (!this.stopped && accepted) for (const action of accepted) action.run();
        }
      } catch (error) {
        if (!this.stopped) this.report(error);
      }
    }
    this.sending = false;
  }

  private async transmit(data: string | number[], reply: boolean, remaining: number,
                         bracketedPaste?: boolean, explicitEnter?: true) {
    while (!this.stopped) {
      const packet = [this.epoch, this.key, data, reply, remaining] as const;
      const accepted = explicitEnter ? this.send(...packet, undefined, true) :
        bracketedPaste ? this.send(...packet, true) : this.send(...packet);
      if (await accepted) return;
      await new Promise(resolve => setTimeout(resolve, RETRY_MS));
    }
  }
}
