import { ipc, type ImageChange, type Location, type PreviewImage } from "./ipc";

import type { Locale } from "./language";

export type Picture = PreviewImage & {
  tab: number;
  version: number;
  note?: "waiting" | "gone";
};

export function pathInput(text: string) {
  const path = text.trim();
  return /^(?:"[^"]*"|'[^']*')$/.test(path) ? path.slice(1, -1) : path;
}

export function modified(time: number, locale: Locale) {
  return new Date(time).toLocaleString(locale, { hourCycle: "h23" });
}

export class Previews {
  private pictures = $state.raw<Picture[]>([]);
  private pinned = $state<number>();
  private orphan?: number;
  private requests = new Map<number, number>();
  private serial = 0;

  constructor(private report: (error: unknown) => void) {}

  get fixed() { return this.pinned !== undefined; }

  shown(active: number | null) {
    return this.pictures.find(item => item.tab === (this.pinned ?? active));
  }

  private remove(tab: number) {
    const old = this.pictures.find(p => p.tab === tab);
    if (!old) return;
    this.pictures = this.pictures.filter(p => p !== old);
    void ipc.closeImage(old.info.id).catch(this.report);
  }

  private unpin() {
    this.pinned = undefined;
    if (this.orphan !== undefined) this.remove(this.orphan);
    this.orphan = undefined;
  }

  pin(picture: Picture) {
    if (this.fixed) this.unpin();
    else this.pinned = picture.tab;
  }

  cancel(tab: number) {
    this.requests.delete(tab);
  }

  forget(tab: number) {
    this.cancel(tab);
    if (this.pinned === tab) this.orphan = tab;
    else this.remove(tab);
  }

  close(picture: Picture) {
    this.cancel(picture.tab);
    this.unpin();
    this.remove(picture.tab);
  }

  stop() {
    this.requests.clear();
    for (const item of this.pictures) this.remove(item.tab);
  }

  async open(location: Location, candidates: string[]) {
    const tab = location.key.id;
    const request = ++this.serial;
    this.requests.set(tab, request);
    try {
      const image = await ipc.openImage(location, candidates);
      if (this.requests.get(tab) !== request) {
        void ipc.closeImage(image.info.id).catch(this.report);
        return false;
      }
      if (request === this.serial) this.unpin();
      this.remove(tab);
      this.pictures = [...this.pictures, { ...image, tab, version: 0 }];
      return true;
    } catch (error) {
      if (this.requests.get(tab) !== request) return false;
      throw error;
    } finally {
      if (this.requests.get(tab) === request) this.requests.delete(tab);
    }
  }

  change(event: ImageChange) {
    this.pictures = this.pictures.map(picture => {
      if (picture.info.id !== event.id) return picture;
      if (event.kind !== "updated") return { ...picture, note: event.kind };
      return { ...picture, info: event, version: picture.version + 1, note: undefined };
    });
  }
}
