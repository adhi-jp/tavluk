import { ipc, type Details, type Key, type Total } from "./ipc";

import { isLocalizedText, messages, type DisplayText, type Locale, type LocalizedText } from "./language";
import { stage, type Profiling } from "./profiling.svelte";

const HEADER = 13;
const RETRY_MS = 100;
const decoder = new TextDecoder("utf-8", { fatal: true });

export type Message = { title?: string; text: string; answer?: boolean };
export type SessionEvent = Details | { cwd: string } | { prompt: string } | { notice: Message };
type Frame = { key: Key } & (
  | { kind: "output"; bytes: Uint8Array }
  | { kind: "exit"; code: number }
  | { kind: "event"; value: SessionEvent }
);

class StreamFailure extends Error {
  constructor(message: string, readonly translations: LocalizedText) {
    super(message);
  }
}

export function decode(buffer: ArrayBuffer, locale: Locale = "ja") {
  const view = new DataView(buffer);
  const u32 = (offset: number) => view.getUint32(offset, true);
  const batch = u32(0);
  const frames: Frame[] = [];
  let offset = 4;
  while (offset < buffer.byteLength) {
    const key = { id: u32(offset), generation: u32(offset + 4) };
    const kind = view.getUint8(offset + 8);
    const length = u32(offset + 9);
    offset += HEADER;
    const bytes = new Uint8Array(buffer, offset, length);
    offset += length;
    if (kind === 0) frames.push({ key, kind: "output", bytes });
    else if (kind === 1 && length === 4) frames.push({ key, kind: "exit", code: u32(offset - 4) });
    else if (kind === 2) frames.push({ key, kind: "event", value: JSON.parse(decoder.decode(bytes)) });
    else {
      const name = Error.prototype.name;
      throw new StreamFailure(messages[locale].invalidTerminalData, {
        en: `${name}: ${messages.en.invalidTerminalData}`,
        ja: `${name}: ${messages.ja.invalidTerminalData}`,
      });
    }
  }
  return { batch, frames };
}

export interface Receiver {
  key: Key;
  write(bytes: Uint8Array, done: () => void): void;
  event(value: SessionEvent): void;
  exit(code: number): void;
}

export class Stream {
  private last = 0;
  private totals = new Map<number, Total>();
  private stopped = false;

  constructor(
    private readonly epoch: number,
    private readonly receiver: (id: number) => Receiver | undefined,
    private readonly channel: Pick<typeof ipc, "poll" | "ack"> = ipc,
    private readonly locale: () => Locale = () => "ja",
    private readonly profiling?: Profiling,
  ) {}

  forget(id: number) {
    this.totals.delete(id);
  }

  stop() {
    this.stopped = true;
  }

  async run(report: (message: DisplayText) => void) {
    while (!this.stopped) {
      try {
        await this.poll();
        report("");
      } catch (error) {
        report(error instanceof StreamFailure ? error.translations : String(error));
        await new Promise(resolve => setTimeout(resolve, RETRY_MS));
      }
    }
  }

  async poll() {
    const totals = Array.from(this.totals.values());
    let buffer: ArrayBuffer;
    try {
      buffer = await this.channel.poll(this.epoch, this.last, totals);
    } catch (error) {
      if (isLocalizedText(error)) throw new StreamFailure(error[this.locale()], error);
      throw error;
    }
    if (this.stopped) return;
    const { batch, frames } = decode(buffer, this.locale());
    for (const frame of frames) {
      const key = frame.key;
      const tab = this.receiver(key.id);
      if (!tab || tab.key.generation !== key.generation) continue;
      if (frame.kind === "exit") tab.exit(frame.code);
      else if (frame.kind === "event") tab.event(frame.value);
      else {
        const length = frame.bytes.byteLength;
        const trace = this.profiling?.timeline;
        const started = trace && performance.now();
        trace?.record(stage.output, length);
        tab.write(frame.bytes, () => {
          if (this.stopped || this.receiver(key.id) !== tab) return;
          const bytes = (this.totals.get(key.id)?.bytes ?? 0) + length;
          const total = { key, bytes };
          this.totals.set(key.id, total);
          // A lost acknowledgement is repeated with the next poll.
          const sent = this.channel.ack(this.epoch, [total]);
          if (trace) {
            trace.record(stage.write, length, started);
            const at = performance.now();
            void sent.then(() => trace.record(stage.ack, length, at), () => trace.record(stage.ack, 0, at));
          } else void sent.catch(() => {});
        });
      }
    }
    this.last = batch;
  }
}
