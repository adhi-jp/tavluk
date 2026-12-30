import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { render } from "svelte/server";
import en from "../../src-tauri/i18n/en.json";
import ja from "../../src-tauri/i18n/ja.json";
import SettingsFields from "../../src/components/SettingsFields.svelte";
import { ipc } from "../../src/lib/ipc";
import { defaultKeys } from "../../src/lib/keys";
import type { Form, Outcome } from "../../src/lib/settings";
import { SettingsForm } from "../../src/lib/settings-form.svelte";
import { Workspace } from "../../src/lib/workspace.svelte";
import { deferred } from "./deferred";
import { settingsForm } from "./settings-file";
import fixture from "../fixtures/settings-form.json";

beforeEach(() => {
  vi.stubGlobal("document", { getElementById: () => null, querySelector: () => null });
  vi.spyOn(ipc, "setLanguage").mockImplementation(async preference => ({ preference, locale: preference === "en" ? "en" : "ja" }));
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

async function open(file: Form = settingsForm()) {
  const ws = new Workspace();
  ws.ready = true;
  vi.spyOn(ipc, "settingsForm").mockResolvedValue(file);
  const save = vi.spyOn(ipc, "saveSettings");
  const answer = (outcome: Partial<Outcome> = {}) =>
    save.mockResolvedValueOnce({ form: file, saved: { ...ws.settings }, changed: [], invalid: [], ...outcome });
  const close = vi.fn();
  const form = new SettingsForm(ws, "general", close);
  await form.read();
  const sent = () => save.mock.lastCall![0];
  return { ws, form, save, answer, close, sent, stamps: file.stamps };
}

const press = (form: SettingsForm, key: string, more: Partial<KeyboardEvent> = {}) => {
  const preventDefault = vi.fn();
  const event = {
    key, code: key, repeat: false, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, isComposing: false, keyCode: 0,
    preventDefault, stopImmediatePropagation: vi.fn(), ...more,
  };
  form.keydown(event as unknown as KeyboardEvent);
  return preventDefault.mock.calls.length > 0;
};

test("only what differs from the file is sent, and the settings act at once", async () => {
  const t = await open(settingsForm({ values: { "terminal.font_families": ["A", "B"] } }));
  t.form.set("terminal.font_size", "20");
  t.form.set("terminal.line_height", "1.25");
  t.form.set("terminal.scrollback", "5");
  t.form.set("terminal.scrollback", "1000");
  t.form.set("update.auto", false);
  t.form.set("notifications.enabled", false);
  t.form.set("notifications.enabled", true);
  t.form.set("terminal.font_families", null);
  t.form.set("app.font_families", null);
  t.answer({ saved: { ...t.ws.settings, terminal: { ...t.ws.settings.terminal, font_size: 20 } } });
  await t.form.save();
  expect(t.save).toHaveBeenCalledExactlyOnceWith({
    values: { "terminal.font_families": null, "terminal.font_size": 20, "terminal.line_height": 1.25, "update.auto": false }, stamps: t.stamps,
  });
  expect(t.ws.font.font_size).toBe(20);
  expect(t.close).toHaveBeenCalledOnce();
});

test("agent settings access starts off and is saved independently from messaging", async () => {
  const t = await open(settingsForm({ stamps: { "agents.settings": "1" } }));
  expect(t.form.value("agents.settings")).toBe(false);
  expect(t.ws.settings.agent_settings).toBe(false);
  t.form.set("agents.settings", true);
  t.answer({ saved: { ...t.ws.settings, agent_settings: true } });
  await t.form.save();
  expect(t.save).toHaveBeenCalledExactlyOnceWith({
    values: { "agents.settings": true }, stamps: t.stamps,
  });
  expect(t.ws.settings.agent_settings).toBe(true);
  expect(t.form.value("agents.messages")).toBe("off");
});

test("early messages start disabled and can be saved without changing the message range", async () => {
  const key = "agents.early_messages";
  const t = await open(settingsForm({ values: { "agents.messages": "group" }, stamps: { [key]: "1" } }));
  expect(t.form.value(key)).toBe(false);
  t.form.set(key, true);
  t.answer();
  await t.form.save();
  expect(t.save).toHaveBeenCalledExactlyOnceWith({ values: { [key]: true }, stamps: t.stamps });
  expect(t.form.value("agents.messages")).toBe("group");
});

const claudeScroll = "agents.claude_scroll_speed";
const codexScroll = "agents.codex_scroll_speed";

test("agent wheel speeds default to zero and are saved as numbers in settings order", async () => {
  const t = await open(settingsForm({ stamps: { [claudeScroll]: "1", [codexScroll]: "2" } }));
  expect([t.form.value(claudeScroll), t.form.value(codexScroll)]).toEqual([0, 0]);
  t.form.set(codexScroll, 5);
  t.form.set(claudeScroll, 2);
  t.answer({ form: settingsForm({ values: { [claudeScroll]: 2, [codexScroll]: 5 } }) });
  await t.form.save();
  expect(t.sent()).toEqual({ values: { [claudeScroll]: 2, [codexScroll]: 5 }, stamps: t.stamps });
  expect(Object.keys(t.sent().values)).toEqual([claudeScroll, codexScroll]);
  t.form.set(claudeScroll, 0);
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ [claudeScroll]: 0 });
});

