import { tick } from "svelte";
import { ipc, type Details, type Existing, type Key, type Shell, type Size, type Status } from "./ipc";
import { Display } from "./terminal";
import { InputQueue } from "./input";
import { Stream, type Receiver, type SessionEvent } from "./stream";

export const names = { powershell: "PowerShell", wsl: "WSL" };
const labels: Record<Status, string> = {
  unknown: "状態不明", shell: "シェル", idle: "待機中", working: "作業中",
  blocked: "入力待ち", done: "完了", error: "失敗",
};

export class Tab implements Receiver {
  state = $state<Status>("unknown");
  kind = $state<Details["kind"]>();
  msg = $state<string>();
  exited = $state(false);
  error = $state("");
  label = $derived(this.exited && this.state === "unknown" ? "終了" : labels[this.state]);
  display?: Display;
  received = 0;
  readonly input: InputQueue;
  readonly restored: boolean;
  private readonly modes: string;
  private started = false;
  private closing = false;
  private opening?: Promise<void>;
  private resizing = Promise.resolve();

  constructor(private readonly epoch: number, readonly key: Key, readonly shell: Shell, old?: Existing) {
    this.restored = !!old;
    this.modes = old?.modes ?? "";
    if (old) {
      this.started = true;
      this.event(old);
      this.exited = old.exited;
    }
    this.input = new InputQueue(epoch, key, ipc.input, this.report, this.restored);
  }

  private report = (error: unknown) => {
    if (!this.closing && !this.exited) this.error = String(error);
  };

  mount(host: HTMLElement) {
    const screen = new Display(host, this.input, size => this.resize(size), this.report);
    this.display = screen;
    if (this.modes) screen.terminal.write(this.modes);
    const { cols, rows } = screen.terminal;
    if (!this.restored) {
      this.opening = ipc.start(this.epoch, this.key, this.shell, { cols, rows }).then(() => {
        this.started = true;
        this.input.start();
        const current = screen.terminal;
        if (current.cols !== cols || current.rows !== rows) {
          this.resize({ cols: current.cols, rows: current.rows });
        }
      }).catch(error => {
        this.input.stop();
        this.report(error);
      });
    } else if (!this.exited) {
      // Force a redraw even when the new page measured the previous size.
      this.resize({ cols: cols + 1, rows });
      this.resize({ cols, rows });
    }
    return screen;
  }

  private resize(size: Size) {
    if (!this.started) return;
    this.resizing = this.resizing.then(async () => {
      if (!this.closing && !this.exited) await ipc.resize(this.epoch, this.key, size);
    }).catch(this.report);
  }

  write(bytes: Uint8Array, done: () => void) {
    this.received += bytes.byteLength;
    this.display!.terminal.write(bytes, done);
  }

  event(value: SessionEvent) {
    if ("state" in value) {
      this.state = value.state;
      this.kind = value.kind;
      this.msg = value.msg;
    }
  }

  exit() {
    this.exited = true;
    this.input.stop();
  }

  async close() {
    this.closing = true;
    this.input.stop();
    await this.opening;
    // A retried start can report failure after the first request created the session.
    if (this.restored || this.opening) await ipc.close(this.epoch, this.key);
  }
}

export class Sessions {
  tabs = $state<Tab[]>([]);
  active = $state<Tab>();
  ready = $state(false);
  error = $state("");
  streamError = $state("");
  private epoch = 0;
  private nextId = 1;
  private stream?: Stream;

  async attach() {
    try {
      const { epoch, sessions } = await ipc.attach();
      this.epoch = epoch;
      for (const old of sessions) {
        this.nextId = Math.max(this.nextId, old.key.id + 1);
        this.tabs.push(new Tab(epoch, old.key, old.shell, old));
      }
      this.active = this.tabs[0];
      await tick();
      this.stream = new Stream(epoch, id => this.tabs.find(tab => tab.key.id === id));
      this.ready = true;
      void this.stream.run(message => { this.streamError = message; });
    } catch (error) {
      this.error = String(error);
    }
  }

  add(shell: Shell) {
    const tab = new Tab(this.epoch, { id: this.nextId++, generation: this.epoch }, shell);
    this.tabs.push(tab);
    this.active = tab;
  }

  select(tab: Tab) {
    this.active = tab;
    tab.display?.terminal.focus();
  }

  async close(tab: Tab) {
    const i = this.tabs.indexOf(tab);
    this.tabs.splice(i, 1);
    if (this.active === tab) this.active = this.tabs[i] ?? this.tabs[i - 1];
    this.stream?.forget(tab.key.id);
    try {
      await tab.close();
    } catch (error) {
      this.error = String(error);
    }
  }

  stop() {
    this.stream?.stop();
  }
}
