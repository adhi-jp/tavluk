import type { Form, SettingValue } from "../../src/lib/settings";

// What Rust gives for a file with these items.
export function settingsForm({ values = {}, ...more }: Partial<Omit<Form, "values">> & { values?: Record<string, SettingValue> } = {}): Form {
  const defaults: Form["defaults"] = {
    "app.font_families": ["Segoe UI", "sans-serif"], "terminal.scrollback": 1000, "terminal.font_size": 15, "terminal.line_height": 1,
    "terminal.font_families": ["Consolas", "monospace"], "new_tab.shell": "pwsh", "new_tab.directory": "~", "update.auto": true,
    "agents.messages": "off", "agents.auto_send": true, "notifications.enabled": true, "notifications.agent_text": true,
    "notifications.ai.url": null, "notifications.ai.model": null, "notifications.ai.timeout": 10,
  };
  return {
    values: { ...defaults, ...values }, defaults, set: Object.keys(values) as Form["set"], keys: {}, profiles: [],
    stamps: { "terminal.font_size": "1", "notifications.ai": "1", keys: "1", profiles: "1" }, keySource: "entered", hasKey: false, keyFits: false, ...more,
  };
}