test("a wheel speed conflict preserves the edit and picks up the other speed from the file", async () => {
  const t = await open(settingsForm({ stamps: { [claudeScroll]: "1", [codexScroll]: "2" } }));
  t.form.set(claudeScroll, 3);
  const stamps = { [claudeScroll]: "3", [codexScroll]: "4" };
  const form = settingsForm({ values: { [claudeScroll]: 2, [codexScroll]: 5 }, stamps });
  t.answer({ form, saved: undefined, changed: [claudeScroll] });
  await t.form.save();
  expect(t.close).not.toHaveBeenCalled();
  expect(t.form.message).toBe(t.ws.words.settingsChanged([t.ws.words.settingNames[claudeScroll]]));
  expect([t.form.value(claudeScroll), t.form.value(codexScroll)]).toEqual([3, 5]);
  t.answer();
  await t.form.save();
  expect(t.sent()).toEqual({ values: { [claudeScroll]: 3 }, stamps });
  expect(t.close).toHaveBeenCalledOnce();
});

test("quick replies start disabled and have an independent settings stamp", async () => {
  const { off, on, key, unchangedMessages, stamp, values } = fixture.replies;
  const setting = key as "agents.replies";
  const t = await open(settingsForm({ stamps: { [setting]: stamp } }));
  expect(t.form.value(setting)).toBe(off);
  expect(t.ws.settings.agent_replies).toBe(off);
  t.form.set(setting, on);
  t.answer({ saved: { ...t.ws.settings, agent_replies: on } });
  await t.form.save();
  expect(t.save).toHaveBeenCalledExactlyOnceWith({ values, stamps: t.stamps });
  expect(t.ws.settings.agent_replies).toBe(on);
  expect(t.form.value("agents.messages")).toBe(unchangedMessages);
});

test("Codex questions start disabled and can be enabled on their own", async () => {
  const { off, on, key, stamp, values } = fixture.codexQuestions;
  const setting = key as "agents.codex_questions";
  const t = await open(settingsForm({ stamps: { [setting]: stamp } }));
  expect(t.form.value(setting)).toBe(off);
  expect(t.ws.settings.codex_questions).toBe(off);
  t.form.set(setting, on);
  t.answer({ saved: { ...t.ws.settings, codex_questions: on } });
  await t.form.save();
  expect(t.save).toHaveBeenCalledExactlyOnceWith({ values, stamps: t.stamps });
  expect(t.ws.settings.codex_questions).toBe(on);
  expect(t.ws.settings.agent_settings).toBe(false);
  expect(t.ws.settings.agent_replies).toBe(false);
});

test("a font that is typed but not added yet is saved, and closing asks about it", async () => {
  const t = await open();
  t.form.typedFonts["app.font_families"] = " Meiryo ";
  t.form.typedFonts["terminal.font_families"] = "consolas";
  t.form.dismiss();
  expect(t.form.question).toBe("discard");
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ "app.font_families": fixture.fonts.appWithTypedFamily });
  expect(t.close).toHaveBeenCalledOnce();
});

test("a save without a change writes nothing and closes", async () => {
  const t = await open();
  await t.form.save();
  expect(t.save).not.toHaveBeenCalled();
  expect(ipc.setLanguage).not.toHaveBeenCalled();
  expect(t.close).toHaveBeenCalledOnce();
});

test.each([
  ["terminal.font_size", ["", "5", "97", "15.5"], ["6", "96"]],
  ["terminal.line_height", ["", "0.9", "3.1"], ["1.25", "3"]],
  ["terminal.scrollback", ["", "-1", "1000001", "0.5"], ["0", "1000000"]],
  ["notifications.ai.timeout", ["", "0", "121"], ["1", "120"]],
  ["notifications.sound_volume", ["", "-1", "101", "40.5"], ["0", "100"]],
] as const)("%s is checked before anything is sent", async (key, wrong, right) => {
  const t = await open();
  for (const value of wrong) {
    t.form.section = "keys";
    t.form.set(key, value);
    await t.form.save();
    expect(t.form.wrong[key], value).toContain(fixture.validation.invalidValue);
    expect(t.form.section).toBe(key.startsWith("terminal") ? "terminal" : "notifications");
  }
  expect(t.save).not.toHaveBeenCalled();
  for (const value of right) {
    t.form.set(key, value);
    expect(t.form.wrong).toEqual({});
    t.answer();
    await t.form.save();
    expect(t.sent().values).toEqual({ [key]: Number(value) });
  }
});

test("the draft sound volume can be read for a preview before it takes effect on save", async () => {
  const key = "notifications.sound_volume";
  const t = await open(settingsForm({ stamps: { [key]: "1" } }));
  expect(t.form.validNumber(key)).toBe(40);
  t.form.set(key, "");
  expect(t.form.validNumber(key)).toBeUndefined();
  t.form.set(key, "58");
  expect(t.form.validNumber(key)).toBe(58);
  expect(t.ws.settings.sound_volume).toBe(40);
  t.answer({ saved: { ...t.ws.settings, sound_volume: 58 } });
  await t.form.save();
  expect(t.sent()).toEqual({ values: { [key]: 58 }, stamps: t.stamps });
  expect(t.ws.settings.sound_volume).toBe(58);
});

