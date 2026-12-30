import { fonts } from "../../src-tauri/i18n/fixed.json";
import type { DisplayText } from "./language";
import type { Profile } from "./model";

export type Font = { scrollback: number; font_size: number; line_height: number; font_families: string[] };
export type Preset = Partial<Profile> & { name: string; icon?: string; command?: string };

export function selectedPreset(profiles: Preset[], preset?: Preset) {
  if (!preset?.command) return;
  if (profiles.includes(preset)) return preset;
  // A settings reload replaces the objects. The dialog supplies the shell and folder separately.
  return profiles.find(p => p.name === preset.name && p.command === preset.command && p.icon === preset.icon) ?? preset;
}

export const soundKinds = ["question", "blocked", "done", "error", "message"] as const;
export type SoundKind = typeof soundKinds[number];
export const defaultSoundVolume = 40;
export const maxSoundVolume = 100;
export type SettingsWarning = DisplayText;
export const linkKinds = ["html", "markdown", "text", "image", "web", "commit"] as const;
export type LinkKey = `links.${typeof linkKinds[number]}`;
export type Settings = {
  app: { font_families: string[] }; terminal: Font; new_tab: Profile; profiles: Preset[]; enabled: boolean; agent_text: boolean; auto_update: boolean;
  agent_settings: boolean;
  agent_replies: boolean;
  codex_questions: boolean;
  links?: Record<string, string[]>;
  link_extensions?: Record<string, string[]>;
  codex_link_paths?: boolean;
  sounds: Record<SoundKind, boolean>;
  sound_volume: number;
  ai: { url: string; entered: boolean } | null; keys: Record<string, string[]>; errors: SettingsWarning[];
};

export type SettingKey = `app.${"font_families"}` | `terminal.${keyof Font}` | `new_tab.${keyof Profile}` | "update.auto" |
  LinkKey | "links.extensions" | "links.codex_paths" |
  `agents.${"messages" | "auto_send" | "early_messages" | "claude_scroll_speed" | "codex_scroll_speed" | "settings" | "replies" | "codex_questions"}` |
  `notifications.${"enabled" | "agent_text" | "ai.url" | "ai.model" | "ai.timeout" | "sound_volume" | `sound_${SoundKind}`}`;
export type SettingValue = string | number | boolean | string[] | string[][] | null;
// from: the place in the list of the file.
export type OwnProfile = { from?: number; name: string; icon?: string; command?: string; shell?: string; directory?: string };
export type Form = {
  error?: string; values: Record<SettingKey, SettingValue>; defaults: Record<SettingKey, SettingValue>; set: SettingKey[]; invalid: SettingKey[];
  keys: Record<string, string[]>; stamps: Record<string, string>; profiles: OwnProfile[]; keySource: "entered" | "file"; hasKey: boolean; keyFits: boolean;
};
export type Change = {
  values: Record<string, SettingValue>; profiles?: OwnProfile[]; stamps: Record<string, string>; aiKey?: string;
};
export type Outcome = { form: Form; saved?: Settings; changed: string[]; invalid: string[]; keyError?: DisplayText };
// local: the name in the display language of Windows.
export type InstalledFont = { name: string; local?: string; mono: boolean };

export const appFontFamilies = [fonts.SEGOE_UI, fonts.YU_GOTHIC_UI, fonts.SANS_SERIF];
export const monospaceFontFamilies = [fonts.CASCADIA_MONO, fonts.CONSOLAS, fonts.BIZ_UDGOTHIC, fonts.MONOSPACE];

export const defaults: Font = {
  scrollback: 1000, font_size: 15, line_height: 1,
  font_families: [fonts.CASCADIA_MONO, fonts.CONSOLAS, fonts.BIZ_UDGOTHIC, fonts.MS_GOTHIC, fonts.SEGOE_UI_EMOJI, fonts.MONOSPACE],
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
