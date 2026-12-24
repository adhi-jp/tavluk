import { ipc } from "./ipc";

export type Notice = {
  id: number; tab: number; name: string; label: string; text: string; time: number; unread: boolean;
};

export class Notices {
  list = $state.raw<Notice[]>([]);
  unread = $derived(this.list.filter(n => n.unread).length);
  private saving = false;
  private epoch = 0;

  restore(epoch: number, list: Notice[] | null = null) {
    this.epoch = epoch;
    this.list = list ?? [];
  }

  add(tab: number, name: string, label: string, text: string, unread: boolean) {
    const id = (this.list[0]?.id ?? 0) + 1;
    this.list = [{ id, tab, name, label, text, unread, time: Date.now() }, ...this.list.slice(0, 199)];
    void this.save();
  }

  read(tab: number) {
    if (!this.has(tab)) return;
    this.list = this.list.map(n => n.tab === tab && n.unread ? { ...n, unread: false } : n);
    void this.save();
  }

  has(tab: number) {
    return this.list.some(n => n.tab === tab && n.unread);
  }

  latestText(tab: number) {
    return this.list.find(n => n.tab === tab && n.unread && n.text)?.text;
  }

  private async save() {
    if (this.saving) return;
    this.saving = true;
    let sent: Notice[];
    do {
      sent = this.list;
      try { await ipc.keepNotices(this.epoch, sent); }
      catch {}
    } while (this.list !== sent);
    this.saving = false;
  }
}
