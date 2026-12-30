<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { Workspace } from "./lib/workspace.svelte";
  import type { ImageChange, QuestionReceived, Update } from "./lib/ipc";
  import { containing } from "./lib/model";
  import { fontFamily } from "./lib/settings";
  import Pane from "./components/Pane.svelte";
  import OpenImage from "./components/OpenImage.svelte";
  import LinkTarget from "./components/LinkTarget.svelte";
  import TabStrip from "./components/TabStrip.svelte";
  import TerminalView from "./components/TerminalView.svelte";
  import StartPane from "./components/StartPane.svelte";
  import Notices from "./components/Notices.svelte";
  import QuestionReplies from "./components/QuestionReplies.svelte";
  import ForegroundNotices from "./components/ForegroundNotices.svelte";
  import NewTab from "./components/NewTab.svelte";
  import AgentReview from "./components/AgentReview.svelte";
  import Settings from "./components/Settings.svelte";
  import Confirm from "./components/Confirm.svelte";
  import IconEditor from "./components/IconEditor.svelte";
  import Icon from "./components/Icon.svelte";

  const ws = new Workspace();
  let current = $derived(ws.active && ws.sessions.get(ws.active.id));
  const questionRepliesEnabled = $derived(ws.settings.agent_replies || ws.settings.codex_questions);

  $effect(() => {
    if (ws.ready && !ws.quitting) ws.saver?.changed(ws.layout);
  });

  $effect(() => { document.documentElement.lang = ws.locale; });
  $effect(() => { document.documentElement.style.fontFamily = fontFamily(ws.settings.app.font_families); });

  $effect(() => {
    const enabled = ws.ready && ws.settings.agent_settings && !ws.sessions.streamError && !ws.quitting;
    untrack(() => { void ws.reviews.configure(!!enabled); });
  });

  $effect(() => {
    if (!ws.ready) return;
    const enabled = questionRepliesEnabled;
    untrack(() => { void ws.questionReplies.configure(!!enabled); });
  });

  function focus() {
    ws.focused = document.hasFocus() && !document.hidden;
    ws.seen();
    if (ws.focused) void ws.questionReplies.refresh();
  }

  onMount(() => {
    const win = getCurrentWindow();
    let mounted = true;
    const off: Promise<UnlistenFn>[] = [
      listen<number>("request-close", e => {
        void ws.windowClose(e.payload, connected, () => win.destroy()).catch(ws.report);
      }),
      listen<[number, number]>("select-tab", e => ws.activate(...e.payload)),
      listen("notification-failed", ws.notificationError),
      listen<QuestionReceived | null>("live-questions", e => ws.questionsChanged(e.payload)),
      listen<string>("open-question", e => {
        void ws.openQuestionFromNotification(e.payload);
      }),
      listen<string>("show-question", e => {
        void ws.openQuestionFromNotification(e.payload, true);
      }),
      listen("agent-reviews", () => { void ws.reviews.refresh(); }),
      listen<[number, number]>("ambiguous-requests", ({ payload: [id, generation] }) => ws.reportAmbiguousRequests(id, generation)),
      listen<ImageChange>("image-change", e => ws.previews.change(e.payload)),
      listen<Update>("update", e => ws.pendingUpdate = e.payload),
    ];
    const registered = Promise.all([
      ...off.map(listener => listener.catch(ws.report)),
      ws.letters.listenForChanges(change => listen("letters", change)),
    ]);
    window.addEventListener("keydown", ws.unlockNoticeSound, true);
    window.addEventListener("pointerup", ws.unlockNoticeSound, true);
    window.addEventListener("keydown", ws.key, true);
    focus();
    const connected = registered.then(() => { if (mounted) return ws.attach(); });
    void connected.then(async () => {
      await tick();
      if (!mounted) return;
      ws.focus();
      if (import.meta.env.MODE === "e2e") {
        const { expose } = await import("./lib/e2e");
        expose(ws);
      }
    });
    return () => {
      mounted = false;
      for (const listener of off) void listener.then(unlisten => unlisten()).catch(ws.report);
      window.removeEventListener("keydown", ws.unlockNoticeSound, true);
      window.removeEventListener("pointerup", ws.unlockNoticeSound, true);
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
        {@const key = ws.keymap.keys.new_tab[0]}
        <button onclick={() => ws.newTab()}>{ws.words.newTab} {#if key}<kbd>{key}</kbd>{/if}</button>
      {:else}
        <p>{ws.words.connecting}</p>
      {/if}
    </div>
  {/if}
  <div class="overlays">
    <div class="bottom-cards">
      <aside class="messages" aria-live="polite">
        {#each ws.alerts as alert (alert.id)}
          <div role="alert">{alert.text}
            <button aria-label={ws.words.closeMessage} onclick={() => {
              ws.dismissAlert(alert);
              ws.focus();
            }}>
              <Icon name="close"/>
            </button>
          </div>
        {/each}
        {#if ws.sessions.streamError}
          <div role="alert">{ws.words.retryingOutput} {ws.sessions.streamError}</div>
        {/if}
        {#if current?.warning}
          <div role="alert">{current.warning}
            <button aria-label={ws.words.closeMessage} onclick={() => { current?.dismissWarning(); ws.focus(); }}><Icon name="close"/></button>
          </div>
        {/if}
        {#if current?.error}
          <div role="alert">{current.error}
            <button aria-label={ws.words.closeMessage} onclick={() => { current?.dismissError(); ws.focus(); }}><Icon name="close"/></button>
          </div>
        {/if}
      </aside>
      <ForegroundNotices {ws}/>
      {#if questionRepliesEnabled && ws.ready}<QuestionReplies {ws}/>{/if}
    </div>
    {#if current?.target}<LinkTarget target={current.target} hint={ws.words.linkTargetHint(current.targetHint)}/>{/if}
  </div>
</main>
{#if ws.view}<Pane {ws}/>{/if}
{#if ws.openingImage}<OpenImage {ws} tab={ws.openingImage}/>{/if}
{#if ws.creating}<NewTab {ws} request={ws.creating}/>{/if}
{#if ws.reviews.visible}<AgentReview {ws}/>{/if}
{#if ws.configuring}<Settings {ws} request={ws.configuring}/>{/if}
{#if ws.iconEditor}<IconEditor {ws} request={ws.iconEditor}/>{/if}
{#if ws.confirm}<Confirm {ws}/>{/if}
