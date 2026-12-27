import type { Profile } from "./model";

export type Font = { scrollback: number; font_size: number; line_height: number; font_families: string[] };
export type Preset = Partial<Profile> & { name: string; command?: string };
export type Settings = {
  app: { font_families: string[] }; terminal: Font; new_tab: Profile; profiles: Preset[]; enabled: boolean; agent_text: boolean; auto_update: boolean;
  ai: { url: string; entered: boolean } | null; keys: Record<string, string[]>; errors: string[];
};
export const defaults: Font = {
  scrollback: 1000, font_size: 15, line_height: 1,
  font_families: ["Cascadia Mono", "Consolas", "BIZ UDGothic", "MS Gothic", "Segoe UI Emoji", "monospace"],
};

export function fontFamily(families: string[]) {
  return families.map(f => /^[a-zA-Z][a-zA-Z0-9-]*$/.test(f) ? f : JSON.stringify(f)).join(", ");
}

export function terminalOptions(font: Font) {
  return {
    scrollback: font.scrollback, fontSize: font.font_size, lineHeight: font.line_height,
    fontFamily: fontFamily(font.font_families),
  };
}