test.each(["en", "ja"] as const)("the %s notification volume control offers one preview only for a positive volume", async locale => {
  const { form, ws } = await open();
  ws.language = { locale, preference: locale };
  form.section = "notifications";
  const preview = () => render(SettingsFields, { props: { form, ws } }).body;
  const buttons = (body: string) => body.match(/<button\b[^>]*class="sound-sample\b[^>]*>/g);
  const body = preview();
  expect(body).toContain(ws.words.settingNames["notifications.sound_volume"]);
  expect(body).toContain(ws.words.zeroSoundVolume);
  expect(body).toContain(ws.words.playSoundSample);
  expect(buttons(body)).toHaveLength(1);
  expect(buttons(body)?.[0]).not.toContain("disabled");
  for (const value of ["", "0", "1.5", "101"]) {
    form.set("notifications.sound_volume", value);
    expect(buttons(preview())?.[0], value).toContain("disabled");
  }
});

test("after a change in the file, mine stays, the rest is new, and the next save has the new stamps", async () => {
  const t = await open();
  t.form.set("terminal.font_size", "30");
  const form = settingsForm({ values: { "terminal.font_size": 11, "terminal.scrollback": 7 }, stamps: { "terminal.font_size": "2" } });
  t.answer({ saved: undefined, form, changed: ["terminal.font_size"] });
  await t.form.save();
  expect(t.close).not.toHaveBeenCalled();
  expect(t.form.message).toBe(fixture.changed.fontSize);
  expect([t.form.value("terminal.font_size"), t.form.value("terminal.scrollback")]).toEqual(["30", 7]);
  t.answer();
  await t.form.save();
  expect(t.sent()).toEqual({ values: { "terminal.font_size": 30 }, stamps: { "terminal.font_size": "2" } });
  expect(t.close).toHaveBeenCalledOnce();
});

test("a refused value is marked in its section, also one that was not sent", async () => {
  const t = await open();
  t.form.set("new_tab.shell", "wsl");
  t.answer({ saved: undefined, invalid: ["new_tab.directory"] });
  await t.form.save();
  expect(t.form.section).toBe("newTab");
  expect(t.form.wrong).toEqual({ "new_tab.directory": fixture.validation.invalidValue });
  expect(t.form.value("new_tab.shell")).toBe("wsl");
  t.form.set("new_tab.shell", "pwsh");
  expect(t.form.wrong).toEqual({});
  expect(t.close).not.toHaveBeenCalled();
});

test("a write error leaves everything as it is", async () => {
  const t = await open();
  t.form.set("terminal.font_size", "20");
  t.save.mockRejectedValueOnce(fixture.save.diskFull);
  await t.form.save();
  expect(t.form.message).toBe(fixture.save.diskFull);
  expect(t.form.value("terminal.font_size")).toBe("20");
  expect(t.close).not.toHaveBeenCalled();
});

test("a save succeeded without new settings if nothing was refused", async () => {
  const t = await open(settingsForm({ values: { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" } }));
  const apply = vi.spyOn(t.ws, "settingsSaved");
  t.form.set("terminal.font_size", "20");
  t.answer({ saved: undefined });
  await t.form.save();
  expect(t.close).toHaveBeenCalledTimes(1);
  expect(apply).not.toHaveBeenCalled();
  t.form.key = "secret";
  t.answer({ saved: undefined });
  await t.form.save();
  expect(t.close).toHaveBeenCalledTimes(2);
  expect(t.form.key).toBe("");
  expect(apply).toHaveBeenCalledExactlyOnceWith(undefined);
});

test("a key goes with the stamp of its address and stays in the field if the address is another one now", async () => {
  const t = await open(settingsForm({ values: { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" } }));
  t.form.key = "secret";
  const form = settingsForm({
    values: { "notifications.ai.url": "https://b.example/v1", "notifications.ai.model": "m" }, stamps: { "notifications.ai": "2" },
  });
  t.answer({ saved: undefined, form, changed: ["notifications.ai"] });
  await t.form.save();
  expect(t.sent()).toEqual({ values: {}, aiKey: "secret", stamps: expect.objectContaining({ "notifications.ai": "1" }) });
  expect(t.form.message).toContain(fixture.changed.addressAndModel);
  expect([t.form.key, t.form.value("notifications.ai.url")]).toEqual(["secret", "https://b.example/v1"]);
  expect(t.close).not.toHaveBeenCalled();
  await t.form.save();
  expect([t.form.question, t.form.address]).toEqual(["typedKey", "https://b.example/v1"]);
  expect(t.save).toHaveBeenCalledOnce();
  t.answer({ saved: undefined, form });
  await t.form.save(true);
  expect(t.sent()).toEqual({ values: {}, aiKey: "secret", stamps: form.stamps });
  expect(t.close).toHaveBeenCalledOnce();
});

test("a typed key goes without a question if the clash left the address as it was", async () => {
  const values = { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" };
  const t = await open(settingsForm({ values }));
  t.form.key = "secret";
  const form = settingsForm({ values: { ...values, "notifications.ai.model": "other" }, stamps: { "notifications.ai": "2" } });
  t.answer({ saved: undefined, form, changed: ["notifications.ai"] });
  await t.form.save();
  t.answer({ saved: undefined, form });
  await t.form.save();
  expect(t.sent().aiKey).toBe("secret");
  expect(t.close).toHaveBeenCalledOnce();
});

test("a typed key is given up, with a word, if the file names a source meanwhile", async () => {
  const values = { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" };
  const t = await open(settingsForm({ values }));
  t.form.key = "secret";
  t.form.set("terminal.font_size", "20");
  const form = settingsForm({ values, stamps: { "notifications.ai": "2" }, keySource: "file" });
  t.answer({ saved: undefined, form, changed: ["notifications.ai"] });
  await t.form.save();
  expect(t.form.message).toContain(fixture.changed.conflict);
  expect(t.form.message).toContain(fixture.keySource.fileDescription);
  expect(t.form.key).toBe("");
  t.answer({ form });
  await t.form.save();
  expect(t.sent()).toEqual({ values: { "terminal.font_size": 20 }, stamps: form.stamps });
  expect(t.close).toHaveBeenCalledOnce();
});

test("a value that was put back does not replace a later one of the file", async () => {
  const t = await open();
  t.form.set("terminal.font_size", "16");
  t.form.set("terminal.font_size", "15");
  t.form.setKeys("search", ["F3"]);
  t.form.setKeys("search", [...defaultKeys.search]);
  t.form.set("terminal.scrollback", "2000");
  const form = settingsForm({ values: { "terminal.font_size": 18, "terminal.scrollback": 500 }, keys: { search: ["F4"] }, stamps: { keys: "2" } });
  t.answer({ saved: undefined, form, changed: ["terminal.scrollback"] });
  await t.form.save();
  expect([t.form.value("terminal.font_size"), t.form.keysOf("search").names]).toEqual([18, ["F4"]]);
  t.answer({ form });
  await t.form.save();
  expect(t.sent().values).toEqual({ "terminal.scrollback": 2000 });
});

test("closing the window asks while the settings screen holds changes", async () => {
  const t = await open();
  const destroy = vi.fn().mockResolvedValue(undefined);
  t.ws.openSettings();
  t.ws.configuring!.unsaved = () => t.form.unsaved;
  t.form.set("terminal.font_size", "20");
  await t.ws.requestExit(destroy);
  expect(t.ws.confirm?.message).toContain(fixture.close.unsavedSettings);
  expect(destroy).not.toHaveBeenCalled();
  t.ws.confirm!.cancel?.();
  t.ws.confirm = undefined;
  t.form.set("terminal.font_size", "15");
  await t.ws.requestExit(destroy);
  await vi.waitFor(() => expect(destroy).toHaveBeenCalledOnce());
});

test("if only the key fails, the rest is saved and the key alone is sent again", async () => {
  const t = await open();
  t.form.set("notifications.ai.url", " https://a.example/v1 ");
  t.form.set("notifications.ai.model", "m");
  t.form.key = "secret";
  const form = settingsForm({ values: { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" }, stamps: { a: "2" } });
  const saved = { ...t.ws.settings, agent_text: false };
  t.answer({ form, saved, keyError: fixture.save.cannotStore });
  await t.form.save();
  expect(t.sent()).toMatchObject({ values: { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" }, aiKey: "secret" });
  expect(t.ws.settings.agent_text).toBe(false);
  expect(t.form.message).toBe(fixture.save.cannotStore);
  expect(t.close).not.toHaveBeenCalled();
  t.answer({ form, saved: undefined });
  await t.form.save();
  expect(t.sent()).toEqual({ values: {}, aiKey: "secret", stamps: { a: "2" } });
  expect(t.close).toHaveBeenCalledOnce();
});

test("a key error follows a successful language change, including after both saves fail", async () => {
  const t = await open();
  const url = "https://a.example/v1";
  const key = "test-key";
  const values = { "notifications.ai.url": url, "notifications.ai.model": "m" };
  const form = settingsForm({ values, stamps: { a: "2" } });
  const keyError = { en: en.ai.AiKeySave, ja: ja.ai.AiKeySave };
  const languageError = {
    en: en.language.language_save.replace("{error}", fixture.save.noRoom),
    ja: ja.language.language_save.replace("{error}", fixture.save.noRoom),
  };
  t.form.set("notifications.ai.url", url);
  t.form.set("notifications.ai.model", "m");
  t.form.key = key;
  t.form.language = "en";
  t.answer({ form, keyError });
  vi.mocked(ipc.setLanguage).mockRejectedValueOnce(languageError);

  await t.form.save();
  expect(t.form.message).toBe([keyError.ja, languageError.ja].join("\n"));
  expect(t.form.key).toBe(key);
  expect(t.close).not.toHaveBeenCalled();
  expect(t.ws.messages).toEqual([]);

  t.answer({ form, keyError, saved: undefined });
  await t.form.save();
  expect(t.sent()).toEqual({ values: {}, stamps: form.stamps, aiKey: key });
  expect(t.ws.locale).toBe("en");
  expect(t.form.message).toBe(keyError.en);
  expect(t.form.key).toBe(key);
  expect(t.close).not.toHaveBeenCalled();

  t.answer({ form, saved: undefined });
  await t.form.save();
  expect(t.sent()).toEqual({ values: {}, stamps: form.stamps, aiKey: key });
  expect(ipc.setLanguage).toHaveBeenCalledTimes(2);
  expect(t.close).toHaveBeenCalledOnce();
});

test("deleting the key can be taken back, and an emptied address and model are removed", async () => {
  const t = await open(settingsForm({ values: { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" }, hasKey: true }));
  t.form.forgetKey = true;
  t.form.forgetKey = false;
  t.form.dismiss();
  expect(t.close).toHaveBeenCalledOnce();
  t.form.forgetKey = true;
  t.form.set("notifications.ai.url", "");
  t.form.set("notifications.ai.model", " ");
  t.answer();
  await t.form.save();
  expect(t.sent()).toEqual({ values: { "notifications.ai.url": null, "notifications.ai.model": null }, aiKey: "", stamps: t.stamps });
});

test("a key from the file goes to a new address only after a question", async () => {
  const t = await open(settingsForm({
    values: { "notifications.ai.url": "https://a.example/v1", "notifications.ai.model": "m" }, keySource: "file",
  }));
  t.form.set("notifications.ai.url", "https://b.example/v1");
  await t.form.save();
  expect(t.form.question).toBe("keyTarget");
  expect(t.form.newAddress).toBe("https://b.example/v1");
  expect(t.save).not.toHaveBeenCalled();
  t.form.dismiss();
  expect(t.form.question).toBeUndefined();
  await t.form.save();
  t.answer();
  await t.form.save(true);
  expect(t.sent().values).toEqual({ "notifications.ai.url": "https://b.example/v1" });
  t.form.set("notifications.ai.url", "");
  t.form.set("notifications.ai.model", "");
  t.answer();
  await t.form.save();
  expect(t.save).toHaveBeenCalledTimes(2);
});

test("only edited invalid settings are replaced when the user types the displayed defaults", async () => {
  const t = await open(settingsForm({
    values: { "new_tab.shell": "wsl", "new_tab.directory": "~", "terminal.font_size": 15, "terminal.scrollback": 1000 },
    invalid: ["new_tab.directory", "terminal.font_size", "terminal.scrollback"],
  }));
  expect(t.form.unsaved).toBeFalsy();
  t.form.set("terminal.font_size", "15");
  t.form.set("new_tab.shell", "powershell");
  t.form.set("new_tab.directory", "~");
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ "terminal.font_size": 15, "new_tab.shell": "powershell", "new_tab.directory": "~" });
});

test("a language loaded after opening settings stays in effect when saving another field", async () => {
  const t = await open();
  t.ws.language = { preference: "en", locale: "en" };
  expect(t.form.language).toBe("en");
  expect(t.form.unsaved).toBeFalsy();
  t.form.set("terminal.font_size", "20");
  t.answer();
  await t.form.save();
  expect(t.close).toHaveBeenCalledOnce();
  expect(ipc.setLanguage).not.toHaveBeenCalled();
});

test("the language is saved by itself, after the settings, and its error keeps the screen", async () => {
  const t = await open();
  t.form.language = "en";
  await t.form.save();
  expect(t.save).not.toHaveBeenCalled();
  expect(t.ws.locale).toBe("en");
  expect(t.close).toHaveBeenCalledOnce();

  t.form.language = "ja";
  t.form.set("terminal.font_size", "20");
  t.answer({ form: settingsForm({ values: { "terminal.font_size": 20 } }) });
  vi.mocked(ipc.setLanguage).mockRejectedValueOnce(new Error(fixture.save.noRoom));
  await t.form.save();
  expect(t.save).toHaveBeenCalledOnce();
  expect([t.form.message, t.form.language, t.ws.messages]).toEqual([fixture.save.noRoom, "ja", []]);
  expect(t.close).toHaveBeenCalledOnce();
  await t.form.save();
  expect(t.save).toHaveBeenCalledOnce();
  expect(t.ws.locale).toBe("ja");
  expect(t.close).toHaveBeenCalledTimes(2);
});

test("the language is not touched if the settings were refused", async () => {
  const t = await open();
  t.form.language = "en";
  t.form.set("terminal.font_size", "20");
  t.answer({ saved: undefined, changed: ["terminal.font_size"] });
  await t.form.save();
  expect(ipc.setLanguage).not.toHaveBeenCalled();
});

test("nothing is sent twice or closed while a save runs, and a late answer still applies", async () => {
  const t = await open();
  const answer = deferred<Outcome>();
  t.save.mockReturnValueOnce(answer.promise);
  t.form.set("terminal.font_size", "20");
  const saving = t.form.save();
  await t.form.save();
  t.form.dismiss();
  press(t.form, "Escape");
  expect(t.save).toHaveBeenCalledOnce();
  expect(t.close).not.toHaveBeenCalled();
  answer.resolve({ form: settingsForm(), saved: { ...t.ws.settings, agent_text: false }, changed: [], invalid: [] });
  await saving;
  expect(t.ws.settings.agent_text).toBe(false);
});

test("a file with an error is read again and then accepts changes", async () => {
  const t = await open(settingsForm({ error: fixture.save.lineNumber }));
  expect(t.form.error).toBe(fixture.save.lineNumber);
  t.form.language = "en";
  await t.form.save();
  expect(t.save).not.toHaveBeenCalled();
  expect(t.close).toHaveBeenCalledOnce();
  vi.mocked(ipc.settingsForm).mockResolvedValue(settingsForm());
  await t.form.read();
  expect(t.form.error).toBe("");
});

test("Esc closes at once without a change and asks with one, and a second Esc goes back", async () => {
  const t = await open();
  t.form.set("terminal.font_size", "20");
  expect(press(t.form, "Escape")).toBe(true);
  expect(t.form.question).toBe("discard");
  press(t.form, "Escape");
  expect(t.form.question).toBeUndefined();
  expect(t.close).not.toHaveBeenCalled();
  t.form.set("terminal.font_size", "15");
  press(t.form, "Escape", { isComposing: true });
  expect(t.close).not.toHaveBeenCalled();
  press(t.form, "Escape");
  expect(t.close).toHaveBeenCalledOnce();
});

const own = [
  { from: 0, name: fixture.profiles.web, command: fixture.profiles.devCommand, shell: "wsl:Ubuntu", directory: "~/dev" },
  { from: 2, name: "codex", command: "codex --search" },
  { from: 3, name: fixture.profiles.notes, directory: "/notes" },
];
const names = (form: SettingsForm) => form.profiles.map(row => row.name);

test("the built-in profiles come first, one of the user takes their place, and the others are moved in the order of the file", async () => {
  const t = await open(settingsForm({ profiles: own }));
  expect(names(t.form)).toEqual([fixture.profiles.builtInClaude, "codex", fixture.profiles.web, fixture.profiles.notes]);
  expect(t.form.profiles.map(row => [!!row.builtIn, t.form.isOwn(row)])).toEqual([[true, false], [true, true], [false, true], [false, true]]);
  const web = t.form.profiles[2]!;
  expect(t.form.neighbour(web, -1)).toBeUndefined();
  t.form.moveProfile(web, 1);
  expect(names(t.form)).toEqual([fixture.profiles.builtInClaude, "codex", fixture.profiles.notes, fixture.profiles.web]);
  t.answer();
  await t.form.save();
  expect(t.sent()).toEqual({ values: {}, stamps: t.stamps, profiles: [own[2], own[1], own[0]] });
});

test("an icon alone can override a built-in and follows a custom profile when moved", async () => {
  const icon = 'glyph:["A",""]';
  const t = await open(settingsForm({ profiles: [{ ...own[0]!, icon }, ...own.slice(1)] }));
  const [claude, , web] = t.form.profiles;
  expect(web!.icon).toBe(icon);
  t.form.setProfile(claude!, "icon", icon);
  expect(t.form.isOwn(claude!)).toBe(true);
  t.form.restoreProfile(claude!);
  expect(t.form.unsaved).toBe(false);
  t.form.setProfile(claude!, "icon", icon);
  t.form.moveProfile(web!, 1);
  t.answer();
  await t.form.save();
  expect(t.sent().profiles).toEqual([own[2], own[1], { ...own[0], icon },
    { name: fixture.profiles.builtInClaude, command: "claude", icon }]);
});

test("moving a profile there and back changes nothing", async () => {
  const t = await open(settingsForm({ profiles: own }));
  t.form.moveProfile(t.form.profiles[2]!, 1);
  t.form.moveProfile(t.form.profiles[3]!, -1);
  await t.form.save();
  expect(t.save).not.toHaveBeenCalled();
});

test("a built-in profile is written only once it differs, and its default comes back without it", async () => {
  const t = await open(settingsForm({ profiles: own }));
  const [claude, codex] = t.form.profiles;
  t.form.setProfile(claude!, "command", "claude --continue");
  t.form.setProfile(claude!, "command", "claude");
  await t.form.save();
  expect(t.save).not.toHaveBeenCalled();
  t.form.setProfile(claude!, "command", "claude --continue");
  t.form.restoreProfile(codex!);
  t.answer();
  await t.form.save();
  expect(t.sent().profiles).toEqual([own[0], own[2], { name: fixture.profiles.builtInClaude, command: "claude --continue" }]);
});

test("a new profile needs a name, may have one that exists, and leaves out what is empty", async () => {
  const t = await open(settingsForm({ profiles: own }));
  t.form.addProfile();
  const row = t.form.profiles.at(-1)!;
  expect(t.form.editing).toBe(row.id);
  t.form.editing = undefined;
  t.form.section = "keys";
  await t.form.save();
  expect(t.form.wrong).toEqual({ [`profiles.${row.id}.name`]: fixture.validation.missingName });
  expect([t.form.section, t.form.editing]).toEqual(["profiles", row.id]);
  expect(t.save).not.toHaveBeenCalled();
  t.form.setProfile(row, "name", fixture.profiles.paddedWeb);
  t.form.setProfile(row, "shell", "pwsh");
  t.answer();
  await t.form.save();
  expect(t.sent().profiles).toEqual([...own, { name: fixture.profiles.web, shell: "pwsh" }]);
});

test("a refused profile is found by its place in the list that was sent", async () => {
  const t = await open(settingsForm({ profiles: own }));
  const notes = t.form.profiles[3]!;
  t.form.removeProfile(t.form.profiles[2]!);
  t.form.setProfile(notes, "shell", "wsl");
  t.answer({ saved: undefined, form: settingsForm({ profiles: own }), invalid: ["profiles.1.directory"] });
  await t.form.save();
  expect(t.form.wrong).toEqual({ [`profiles.${notes.id}.directory`]: fixture.validation.invalidValue });
  expect(t.form.editing).toBe(notes.id);
  t.form.setProfile(notes, "shell", "");
  expect(t.form.wrong).toEqual({});
});

test("after a change of the list in the file, each profile has its new place", async () => {
  const t = await open(settingsForm({ profiles: own }));
  t.form.setProfile(t.form.profiles[3]!, "directory", "/other");
  const profiles = [{ from: 0, name: fixture.profiles.added }, { from: 1, name: fixture.profiles.notes, directory: "/changed" }, { ...own[0]!, from: 2 }];
  t.answer({ saved: undefined, form: settingsForm({ profiles }), changed: ["profiles"] });
  await t.form.save();
  expect(t.form.message).toContain(fixture.changed.profileName);
  expect(t.form.message).toContain(fixture.changed.replaceAllProfiles);
  t.answer();
  await t.form.save();
  expect(t.sent().profiles).toEqual([{ ...own[0], from: 2 }, { name: "codex", command: "codex --search" }, { from: 1, name: fixture.profiles.notes, directory: "/other" }]);
});

test("a recorded key is added, a wrong one waits on, and Esc ends only the recording", async () => {
  const t = await open();
  t.form.record("new_tab");
  expect(press(t.form, "Control", { ctrlKey: true })).toBe(true);
  expect(t.form.recording).toBe("new_tab");
  press(t.form, "a");
  expect([t.form.recording, t.form.unusable]).toEqual(["new_tab", true]);
  press(t.form, "c", { ctrlKey: true });
  expect(t.form.recording).toBe("new_tab");
  press(t.form, "Escape");
  expect(t.form.recording).toBeUndefined();
  expect(t.close).not.toHaveBeenCalled();
  expect(press(t.form, "Escape", { repeat: true })).toBe(true);
  expect(t.close).not.toHaveBeenCalled();
  t.form.record("new_tab");
  expect(press(t.form, "Tab")).toBe(false);
  expect(t.form.recording).toBeUndefined();
  t.form.record("new_tab");
  expect(press(t.form, "Tab", { shiftKey: true })).toBe(false);
  expect(t.form.recording).toBeUndefined();
  t.form.record("new_tab");
  expect(t.form.unusable).toBe(false);
  expect(press(t.form, "F5")).toBe(true);
  expect(press(t.form, "F5", { repeat: true })).toBe(true);
  expect(press(t.form, "F5")).toBe(false);
  expect(t.form.keysOf("new_tab").names).toEqual(["Ctrl+Shift+T", "F5"]);
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ "keys.new_tab": ["Ctrl+Shift+T", "F5"] });
});

test("keys are removed, given back their default and unchanged after a way there and back", async () => {
  const t = await open(settingsForm({ keys: { search: ["ctrl+shift+f", "f3"], copy: [] } }));
  expect(t.form.keysOf("search")).toMatchObject({ names: ["Ctrl+Shift+F", "F3"], isSet: true });
  expect(t.form.keysOf("copy")).toMatchObject({ names: [], isSet: true, taken: [] });
  expect(t.form.keysOf("rename")).toMatchObject({ names: ["F2"], isSet: false });
  t.form.removeKey("search", "F3");
  t.form.addKey("search", "F3");
  t.form.addKey("rename", "F4");
  t.form.removeKey("rename", "F4");
  expect(t.form.keysOf("rename").isSet).toBe(false);
  await t.form.save();
  expect(t.save).not.toHaveBeenCalled();
  t.form.setKeys("copy", null);
  t.form.removeKey("rename", "F2");
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ "keys.copy": null, "keys.rename": [] });
});

test("two actions with the same key both say so and are not saved", async () => {
  const t = await open();
  t.form.addKey("new_tab", "F9");
  t.form.addKey("search", "F9");
  expect(t.form.keysOf("new_tab").doubles).toEqual([fixture.shortcuts.conflictsWithSearch]);
  expect(t.form.keysOf("search").doubles).toEqual([fixture.shortcuts.conflictsWithNewTab]);
  await t.form.save();
  expect(t.save).not.toHaveBeenCalled();
  expect(t.form.section).toBe("keys");
  t.form.removeKey("search", "F9");
  expect(t.form.keysOf("new_tab").doubles).toEqual([]);
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ "keys.new_tab": ["Ctrl+Shift+T", "F9"] });
});

test("a double of the file stops no other change until one of the two is touched", async () => {
  const t = await open(settingsForm({ keys: { new_tab: ["F9"], search: ["F9"] } }));
  expect(t.form.keysOf("search").doubles).toEqual([]);
  t.form.addKey("paste", "F8");
  t.answer({ form: settingsForm({ keys: { new_tab: ["F9"], search: ["F9"], paste: ["Ctrl+V", "F8"] } }) });
  await t.form.save();
  expect(t.sent().values).toEqual({ "keys.paste": ["Ctrl+V", "F8"] });
  t.form.addKey("search", "F10");
  expect(t.form.keysOf("new_tab").doubles).toHaveLength(1);
  await t.form.save();
  expect(t.save).toHaveBeenCalledOnce();
});

test("a default that another action has now is shown as taken and is no double", async () => {
  const t = await open();
  t.form.addKey("rename", defaultKeys.new_tab[0]!);
  expect(t.form.keysOf("new_tab")).toEqual({
    names: [], isSet: false, doubles: [], taken: [fixture.shortcuts.defaultUsedByRename],
  });
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ "keys.rename": ["F2", "Ctrl+Shift+T"] });
});

const editor = "C:\\Program Files\\Editor\\editor.exe";

test.each(["en", "ja"] as const)("link choices and Codex workspace warning in %s", async locale => {
  const { form, ws } = await open();
  ws.language = { locale, preference: locale };
  form.section = "links";
  const preview = () => render(SettingsFields, { props: { form, ws } }).body;
  const body = preview();
  expect(form.value("links.codex_paths")).toBe(false);
  expect(body).toContain(ws.words.settingNames["links.codex_paths"]);
  expect(body).toContain(ws.words.codexPathsNote);
  expect(body).toContain(ws.words.linkAddExtension);
  for (const kind of ["html", "markdown", "text", "image", "web", "commit"] as const) {
    const key = `links.${kind}` as const;
    expect(form.value(key)).toBe(kind === "web" ? "windows" : "tavluk");
    expect(body).toContain(ws.words.settingNames[key]);
    const options = body.split(`id="${key}"`)[1]!.split("</select>")[0]!;
    expect(options.includes(ws.words.linkActions.tavluk)).toBe(kind !== "web");
    expect(options.includes(ws.words.linkActions.windows)).toBe(kind !== "commit");
    expect(options).toContain(ws.words.linkActions.none);
    expect(options).toContain(ws.words.linkActions.command);
  }
  expect(body).not.toContain("<textarea");
  form.setExtension(0, ["ts", editor, "--flag", "a b"]);
  const custom = preview();
  expect(custom).toContain(editor);
  expect(custom).toContain("--flag\na b");
  expect(custom).toContain(ws.words.linkCommandNote);
  form.setExtension(0);
  expect(form.unsaved).toBe(false);
});

test.each(["en", "ja"] as const)("an unreadable extension list stays protected in %s", async locale => {
  const { form, ws } = await open(settingsForm({ invalid: ["links.extensions"] }));
  ws.language = { locale, preference: locale };
  form.section = "links";
  const body = render(SettingsFields, { props: { form, ws } }).body;
  expect(body).toContain("tavluk.toml");
  expect(body).not.toContain(ws.words.linkAddExtension);
  expect(body).toContain(ws.words.settingNames["links.codex_paths"]);
});

test("link edits keep arguments separate and save only changed categories and extension rules", async () => {
  const t = await open(settingsForm({ values: { "links.extensions": [["txt", "none"]] } }));
  const command = [editor, "--arg", "a b", "--arg"];
  t.form.set("links.web", "none");
  t.form.set("links.image", "windows");
  t.form.set("links.commit", command);
  t.form.set("links.codex_paths", true);
  t.form.setExtension(1, ["md", "windows"]);
  t.form.setExtension(2, ["ts", ...command]);
  t.form.setExtension(0);
  t.answer();
  await t.form.save();
  expect(t.sent()).toEqual({ values: {
    "links.web": "none", "links.image": "windows", "links.commit": command, "links.codex_paths": true,
    "links.extensions": [["md", "windows"], ["ts", ...command]],
  }, stamps: t.stamps });
});

test("extension errors identify the specific rows and prevent saving", async () => {
  const { form, ws, save } = await open();
  for (const name of ["", ".ts", "TS", "t s", "é"]) {
    form.setExtension(0, [name, "windows"]);
    await form.save();
    expect(form.wrong["links.extensions.0"]).toBe(ws.words.linkExtensionError);
  }
  form.setExtension(0, ["md", "windows"]);
  form.setExtension(1, ["md", "editor.exe"]);
  await form.save();
  expect(form.section).toBe("links");
  expect(form.wrong["links.extensions.1"]).toBe(ws.words.linkExtensionDuplicate);
  expect(form.wrong["links.extensions.1.action"]).toBe(ws.words.linkProgramError);
  expect(save).not.toHaveBeenCalled();
  form.setExtension(1, ["ts", editor]);
  expect(form.wrong).toEqual({});
});

test("custom apps need an absolute local executable and bounded arguments", async () => {
  const { form, ws, save } = await open();
  for (const path of ["", "editor.exe", "C:editor.exe", "\\\\server\\share\\editor.exe", "C:\\edit.bat"]) {
    form.set("links.text", [path]);
    await form.save();
    expect(form.wrong["links.text"]).toBe(ws.words.linkProgramError);
  }
  for (const args of [Array(64).fill("-x"), ["é".repeat(4100)]]) {
    form.set("links.text", [editor, ...args]);
    await form.save();
    expect(form.wrong["links.text"]).toBe(ws.words.linkCommandLimit);
  }
  expect(save).not.toHaveBeenCalled();
});

test("an extension conflict keeps the draft and adopts the new settings for other links", async () => {
  const key = "links.extensions";
  const t = await open(settingsForm({ stamps: { [key]: "1" } }));
  t.form.setExtension(0, ["md", "none"]);
  const stamps = { [key]: "2" };
  const form = settingsForm({ stamps, values: { [key]: [["txt", "windows"]], "links.web": "none" } });
  t.answer({ form, saved: undefined, changed: [key] });
  await t.form.save();
  expect(t.form.message).toBe(t.ws.words.settingsChanged([t.ws.words.settingNames[key]]));
  expect(t.form.value("links.web")).toBe("none");
  t.answer();
  await t.form.save();
  expect(t.sent()).toEqual({ stamps, values: { [key]: [["md", "none"]] } });
});

test("an unreadable list after a conflict lets the user discard only the extension draft", async () => {
  const key = "links.extensions";
  const t = await open();
  t.form.section = "links";
  t.form.setExtension(0, ["md", "none"]);
  t.form.set("links.codex_paths", true);
  const form = settingsForm({ invalid: [key] });
  t.answer({ form, saved: undefined, changed: [key] });
  await t.form.save();
  expect(t.form.extensions).toEqual([["md", "none"]]);
  const preview = () => render(SettingsFields, { props: { form: t.form, ws: t.ws } }).body;
  expect(preview()).toContain(t.ws.words.linkDiscardExtensions);
  t.form.discardExtensions();
  expect(preview()).not.toContain(t.ws.words.linkDiscardExtensions);
  t.answer();
  await t.form.save();
  expect(t.sent().values).toEqual({ "links.codex_paths": true });
});
