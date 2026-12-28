<script lang="ts">
  import { noticeLabel } from "../lib/notices.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws }: { ws: Workspace } = $props();

  function dismiss(id: number) {
    ws.notices.dismissCard(id);
    ws.focus();
  }

  function keydown(event: KeyboardEvent, id: number) {
    if (event.key !== "Escape" || event.isComposing) return;
    event.preventDefault();
    dismiss(id);
  }
</script>

<aside aria-label={ws.words.notices} aria-live="polite" aria-relevant="additions">
  {#each ws.notices.cards as { entry, kind, text } (entry.id)}
    {@const name = ws.tabs.find(tab => tab.id === entry.tab)?.name}
    {@const heading = noticeLabel(entry, ws.locale) || ws.words.messages}
    {@const title = "card-" + entry.id}
    <article aria-labelledby={title} data-kind={kind}
      onfocusin={({ currentTarget }) => {
        ws.notices.keepCard(entry.id, () => currentTarget.contains(currentTarget.ownerDocument.activeElement));
      }}
      onfocusout={({ currentTarget, relatedTarget }) => {
        if (relatedTarget instanceof Node && currentTarget.contains(relatedTarget)) return;
        ws.notices.releaseCard(entry.id);
      }}>
      <div class="heading" id={title}>
        <Icon name={kind === "message" ? "bell" : kind}/>
        <strong><bdi>{heading}</bdi></strong>
        <bdi class="source" title={name ?? entry.name}>{name ?? entry.name}</bdi>
      </div>
      <button class="dismiss" aria-label={ws.words.dismissNotice} title={ws.words.dismissNotice}
        aria-describedby={title}
        onclick={() => dismiss(entry.id)} onkeydown={event => keydown(event, entry.id)}>
        <Icon name="close"/>
      </button>
      {#if text}<p dir="auto">{text}</p>{/if}
      {#if name !== undefined}
        <button class="open" aria-describedby={title}
          onclick={() => { ws.notices.dismissCard(entry.id); ws.select(entry.tab); }}
          onkeydown={event => keydown(event, entry.id)}>{ws.words.openTab}</button>
      {/if}
    </article>
  {/each}
</aside>

<style>
  aside {
    align-self: end;
    pointer-events: auto;
    display: grid;
    gap: 6px;
    width: min(340px, 100%);
    min-height: 34px;
    max-height: 60vh;
    overflow: auto;
    overscroll-behavior: contain;
  }
  aside:empty { display: none; }
  article {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    gap: 4px 8px;
    padding: 6px 7px 8px 10px;
    border: 1px solid var(--line);
    border-inline-start: 3px solid var(--notice-accent, var(--working));
    border-radius: 6px;
    background: var(--raised);
  }
  [data-kind="question"], [data-kind="blocked"] { --notice-accent: var(--accent); }
  [data-kind="done"] { --notice-accent: var(--done); }
  [data-kind="error"] { --notice-accent: var(--error); }
  .heading { display: flex; flex-wrap: wrap; align-items: center; gap: 2px 7px; padding-top: 4px; }
  .heading :global(svg) { color: var(--notice-accent, var(--working)); }
  strong, .source {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .source { color: var(--secondary); }
  p {
    grid-column: 1 / -1;
    margin: 0;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }
  .open { grid-column: 1 / -1; justify-self: end; border-color: var(--line); }
</style>
