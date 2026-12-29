<script lang="ts">
  import { tick } from "svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";
  import LetterList from "./LetterList.svelte";
  import NoticeEntry from "./NoticeEntry.svelte";

  let { ws }: { ws: Workspace } = $props();
  let unreadOnly = $state(false);
  const switchable = $derived(ws.letters.on || ws.letters.list.length > 0);
  const letters = $derived(switchable && ws.letters.selected);
  const title = $derived(letters ? "letters-title" : "history-title");
  const unread = $derived(ws.letters.unread());
  const waiting = $derived(ws.tabs.flatMap(entry => {
    const tab = ws.sessions.get(entry.id);
    return tab?.state === "blocked" && !tab.exited ? [{ entry, tab }] : [];
  }));
  const history = $derived(unreadOnly ? ws.notices.list.filter(notice => notice.unread) : ws.notices.list);
  const canRead = $derived(ws.notices.unread > 0 || ws.sessions.tabs.some(tab => typeof tab.stateNotice === "number"));
  let filter = $state<HTMLInputElement>();

  async function review(id: number) {
    const index = history.findIndex(item => item.id === id);
    ws.notices.reviewQuestion(id);
    await tick();
    // The unread filter removes the reviewed row, including the focused button.
    const target = unreadOnly ? (history[index] ?? history.at(-1))?.id : id;
    if (target === undefined) filter?.focus();
    else document.getElementById(`notice-${target}-row`)?.focus({ preventScroll: !unreadOnly });
  }

  async function showQuestion() {
    const question = ws.notices.questions[0];
    if (!question) return;
    ws.letters.selected = false;
    await tick();
    document.getElementById(`notice-${question.id}-row`)?.focus();
  }

  async function navigate(e: KeyboardEvent) {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    ws.letters.selected = !letters;
    await tick();
    document.getElementById(title)?.focus();
  }
</script>

<section id="notices" aria-labelledby="notices-title" tabindex="-1">
  <header>
    <h2 id="notices-title"><Icon name="bell" size={20}/>{ws.words.notices}</h2>
    {#if ws.settings.ai?.entered}
      <button onclick={() => ws.openSettings("notifications", "key")}>{ws.words.aiKey}</button>
    {/if}
  </header>

  <section class="notice-group" aria-labelledby="waiting-title">
    <h3 id="waiting-title">{ws.words.needsAttention}</h3>
    {#if waiting.length}
      <ul class="waiting">
        {#each waiting as { entry, tab } (entry.id)}
          <li>
            <button data-state="blocked" title={entry.name} aria-label={ws.words.openWaitingTab(entry.name, tab.label)}
              onclick={() => ws.select(entry.id)}>
              <span class="mark"><Icon name={tab.kind === "auth" || tab.kind === "question" ? tab.kind : "blocked"}/></span>
              <bdi class="name">{entry.name}</bdi>
              <span class="state">{tab.label}</span>
              <Icon name="right" size={14}/>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="notice-empty">{ws.words.noWaiting}</p>
    {/if}
  </section>

  {#if ws.notices.questions[0]}
    <section class="notice-group" aria-labelledby="questions-title">
      <div class="history-bar">
        <h3 id="questions-title">{ws.words.unreviewedQuestions}
          <span class="count" aria-label={ws.words.unreadCount(ws.notices.questions.length)}>{ws.notices.questions.length}</span>
        </h3>
        <button class="read-all" onclick={showQuestion}>{ws.words.showQuestions}</button>
      </div>
    </section>
  {/if}

  <section class="notice-group" aria-labelledby={title}>
    <div class="history-bar">
      {#if switchable}
        <div role="tablist" aria-label={ws.words.history}>
          <button role="tab" id="history-title" aria-controls="history" aria-selected={!letters}
            tabindex={letters ? -1 : 0} onkeydown={navigate} onclick={() => ws.letters.selected = false}>{ws.words.notificationHistory}</button>
          <button role="tab" id="letters-title" aria-controls="letters" aria-selected={letters}
            tabindex={letters ? 0 : -1} onkeydown={navigate} onclick={() => ws.letters.selected = true}>
            {ws.words.messages}{#if unread}<span class="count" aria-label={ws.words.unclaimedCount(unread)}>{unread}</span>{/if}
          </button>
        </div>
      {:else}
        <h3 id="history-title">{ws.words.notificationHistory}</h3>
      {/if}
      {#if !letters}
        <div class="history-tools">
          <label class="unread-filter"><input type="checkbox" bind:this={filter} bind:checked={unreadOnly}/>{ws.words.unreadOnly}</label>
          <button class="read-all" aria-disabled={!canRead}
            onclick={() => { if (canRead) ws.readAllNotices(); }}>{ws.words.markAllRead}</button>
        </div>
      {/if}
    </div>
    <div hidden={letters}
      {...switchable && { id: "history", role: "tabpanel", "aria-labelledby": "history-title", tabindex: 0 }}>
      {#each history as notice (notice.id)}
        <NoticeEntry {ws} {notice} review={() => review(notice.id)}/>
      {:else}
        <p class="notice-empty">{unreadOnly ? ws.words.noUnreadNotices : ws.words.noNotices}</p>
      {/each}
    </div>
    {#if switchable}
      <div role="tabpanel" id="letters" aria-labelledby="letters-title" tabindex="0" hidden={!letters}>
        {#if letters}
          <LetterList {ws} surface="notices"/>
        {/if}
      </div>
    {/if}
  </section>
</section>
