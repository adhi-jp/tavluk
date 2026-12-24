<script lang="ts">
  import { ipc } from "../lib/ipc";
  import type { Workspace } from "../lib/workspace.svelte";
  import AiKey from "./AiKey.svelte";
  import Icon from "./Icon.svelte";
  import NoticeEntry from "./NoticeEntry.svelte";

  let { ws }: { ws: Workspace } = $props();
  let editing = $state<{ url: string; stored: boolean }>();
  let unreadOnly = $state(false);
  const waiting = $derived(ws.tabs.flatMap(entry => {
    const tab = ws.sessions.get(entry.id);
    return tab?.state === "blocked" && !tab.exited ? [{ entry, tab }] : [];
  }));
  const history = $derived(unreadOnly ? ws.notices.list.filter(notice => notice.unread) : ws.notices.list);
  const canRead = $derived(ws.notices.unread > 0 || ws.sessions.tabs.some(tab => typeof tab.stateNotice === "number"));

  async function editKey() {
    const ai = ws.settings.ai;
    if (!ai?.entered) return;
    const stored = await ipc.hasAiKey();
    if (ws.settings.ai?.entered && ws.settings.ai.url === ai.url) editing = { url: ai.url, stored };
  }
</script>

<section id="notices" aria-labelledby="notices-title" tabindex="-1">
  <header>
    <h2 id="notices-title"><Icon name="bell" size={20}/>通知の一覧</h2>
    {#if ws.settings.ai?.entered}
      <button onclick={() => editKey().catch(ws.report)}>AI のキー</button>
    {/if}
  </header>

  <section class="notice-group" aria-labelledby="waiting-title">
    <h3 id="waiting-title">対応待ち</h3>
    {#if waiting.length}
      <ul class="waiting">
        {#each waiting as { entry, tab } (entry.id)}
          <li>
            <button data-state="blocked" title={entry.name} aria-label={entry.name + "（" + tab.label + "）を開く"}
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
      <p class="notice-empty">対応待ちのタブはありません</p>
    {/if}
  </section>

  <section class="notice-group" aria-labelledby="history-title">
    <div class="history-bar">
      <h3 id="history-title">通知履歴</h3>
      <div class="history-tools">
        <label class="unread-filter"><input type="checkbox" bind:checked={unreadOnly}/>未読のみ</label>
        <button class="read-all" aria-disabled={!canRead}
          onclick={() => { if (canRead) ws.readAllNotices(); }}>すべて既読にする</button>
      </div>
    </div>
    {#each history as notice (notice.id)}
      <NoticeEntry {ws} {notice}/>
    {:else}
      <p class="notice-empty">{unreadOnly ? "未読の通知はありません" : "通知はありません"}</p>
    {/each}
  </section>
</section>
{#if editing}
  <AiKey {ws} url={editing.url} stored={editing.stored} close={() => editing = undefined}/>
{/if}
