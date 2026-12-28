import { maxSoundVolume, type SoundKind } from "./settings";

const sounds = {
  question: { wave: "sine", from: 550, to: 710 },
  blocked: { wave: "triangle", from: 530, to: 380 },
  done: { wave: "sine", from: 470, to: 590 },
  error: { wave: "triangle", from: 370, to: 200 },
  message: { wave: "sine", from: 680, to: 660 },
} as const satisfies Record<SoundKind, { wave: OscillatorType; from: number; to: number }>;

const previewResumeWindowMs = 150;

export class NoticeSound {
  private context?: AudioContext;
  private busyUntil = 0;
  private previewId = 0;

  private audio() {
    if (!this.context) {
      this.context = new AudioContext();
      this.busyUntil = 0;
    }
    return this.context;
  }

  // Called from a trusted key or pointer gesture. Suspended audio is skipped.
  unlock() {
    try {
      const context = this.audio();
      if (context.state === "suspended") void context.resume().catch(() => {});
    } catch {}
  }

  // A click may need to resume the context. A slow resume must not replay that click later.
  async preview(volume: number | undefined, current: () => boolean) {
    if (!canPlayVolume(volume) || !current()) return;
    const id = ++this.previewId;
    try {
      const context = this.audio();
      if (context.state === "suspended") {
        const clicked = performance.now();
        await context.resume();
        if (id !== this.previewId || context !== this.context ||
            performance.now() - clicked > previewResumeWindowMs || !current()) return;
      }
      this.play("message", volume);
    } catch {}
  }

  play(kind: SoundKind, volume: number) {
    if (!canPlayVolume(volume)) return;
    const context = this.context;
    if (context?.state !== "running") return;
    const start = context.currentTime;
    if (start < this.busyUntil) return;

    let oscillator: OscillatorNode | undefined;
    let gain: GainNode | undefined;
    let started = false;
    const disconnect = () => {
      gain?.disconnect();
      if (oscillator) {
        oscillator.onended = null;
        oscillator.disconnect();
      }
    };
    try {
      const { wave, from, to } = sounds[kind];
      const peak = (wave === "sine" ? 0.56 : 0.6825) * (volume / maxSoundVolume);
      const end = start + 0.35;
      oscillator = context.createOscillator();
      gain = context.createGain();
      oscillator.type = wave;
      oscillator.frequency.setValueAtTime(from, start);
      oscillator.frequency.exponentialRampToValueAtTime(to, end);
      gain.gain.setValueAtTime(0, start);
      gain.gain.linearRampToValueAtTime(peak, start + 0.02);
      gain.gain.setValueAtTime(peak, start + 0.12);
      gain.gain.linearRampToValueAtTime(0, end);
      oscillator.connect(gain);
      gain.connect(context.destination);
      oscillator.onended = disconnect;
      oscillator.start(start);
      started = true;
      oscillator.stop(end);
      this.busyUntil = end;
    } catch {
      disconnect();
      if (started && oscillator) {
        try { oscillator.stop(); }
        catch { this.stop(); }
      }
    }
  }

  stop() {
    const context = this.context;
    this.context = undefined;
    this.busyUntil = 0;
    if (context) void context.close().catch(() => {});
  }
}

function canPlayVolume(volume: number | undefined): volume is number {
  return volume !== undefined && Number.isInteger(volume) && volume > 0 && volume <= maxSoundVolume;
}
