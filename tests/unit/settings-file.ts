import type { Form, SettingValue } from "../../src/lib/settings";
import fixture from "../fixtures/settings-form.json";

// What Rust gives for a file with these items.
export function settingsForm({ values = {}, ...more }: Partial<Omit<Form, "values">> & { values?: Record<string, SettingValue> } = {}): Form {
  const defaults: Form["defaults"] = {
    "app.font_families": fixture.fonts.rustAppDefaults, "terminal.scrollback": 1000, "terminal.font_size": 15, "terminal.line_height": 1,
    "terminal.font_families": ["Consolas", "monospace"], "new_tab.shell": "pwsh", "new_tab.directory": "~", "update.auto": true,
    "links.html": "tavluk", "links.markdown": "tavluk", "links.text": "tavluk", "links.image": "tavluk",
    "links.web": "windows", "links.commit": "tavluk", "links.extensions": [], "links.codex_paths": false,
    "agents.messages": "off", "agents.auto_send": true, "agents.early_messages": false,
    "agents.claude_scroll_speed": 0, "agents.codex_scroll_speed": 0, "agents.settings": false, "agents.replies": fixture.replies.off,
    "agents.codex_questions": fixture.codexQuestions.off, "notifications.enabled": true, "notifications.agent_text": true,
    "notifications.sound_volume": 40, "notifications.sound_question": false, "notifications.sound_blocked": false, "notifications.sound_done": false,
    "notifications.sound_error": false, "notifications.sound_message": false,
    "notifications.ai.url": null, "notifications.ai.model": null, "notifications.ai.timeout": 10,
  };
  return {
    values: { ...defaults, ...values }, defaults, set: Object.keys(values) as Form["set"], invalid: [], keys: {}, profiles: [],
    stamps: { "terminal.font_size": "1", "notifications.ai": "1", keys: "1", profiles: "1" }, keySource: "entered", hasKey: false, keyFits: false, ...more,
  };
}
