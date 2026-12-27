import type { Key } from "./ipc";

const RETRY_MS = 8;
// Keep each IPC message small enough for other tabs to remain responsive.
const CHUNK = 64 * 1024;
const encoder = new TextEncoder();
type Send = (epoch: number, key: Key, data: string | number[], reply: boolean, remaining?: number) => Promise<boolean>;
// Gives the text to send, or undefined to send nothing.
type Paste = () => Promise<string | undefined>;
type Item = { data: string | number[]; reply: boolean; paste?: Paste };

export class InputQueue {
  private items: Item[] = [];
  private deciding?: Item;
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

  push(data: Item["data"], reply = false) {
    if (this.stopped) return;
    // The shell may ask for a cursor report before it prints its first prompt.
    const queue = !reply && this.held ? this.held : this.items;
    const last = queue.at(-1);
    if (last && !last.paste && last.reply === reply && typeof last.data === "string" && typeof data === "string") {
      last.data += data;
    } else {
      queue.push({ data, reply });
    }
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
    if (this.deciding !== first) void this.decide(first, first.paste);
    // Keys wait behind the paste. The program can need a reply of the terminal before it goes on.
    const reply = this.items.findIndex(item => item.reply);
    return reply < 0 ? undefined : this.items.splice(reply, 1)[0];
  }

  private async decide(item: Item, paste: Paste) {
    this.deciding = item;
    let text: string | undefined;
    try {
      text = await paste();
    } catch (error) {
      if (!this.stopped) this.report(error);
    }
    if (text === undefined) {
      // An Enter meant for the paste must not run what already stands in the command line.
      this.items = this.items.filter(item => item.reply);
    } else {
      item.data = text;
      item.paste = undefined;
    }
    this.wake();
  }

  private async drain() {
    this.sending = true;
    for (let item; !this.stopped && (item = this.next());) {
      try {
        const { data } = item;
        if (typeof data === "string" && data.length > CHUNK && !item.reply) {
          let remaining = encoder.encode(data).length;
          for (let offset = 0; !this.stopped && offset < data.length;) {
            let end = Math.min(offset + CHUNK, data.length);
            if (end < data.length && /[\uD800-\uDBFF]/.test(data[end - 1]!)) end--;
            const part = data.slice(offset, end);
            remaining -= encoder.encode(part).length;
            await this.transmit(part, false, remaining);
            offset = end;
          }
        } else if (data.length) {
          await this.transmit(data, item.reply);
        }
      } catch (error) {
        if (!this.stopped) this.report(error);
      }
    }
    this.sending = false;
  }

  private async transmit(data: string | number[], reply: boolean, remaining = 0) {
    while (!this.stopped) {
      if (await this.send(this.epoch, this.key, data, reply, remaining)) return;
      await new Promise(resolve => setTimeout(resolve, RETRY_MS));
    }
  }
}
