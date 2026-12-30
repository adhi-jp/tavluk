<script lang="ts">
  import CustomIcon from "./CustomIcon.svelte";
  import { onMount, tick, untrack } from "svelte";
  import { ipc, type Checked, type Shell } from "../lib/ipc";
  import { folder, shellName } from "../lib/model";
  import { OpenTabError, operationText, type OperationMessage } from "../lib/operation-message";
  import { candidates, environment, filter, isPath, type Place } from "../lib/places";
  import { selectedPreset, type Preset } from "../lib/settings";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";
  import ShellOptions from "./ShellOptions.svelte";

  let { ws, request }: { ws: Workspace; request: NonNullable<Workspace["creating"]> } = $props();
  let dialog: HTMLDialogElement;
  let input = $state<HTMLInputElement>();
  // The tabs and the settings can change while the dialog is open.
  const { tabs, profiles, start, preset } = untrack(() => ({
    tabs: ws.places(), profiles: ws.settings.profiles.filter(p => p.command), start: request.place ?? ws.settings.new_tab,
    preset: request.preset,
  }));
  // The settings can also change while the folder is checked. What the user chose in the menu stays.
  const picked = selectedPreset(profiles, preset);
  const presets = picked && !profiles.includes(picked) ? [...profiles, picked] : profiles;
  let shell = $state<Shell>(start.shell);
  let text = $state(start.directory);
  let typed = $state(start.directory);
  let edited = $state(false);
  let chosen = $state.raw<Place | undefined>(untrack(() => request.place));
  let recent = $state.raw<Place[]>();
  let program = $state.raw<"shell" | "other" | Preset>(picked ?? "shell");
  let icon = $derived(typeof program === "object" ? program.icon
    : program === "shell" && !preset?.command ? preset?.icon : undefined);
  let other = $state("");
  let name = $state(preset && !preset.command && preset.name !== shellName(start.shell) ? preset.name : "");
  let target = $state(untrack(() => request.group.id));
  let more = $state(false);
  let error = $state.raw<string | OperationMessage>(untrack(() => request.problem ?? ""));
  const errorText = $derived(typeof error === "string" ? error : operationText(error, ws.words));
  let working = $state(false);
  let question = $state.raw<Checked | undefined>(untrack(() => request.checked));

  const places = $derived(candidates([...tabs, ...recent ?? []], ws.defaultWsl));
  const matches = $derived(filter(places, edited ? typed : ""));
  const place = $derived.by((): Place | undefined => {
    if (chosen) return chosen;
    if (isPath(text)) return { shell, directory: text };
    if (edited && text && recent && matches.length === 1) return matches[0];
  });
  const index = $derived(matches.findIndex(m => m.directory === place?.directory &&
    environment(m.shell) === environment(place.shell)));
  const shown = $derived(place?.shell ?? shell);
  const windows = $derived(!shown.startsWith("wsl"));
  const command = $derived(typeof program === "object" ? program.command : program === "other" ? other.trim() : undefined);
  const missing = $derived.by(() => {
    if (!place) {
      if (!text) return ws.words.enterFolder;
      if (!recent) return ws.words.searching;
      return matches.length ? ws.words.chooseFolder : ws.words.noFolder;
    }
    return program === "other" && !command ? ws.words.enterCommand : "";
  });

  const label = (value: Shell) => value === "wsl" ? ws.words.wslDefault : shellName(value);
  const opens = (value: Place) => ws.words.opens(label(value.shell), value.directory, command);

  onMount(() => {
    dialog.showModal();
    input?.select();
    void ipc.recentFolders().then(list => recent = list).catch(e => {
      recent = [];
      error ||= String(e);
    });
    void ws.loadDistributions().then(() => {
      if (ws.distributionsFailed && !windows) error ||= { key: "distributionsFailed" };
    });
  });

  function choose(value: Place) {
    chosen = value;
    text = value.directory;
    error = "";
  }

  function edit() {
    if (chosen) shell = chosen.shell;
    chosen = undefined;
    typed = text;
    edited = true;
    error = "";
  }

  function setFolder(value: string) {
    chosen = undefined;
    text = typed = value;
    edited = false;
    error = "";
  }

  function changeShell(next: Shell) {
    if (environment(next) === environment(shown)) {
      if (place) chosen = { ...place, shell: next };
    } else {
      // A path that was typed for the other system waits for its shell.
      const fits = next.startsWith("wsl") ? windows && text.startsWith("/") : !windows && /^([a-z]:|\\\\)/i.test(text);
      setFolder(fits ? text : "~");
    }
    shell = next;
    error = "";
  }

  function navigate(e: KeyboardEvent) {
    if (e.isComposing || e.keyCode === 229 || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
    e.preventDefault();
    const next = Math.min(matches.length - 1, index + (e.key === "ArrowDown" ? 1 : -1));
    if (next < 0) {
      chosen = undefined;
      text = typed;
      return;
    }
    choose(matches[next]!);
    document.getElementById("place-" + next)?.scrollIntoView({ block: "nearest" });
  }

  function key(e: KeyboardEvent) {
    // A held Enter must not run through the form and its question.
    if (e.key !== "Enter") return;
    if (e.repeat) e.preventDefault();
    else if (e.target instanceof HTMLSelectElement) {
      // Enter would unfold the list. Space still does.
      e.preventDefault();
      e.target.form?.requestSubmit();
    }
  }

  async function fail(e: unknown) {
    error = e instanceof OpenTabError ? { key: e.key } : e instanceof Error ? e.message : String(e);
    question = undefined;
    working = false;
    await tick();
    input?.focus();
  }

  // A check of a sleeping distribution or a dead share can take long: the user may leave before it ends.
  let left = false;

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!place || missing || working) return;
    chosen = place;
    working = true;
    error = "";
    try {
      const checked = await ws.checkPlace(place, place.reported);
      if (left || !dialog.open) return;
      if (checked.undecided) question = checked;
      else await open(checked);
      working = false;
    } catch (e) {
      if (!left) void fail(e);
    }
  }

  async function open(checked: Checked, trusted?: boolean) {
    const to = ws.layout.groups.find(g => g.id === target);
    if (!to) {
      more = true;
      throw new OpenTabError("groupRemoved", ws.words);
    }
    const profile = typeof program === "object" ? program.name : undefined;
    ws.open({ shell: shown, directory: checked.directory, name: name.trim() || profile, command, icon }, checked, to, trusted);
    dialog.close();
    ws.creating = undefined;
    await tick();
    ws.focus();
  }

  async function back() {
    question = undefined;
    await tick();
    input?.select();
  }

  function closed() {
    left = true;
    ws.creating = undefined;
    void tick().then(() => ws.focusAfterCancel());
  }
