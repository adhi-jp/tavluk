<script lang="ts">
  import { onMount, tick } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { Workspace } from "./lib/workspace.svelte";
  import { ipc, type ImageChange, type Update } from "./lib/ipc";
  import { containing } from "./lib/model";
  import Preview from "./components/Preview.svelte";
  import OpenImage from "./components/OpenImage.svelte";
  import LinkTarget from "./components/LinkTarget.svelte";
  import TabStrip from "./components/TabStrip.svelte";
  import TerminalView from "./components/TerminalView.svelte";
  import StartPane from "./components/StartPane.svelte";
  import Notices from "./components/Notices.svelte";
  import NewTab from "./components/NewTab.svelte";
  import Confirm from "./components/Confirm.svelte";
  import Icon from "./components/Icon.svelte";

  const ws = new Workspace();
  let current = $derived(ws.active && ws.sessions.get(ws.active.id));

  $effect(() => {
    if (ws.ready && !ws.quitting) ws.saver?.changed(ws.layout);
  });

  function focus() {
    ws.focused = document.hasFocus() && !document.hidden;
    ws.seen();
  }

  onMount(() => {
    const win = getCurrentWindow();
    const off: Promise<UnlistenFn>[] = [
      listen<number>("request-close", e => {
        void ipc.acknowledgeClose(e.payload).then(current => {
          if (current) ws.requestExit(() => win.destroy());
        }).catch(ws.report);
      }),
      listen<[number, number]>("select-tab", e => ws.activate(...e.payload)),
      listen("notification-failed", ws.notificationError),
      listen("letters", () => ws.letters.change()),
      listen<ImageChange>("image-change", e => ws.previews.change(e.payload)),
      listen<Update>("update", e => ws.pendingUpdate = e.payload),
    ];
    const registered = Promise.all(off.map(listener => listener.catch(ws.report)));
    window.addEventListener("keydown", ws.key, true);
    focus();
    void registered.then(() => ws.attach()).then(async () => {
      await tick();
      ws.focus();
      if (import.meta.env.MODE === "e2e") {
        const { expose } = await import("./lib/e2e");
        expose(ws);
      }
    });
    return () => {
      for (const listener of off) void listener.then(unlisten => unlisten()).catch(ws.report);
      window.removeEventListener("keydown", ws.key, true);
      ws.stop();
    };
  });
</script>

<svelte:window onfocus={focus} onblur={() => ws.focused = false}/>
<svelte:document onvisibilitychange={focus}/>

<TabStrip {ws}/>
<main inert={ws.quitting}>
  {#each ws.sessions.tabs as tab (tab.key.id)}
    <TerminalView {tab} visible={current === tab} font={ws.font}
      collapsed={!!containing(ws.layout, tab.key.id)?.collapsed}/>
  {/each}
  {#if ws.active?.kind === "notices"}
    <Notices {ws}/>
  {:else if ws.active && !current}
    <StartPane {ws} entry={ws.active}/>
  {:else if !ws.active}
    <div class="empty">
      <Icon name="terminal" size={30}/>
      {#if ws.ready}
        <button onclick={() => ws.repeat()}>新しいタブ <kbd>Ctrl + Shift + T</kbd></button>
      {:else}
        <p>接続中…</p>
      {/if}
    </div>
  {/if}
  <aside class="messages" aria-live="polite">
    {#each ws.messages as message}
      <div role="alert">{message}
        <button aria-label="メッセージを閉じる" onclick={() => {
          ws.messages = ws.messages.filter(m => m !== message);
          ws.focus();
        }}>
          <Icon name="close"/>
        </button>
      </div>
    {/each}
    {#if ws.sessions.streamError}
      <div role="alert">出力を再取得しています。 {ws.sessions.streamError}</div>
    {/if}
    {#if current?.warning}
      <div role="alert">{current.warning}
        <button aria-label="メッセージを閉じる" onclick={() => { if (current) current.warning = ""; ws.focus(); }}><Icon name="close"/></button>
      </div>
    {/if}
    {#if current?.error}
      <div role="alert">{current.error}
        <button aria-label="メッセージを閉じる" onclick={() => { if (current) current.error = ""; ws.focus(); }}><Icon name="close"/></button>
      </div>
    {/if}
  </aside>
  {#if current?.target}<LinkTarget target={current.target}/>{/if}
</main>
{#if ws.picture}
  {#key ws.picture.info.id}
    <Preview {ws} picture={ws.picture}/>
  {/key}
{/if}
{#if ws.openingImage}<OpenImage {ws} tab={ws.openingImage}/>{/if}
{#if ws.creating}<NewTab {ws} group={ws.creating}/>{/if}
{#if ws.confirm}<Confirm {ws}/>{/if}
