<script lang="ts">
  import { ipc, type Shell } from "../lib/ipc";
  import type { LanguagePreference } from "../lib/language";
  import { fontFamily, soundKinds, type SettingKey } from "../lib/settings";
  import { ranges, settingNames, type NumberKey, type SettingsForm } from "../lib/settings-form.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Hint, { described } from "./Hint.svelte";
  import Icon from "./Icon.svelte";
  import SettingsFonts from "./SettingsFonts.svelte";
  import SettingsKeys from "./SettingsKeys.svelte";
  import SettingsLinks from "./SettingsLinks.svelte";
  import SettingsProfiles from "./SettingsProfiles.svelte";
  import ShellOptions from "./ShellOptions.svelte";

  let { ws, form }: { ws: Workspace; form: SettingsForm } = $props();
  const words = $derived(ws.words);
  const names = $derived(settingNames(words));
  const locked = $derived(!!form.error || form.saving);
  const scrollSpeeds = [0, 2, 3, 5] as const;
  // The sample leaves out the space above its first line, which would fill the box with a large text.
  const lineHeight = $derived(form.form ? form.number("terminal.line_height") : 1);
  const windows = $derived(!!form.form && !String(form.value("new_tab.shell")).startsWith("wsl"));
  const otherKey = $derived(!!form.form?.hasKey && (!form.form.keyFits || !!form.newAddress));
  const keyNote = $derived(otherKey && !form.key && !form.forgetKey ? words.keyOfAddress : undefined);
  const soundVolume = $derived(form.validNumber("notifications.sound_volume"));

  function previewSound(event: MouseEvent & { currentTarget: HTMLButtonElement }) {
    const button = event.currentTarget;
    const volume = soundVolume;
    void ws.previewNoticeSound(event, volume, () => button.isConnected && !button.matches(":disabled") &&
      !form.question && soundVolume === volume);
  }

  async function pick() {
    try {
      const path = await ipc.pick();
      if (path && windows) form.set("new_tab.directory", path);
    } catch { form.message = words.pickFolderFailed; }
  }
</script>

