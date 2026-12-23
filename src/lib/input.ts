import type { Key } from "./ipc";

const RETRY_MS = 8;
// Keep each IPC message small enough for other tabs to remain responsive.
const CHUNK = 64 * 1024;
const encoder = new TextEncoder();
type Send = (epoch: number, key: Key, data: string | number[], reply: boolean, remaining?: number) => Promise<boolean>;
type Item = { data: string | number[] | Promise<string>; reply: boolean };

export class InputQueue {
  private items: Item[] = [];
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
    if (!this.sending && this.items.length) void this.drain();
  }

  push(data: Item["data"], reply = false) {
    if (this.stopped) return;
    const last = this.items.at(-1);
    if (last && last.reply === reply && typeof last.data === "string" && typeof data === "string") {
      last.data += data;
    } else {
      this.items.push({ data, reply });
    }
    if (this.ready && !this.sending) void this.drain();
  }

  stop() {
    this.stopped = true;
    this.items = [];
  }

  private async drain() {
    this.sending = true;
    while (!this.stopped && this.items.length) {
      const item = this.items.shift()!;
      try {
        // Reserve the paste's position while the clipboard read is in flight.
        const data = item.data instanceof Promise ? await item.data : item.data;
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
