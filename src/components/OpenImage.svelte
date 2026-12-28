<script lang="ts">
  import { onMount, tick } from "svelte";
  import { ipc, type Recent } from "../lib/ipc";
  import { modified, pathInput } from "../lib/preview.svelte";
  import { folder } from "../lib/model";
  import { operationText, type OperationMessage } from "../lib/operation-message";
  import type { Tab } from "../lib/sessions.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws, tab }: { ws: Workspace; tab: Tab } = $props();
  let dialog: HTMLDialogElement;
  let path = $state("");
  let working = $state(false);
  let error = $state.raw<string | OperationMessage>("");
  const errorText = $derived(typeof error === "string" ? error : operationText(error, ws.words));
  let listError = $state(false);
  let recent = $state.raw<Recent>();
  let index = $state(-1);

  onMount(() => {
    dialog.showModal();
    ws.focus("imagePath");
    void ipc.recent(tab.git.location()).then(result => recent = result).catch(() => listError = true);
  });

  function dismiss() {
    if (working) ws.previews.cancel(tab.key.id);
    dialog.close();
    ws.openingImage = undefined;
    void tick().then(() => ws.focus());
  }

  async function open(value: string) {
    if (working || !value || !dialog.open) return;
    working = true;
    error = "";
    try {
      if (await ws.openImage(tab.git.location(), [value])) dismiss();
    } catch (e) {
      error = String(e);
      // The button that started this was disabled and lost the focus.
      void tick().then(() => ws.focus("imagePath"));
    } finally { working = false; }
  }

  async function pick() {
    try {
      const result = await ipc.pickImage();
      if (result) await open(result);
    } catch { error = { key: "pickFileFailed" }; }
  }

  function navigate(event: KeyboardEvent) {
    if (!recent?.images.length || event.isComposing || event.keyCode === 229) return;
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    index = Math.max(-1, Math.min(recent.images.length - 1, index + (event.key === "ArrowDown" ? 1 : -1)));
    if (index >= 0) document.getElementById("recent-" + index)?.scrollIntoView({ block: "nearest" });
  }
</script>

<dialog bind:this={dialog} class="open-image" aria-labelledby="image-title" oncancel={dismiss}>
  <form onsubmit={event => {
    event.preventDefault();
    void open(recent?.images[index]?.path ?? pathInput(path));
  }}>
    <h2 id="image-title"><Icon name="image" size={20}/>{ws.words.openImage}</h2>
    <label for="image-path">{ws.words.path}</label>
    <div class="path">
      <input id="image-path" spellcheck="false" placeholder={ws.words.imagePathPlaceholder} bind:value={path}
        role="combobox" aria-controls="recent" aria-expanded={!!recent?.images.length}
        aria-activedescendant={index >= 0 ? "recent-" + index : undefined}
        readonly={working} oninput={() => index = -1} onkeydown={navigate}/>
      <button type="button" disabled={working} aria-label={ws.words.pickFile} title={ws.words.pickFile}
        onclick={pick}><Icon name="folder" size={18}/></button>
    </div>
    <h3>{ws.words.recentImagesDay}</h3>
    {#if listError}<p>{ws.words.imageListFailed}</p>
    {:else if !recent}<p>{ws.words.searching}</p>
    {:else}
      {#if recent.incomplete}<p>{ws.words.imageListIncomplete}</p>{/if}
      {#if !recent.images.length}<p>{ws.words.noRecentImages}</p>{/if}
    {/if}
    <div role="listbox" id="recent" aria-label={ws.words.recentImages} tabindex="-1" onkeydown={navigate}>
      {#each recent?.images ?? [] as item, i (i)}
        {@const name = folder(item.path)}
        <button type="button" role="option" id={"recent-" + i} aria-selected={i === index}
          disabled={working} title={item.path} tabindex="-1" onclick={() => open(item.path)}>
          <span class="name">{name}</span><time>{modified(item.modified, ws.locale)}</time>
          <small class="name">{item.path.slice(0, -name.length)}</small>
        </button>
      {/each}
    </div>
    {#if errorText}<p role="alert" class="problem">{errorText}</p>{/if}
    <div class="buttons">
      <button type="button" onclick={dismiss}>{ws.words.cancel}</button>
      <button class="primary" disabled={working || (index < 0 && !pathInput(path))}>
        {working ? ws.words.checking : ws.words.open}
      </button>
    </div>
  </form>
</dialog>