{#snippet number(key: NumberKey, note = "")}
  {@const { from, to, digits } = ranges[key]}
  {@const usual = form.form!.defaults[key] as number}
  {@const text = words.range(from.toFixed(digits), to.toFixed(digits), usual.toFixed(digits)) + note}
  <div class="field">
    <label for={key}>{names[key]}</label>
    <input id={key} class="number" type="number" min={from} max={to} step={digits ? 0.1 : 1} value={form.value(key)}
      {...described(key, text, form.wrong[key])} oninput={e => form.set(key, e.currentTarget.value)}/>
    <Hint id={key} note={text} problem={form.wrong[key]}/>
  </div>
{/snippet}

{#snippet toggle(key: SettingKey, note?: string, disabled = false)}
  <div class="field">
    <label class="switch"><input type="checkbox" checked={form.value(key) as boolean} {disabled} {...described(key, note, form.wrong[key])}
      onchange={event => {
        const checked = event.currentTarget.checked;
        form.set(key, checked);
        if (checked && key.startsWith("notifications.sound_")) ws.unlockNoticeSound(event, true);
      }}/>{names[key]}</label>
    <Hint id={key} {note} problem={form.wrong[key]}/>
  </div>
{/snippet}

{#snippet scrollSpeed(key: "agents.claude_scroll_speed" | "agents.codex_scroll_speed", note: string)}
  <div class="field">
    <label for={key}>{names[key]}</label>
    <select id={key} value={form.value(key)} {...described(key, note, form.wrong[key])}
      onchange={e => form.set(key, Number(e.currentTarget.value))}>
      {#each scrollSpeeds as speed (speed)}
        <option value={speed}>{words.agentScrollSpeeds[speed]}</option>
      {/each}
    </select>
    <Hint id={key} {note} problem={form.wrong[key]}/>
  </div>
{/snippet}

{#snippet text(key: SettingKey, placeholder?: string)}
  <div class="field">
    <label for={key}>{names[key]}</label>
    <input id={key} value={form.value(key) ?? ""} {placeholder} spellcheck="false" autocomplete="off"
      {...described(key, undefined, form.wrong[key])} oninput={e => form.set(key, e.currentTarget.value)}/>
    <Hint id={key} problem={form.wrong[key]}/>
  </div>
{/snippet}

{#if form.section === "general"}
  <div class="field">
    <label for="settings-language">{words.language}</label>
    <select id="settings-language" bind:value={form.language} disabled={!ws.ready || ws.savingLanguage || form.saving}>
      {#each [["system", words.systemLanguage], ["en", words.nativeNames.en], ["ja", words.nativeNames.ja]] as [LanguagePreference, string][] as [value, name] (value)}
        <option {value} lang={value === "system" ? undefined : value}>{name}</option>
      {/each}
    </select>
  </div>
{/if}
{#if form.form}
  <fieldset disabled={locked}>
    {#if form.section === "general"}
      <SettingsFonts {form} {words} key="app.font_families" note={words.appFontNote}/>
      {@render toggle("update.auto")}
      <div class="field">
        <h3>{ws.profiling.session ? words.recording : words.performance}</h3>
        <p class="hint" id="profiling-note">{words.performanceNote}</p>
        <div class="performance-controls">
          <button type="button" id="toggle-profiling" aria-describedby="profiling-note" disabled={ws.profiling.busy}
            onclick={() => ws.profiling.toggle(ws.sessions.epoch)}>
            {ws.profiling.session ? words.clearPerformance : words.recordPerformance}
          </button>
          {#if ws.profiling.session}
            <button type="button" id="save-measurements" disabled={ws.profiling.busy}
              onclick={() => ws.profiling.save()}>{words.savePerformance}</button>
          {/if}
        </div>
        {#if ws.profiling.error}<p class="problem" role="alert">{ws.profiling.error}</p>
        {:else if ws.profiling.saved}<p role="status">{words.performanceSaved}</p>{/if}
      </div>
    {:else if form.section === "terminal"}
      <div class="sample" aria-hidden="true" style:font-family={fontFamily(form.list("terminal.font_families"))}
        style:font-size={form.number("terminal.font_size") + "px"}>
        <div style:line-height={`calc(1lh * ${lineHeight})`} style:margin-top={`calc(.5lh / ${lineHeight} - .5lh)`}>{words.fontSample}<br/>{words.wideFontSample}</div>
      </div>
      <SettingsFonts {form} {words} key="terminal.font_families" note={words.terminalFontNote}/>
      {@render number("terminal.font_size")}
      {@render number("terminal.line_height")}
      {@render number("terminal.scrollback", words.scrollbackNote)}
    {:else if form.section === "newTab"}
      <p class="hint">{words.newTabNote}</p>
      <div class="field">
        <label for="new_tab.shell">{names["new_tab.shell"]}</label>
        <select id="new_tab.shell" value={form.value("new_tab.shell")} {...described("new_tab.shell", undefined, form.wrong["new_tab.shell"])}
          onchange={e => form.set("new_tab.shell", e.currentTarget.value)}>
          <ShellOptions {ws} shell={form.value("new_tab.shell") as Shell}/>
        </select>
        <Hint id="new_tab.shell" problem={form.wrong["new_tab.shell"]}/>
      </div>
      <div class="field">
        <label for="new_tab.directory">{names["new_tab.directory"]}</label>
        <div class="path">
          <input id="new_tab.directory" value={form.value("new_tab.directory")} spellcheck="false" autocomplete="off"
            {...described("new_tab.directory", undefined, form.wrong["new_tab.directory"])}
            oninput={e => form.set("new_tab.directory", e.currentTarget.value)}/>
          {#if windows}
            <button type="button" aria-label={words.pickFolder} title={words.pickFolder} onclick={pick}><Icon name="folder" size={18}/></button>
          {/if}
        </div>
        <Hint id="new_tab.directory" problem={form.wrong["new_tab.directory"]}/>
      </div>
    {:else if form.section === "profiles"}
      <SettingsProfiles {ws} {form}/>
    {:else if form.section === "notifications"}
      {@render toggle("notifications.enabled")}
      {@render toggle("notifications.agent_text", words.agentTextNote)}
      <h3>{words.foregroundSounds}</h3>
      {@render number("notifications.sound_volume", ` ${words.zeroSoundVolume}`)}
      <button type="button" class="sound-sample" disabled={!soundVolume} onclick={previewSound}>{words.playSoundSample}</button>
      {#each soundKinds as kind (kind)}
        {@render toggle(`notifications.sound_${kind}`)}
      {/each}
      <h3>{words.aiNotice}</h3>
      <p class="hint">{words.aiNoticeNote}</p>
      {@render text("notifications.ai.url", "http://127.0.0.1:11434/v1")}
      {@render text("notifications.ai.model")}
      {@render number("notifications.ai.timeout")}
      {#if form.form.keySource === "file"}
        <p>{words.keyFromFile}</p>
      {:else}
        <div class="field">
          <label for="ai-key">{words.key}</label>
          <input id="ai-key" type="password" autocomplete="off" bind:value={form.key} disabled={form.forgetKey}
            placeholder={form.form.hasKey && !otherKey ? words.keyStored : words.noKey} {...described("ai-key", keyNote)}/>
          <Hint id="ai-key" note={keyNote}/>
        </div>
      {/if}
      {#if form.form.hasKey}
        <label class="switch"><input type="checkbox" bind:checked={form.forgetKey}/>{words.forgetKey}</label>
      {/if}
    {:else if form.section === "agents"}
      <div class="field">
        <label for="agents.messages">{names["agents.messages"]}</label>
        <select id="agents.messages" value={form.value("agents.messages")} {...described("agents.messages", words.messagesNote)}
          onchange={e => form.set("agents.messages", e.currentTarget.value)}>
          {#each ["off", "group", "all"] as const as range (range)}<option value={range}>{words.messageRange[range]}</option>{/each}
        </select>
        <Hint id="agents.messages" note={words.messagesNote}/>
      </div>
      {@render toggle("agents.auto_send", words.autoSendNote, form.value("agents.messages") === "off")}
      {@render toggle("agents.early_messages", words.earlyMessagesNote, form.value("agents.messages") === "off")}
      {@render scrollSpeed("agents.claude_scroll_speed", words.claudeScrollSpeedNote)}
      {@render scrollSpeed("agents.codex_scroll_speed", words.codexScrollSpeedNote)}
      {@render toggle("agents.settings", words.agentSettingsNote)}
      {@render toggle("agents.replies", words.agentRepliesNote)}
      {@render toggle("agents.codex_questions", words.codexQuestionsNote)}
    {:else if form.section === "links"}
      {@render toggle("links.codex_paths", words.codexPathsNote)}
      <SettingsLinks {form} {words}/>
    {:else}
      <SettingsKeys {form} {words}/>
    {/if}
  </fieldset>
{/if}

<style>
  .sound-sample { justify-self: start; }
</style>