</script>

<dialog class="new-tab" aria-labelledby="new-title" aria-describedby={question && "trust-text"} bind:this={dialog}
  onclose={closed} onkeydown={key}>
  {#if question?.undecided}
    {@const { path, repository } = question.undecided}
    <h2 id="new-title">{ws.words.confirmTrust}</h2>
    <div id="trust-text">
      <p class="place"><bdi>{path}</bdi></p>
      <p class="where">{ws.shellLabel(shown)}</p>
      <p>{ws.words.trustFolderNote}{repository ? ws.words.wholeRepository : ""}</p>
      {#if chosen}<p>{ws.words.eitherWay(opens(chosen))}</p>{/if}
    </div>
    <div class="buttons">
      <button type="button" onclick={back} {@attach node => node.focus()}>{ws.words.back}</button>
      <button type="button" onclick={() => open(question!, false).catch(fail)}>{ws.words.openWithoutTrust}</button>
      <button type="button" class="primary" onclick={() => open(question!, true).catch(fail)}>{ws.words.trustAndOpen}</button>
    </div>
  {:else}
    <form onsubmit={submit}>
      <h2 id="new-title">{ws.words.newTab}</h2>
      <div class="fields">
        <fieldset disabled={working}>
          <label>{ws.words.state.shell}
            <select aria-describedby="select-keys" value={shown} onchange={e => changeShell(e.currentTarget.value as Shell)}>
              <ShellOptions {ws} shell={shown}/>
            </select>
          </label>
          <div>
            <label for="directory">{ws.words.startDirectory}</label>
            <div class="path">
              <input id="directory" bind:this={input} bind:value={text} spellcheck="false" autocomplete="off"
                placeholder={ws.words.folderPlaceholder} role="combobox" aria-autocomplete="list" aria-controls="places"
                aria-expanded={!!matches.length} aria-activedescendant={index >= 0 ? "place-" + index : undefined}
                oninput={edit} onkeydown={navigate}/>
              {#if windows}
                <button type="button" aria-label={ws.words.pickFolder} title={ws.words.pickFolder}
                  onclick={async () => {
                    try {
                      const path = await ipc.pick();
                      if (!path || !windows) return;
                      shell = shown;
                      setFolder(path);
                      input?.focus();
                    } catch { error = { key: "pickFolderFailed" }; }
                  }}><Icon name="folder" size={18}/></button>
              {/if}
            </div>
            <p class="found" role="status">{places.length ? ws.words.folderCount(matches.length) : ""}</p>
            <div role="listbox" id="places" aria-label={ws.words.folderCandidates} tabindex="-1" hidden={!matches.length}>
              {#each matches as item, i (item)}
                {@const last = folder(item.directory)}
                <button type="button" role="option" id={"place-" + i} aria-selected={i === index} title={item.directory}
                  tabindex="-1" onclick={() => { choose(item); input?.focus(); }}>
                  <bdi class="name">{last}</bdi><bdi class="parent">{item.directory}</bdi>
                  <span class="where">{label(item.shell)}</span>
                </button>
              {/each}
            </div>
          </div>
          <label>{ws.words.runs}
            <select aria-describedby="select-keys" bind:value={program}>
              <option value="shell">{ws.words.shellOnly}</option>
              {#each presets as preset (preset)}<option value={preset}>{preset.name}</option>{/each}
              <option value="other">{ws.words.otherCommand}</option>
            </select>
          </label>
          {#if program === "other"}
            <input bind:value={other} aria-label={ws.words.startupCommand} placeholder={ws.words.startupCommand} spellcheck="false"/>
          {/if}
          <div><button type="button" onclick={() => ws.iconEditor = { value: icon, apply: value => icon = value }}>
            <CustomIcon value={icon}/>{ws.words.changeIcon}
          </button></div>
          <details bind:open={more}>
            <summary>{ws.words.nameAndGroup}</summary>
            <div class="pair">
              <label>{ws.words.tabName}
                <input bind:value={name} placeholder={typeof program === "object" ? program.name : shellName(shown)}/>
              </label>
              <label>{ws.words.group}
                <select aria-describedby="select-keys" bind:value={target}>
                  {#each ws.layout.groups as g (g.id)}<option value={g.id}>{g.name}</option>{/each}
                </select>
              </label>
            </div>
          </details>
        </fieldset>
      </div>
      <p class="opens" role="status">{missing || (place && opens(place))}</p>
      {#if errorText}<p class="problem" role="alert">{errorText}</p>{/if}
      <div class="buttons">
        <span class="select-keys" id="select-keys">{missing || working ? ws.words.selectList : ws.words.selectKeys}</span>
        <button type="button" onclick={() => dialog.close()}>{ws.words.cancel}</button>
        <button type="submit" class="primary" disabled={working || !!missing}>{working ? ws.words.checking : ws.words.open}</button>
      </div>
    </form>
  {/if}
</dialog>
