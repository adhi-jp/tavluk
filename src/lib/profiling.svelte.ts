import { ipc } from "./ipc";

const capacity = 16_384;
const width = 4;
const maximum = 0xffff_ffff;

export const stage = { output: 11, write: 12, ack: 13, frame: 14, notice: 15 } as const;
type Stage = (typeof stage)[keyof typeof stage];
export type MeasurementPage = { rows: number[][]; lost: number };

// Frame opportunities, never a claim that an individual write was painted.
export class Timeline {
  private data = new Uint32Array(width * capacity);
  private next = 0;
  private length = 0;
  private lost = 0;
  private start = performance.now();
  private frame = 0;
  private lastFrame = this.start;

  constructor() {
    this.frame = requestAnimationFrame(this.sampleFrame);
  }

  private sampleFrame = () => {
    const now = performance.now();
    this.record(stage.frame, 1, this.lastFrame);
    this.lastFrame = now;
    this.frame = requestAnimationFrame(this.sampleFrame);
  };

  record(code: Stage, count: number, since?: number) {
    if (!this.data.length) return;
    const now = performance.now();
    const i = this.next * width;
    this.data[i] = Math.min(maximum, now - this.start);
    this.data[i + 1] = code;
    this.data[i + 2] = Math.min(maximum, count);
    this.data[i + 3] = since === undefined ? 0 : Math.min(maximum, Math.round((now - since) * 1000));
    this.next = (this.next + 1) % capacity;
    if (this.length < capacity) this.length++;
    else this.lost = Math.min(maximum, this.lost + 1);
  }

  snapshot(): MeasurementPage {
    const rows: number[][] = [];
    for (let left = this.length; left > 0; left--) {
      const index = ((this.next + capacity - left) % capacity) * width;
      rows.push(Array.from(this.data.subarray(index, index + width)));
    }
    return { rows, lost: this.lost };
  }

  clear() {
    cancelAnimationFrame(this.frame);
    this.data.fill(0);
    this.data = new Uint32Array(0);
    this.length = this.lost = 0;
  }
}

export class Profiling {
  session = $state(0);
  busy = $state(false);
  saved = $state(false);
  error = $state("");
  timeline?: Timeline;
  private closed = false;

  async toggle(epoch: number) {
    if (this.busy || this.closed) return;
    this.busy = true;
    this.error = "";
    this.saved = false;
    try {
      const session = await ipc.setProfiling(epoch, !this.session);
      if (this.closed) return;
      this.timeline?.clear();
      this.timeline = session ? new Timeline() : undefined;
      this.session = session;
    } catch (e) { this.error = String(e); }
    finally { this.busy = false; }
  }

  async save() {
    if (this.busy || this.closed || !this.timeline) return;
    this.busy = true;
    this.error = "";
    this.saved = false;
    try { this.saved = await ipc.saveProfile(this.session, this.timeline.snapshot()); }
    catch (e) { this.error = String(e); }
    finally { this.busy = false; }
  }

  stop() {
    this.closed = true;
    this.timeline?.clear();
    this.timeline = undefined;
    this.session = 0;
  }
}
