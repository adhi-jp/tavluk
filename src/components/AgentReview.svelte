<script lang="ts">
  import { onMount, tick } from "svelte";
  import { canPreviewIcon, reviewValue, type AgentReview } from "../lib/agent-reviews.svelte";
  import CustomIcon from "./CustomIcon.svelte";
  import { defaultGlyphAdjustment, iconSize, readIcon } from "../lib/custom-icon";
  import { actions, type Action } from "../lib/keys";
  import { actionName, settingNames } from "../lib/settings-form.svelte";
  import type { Workspace } from "../lib/workspace.svelte";

  let { ws }: { ws: Workspace } = $props();
  const reviews = $derived(ws.reviews);
  const words = $derived(ws.words);
  const names = $derived(settingNames(words));
  const request = $derived(reviews.request);
  const previewable = $derived(!request || canPreviewIcon(request.preview));
  const locked = $derived(reviews.loading || reviews.deciding);
  let dialog: HTMLDialogElement;
  let title: HTMLHeadingElement;

  onMount(() => {
    if (ws.quitting || ws.configuring || ws.confirm || ws.creating || ws.openingImage || document.querySelector("dialog[open]")) {
      reviews.close();
      return;
    }
    dialog.showModal();
    title.focus();
  });

  function close() {
    if (reviews.deciding || !dialog?.open) return;
    dialog.close();
    reviews.close();
    if (document.activeElement === document.body) ws.focusAfterCancel();
  }

  async function restoreFocus(button: HTMLButtonElement) {
    await tick();
    const focused = document.activeElement;
    if (!button.isConnected && dialog?.open && document.querySelectorAll("dialog[open]").length === 1 &&
        (focused === document.body || focused === dialog)) title.focus();
  }

  async function decide(item: AgentReview, approve: boolean, button: HTMLButtonElement) {
    if (locked) return;
    await reviews.decide(item, approve);
    await restoreFocus(button);
  }

  async function retry(button: HTMLButtonElement) {
    if (!reviews.canRefresh) return;
    await reviews.refresh();
    await restoreFocus(button);
  }

  function select(id: string, button: HTMLButtonElement) {
    reviews.select(id);
    void restoreFocus(button);
  }

  function fieldName(field: string) {
    if (field.startsWith("keys.")) {
      const action = field.slice("keys.".length) as Action;
      if (actions.includes(action)) return actionName(words, action);
    }
    return Object.hasOwn(names, field) ? names[field as keyof typeof names] : undefined;
  }

  function tabName({ tab, generation }: AgentReview) {
    if (ws.sessions.get(tab)?.key.generation === generation) return ws.tabs.find(item => item.id === tab)?.name;
  }
</script>

{#snippet value(data: unknown)}
  <code dir="ltr">{reviewValue(data)}</code>
{/snippet}

{#snippet artwork(icon: string | null)}
  {@const art = readIcon(icon ?? undefined)}
  {#if icon === null}
    {words.noIcon}
  {:else if !art}
    {words.reviewIconInvalid}
  {:else}
    <div class="artwork">
      <CustomIcon value={icon} size={iconSize}/>
      {#if "pixels" in art}
        <span>{words.image} · {iconSize} × {iconSize}</span>
      {:else}
        {@const adjust = art.adjustment ?? defaultGlyphAdjustment}
        <div>
          <bdi dir="ltr">{Array.from(art.symbol, c => "U+" + c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, "0")).join(" ")}</bdi>
          {#if art.font}{@render value(art.font)}{:else}{words.reviewDefault}{/if}
          <div>{words.iconHorizontal} {adjust.x}% · {words.iconVertical} {adjust.y}% · {words.iconScale} {adjust.scale}%</div>
        </div>
      {/if}
    </div>
  {/if}
{/snippet}

{#snippet field(name: string)}
  {@const label = fieldName(name)}
  {#if label}<span>{label}</span>{/if}
  <bdi dir="ltr">{name}</bdi>
{/snippet}

{#snippet source(item: AgentReview)}
  <span>{words.reviewAgents[item.agent]}</span>
  <span>{words.reviewTab(item.tab)} {#if tabName(item) !== undefined}{@render value(tabName(item))}{/if}</span>
  <span>{words.reviewConversation} {@render value(item.conversation)}</span>
{/snippet}

<dialog bind:this={dialog} aria-labelledby="agent-review-title" oncancel={event => { event.preventDefault(); close(); }}>
  <h2 id="agent-review-title" bind:this={title} tabindex="-1">{words.reviewTitle}</h2>
  <div class="review-content">
    {#if reviews.list.length > 1 || (!request && reviews.list.length)}
      <ul class="requests" aria-label={words.reviewTitle}>
        {#each reviews.list as item (item.id)}
          <li>
            <button type="button" aria-pressed={request?.id === item.id} aria-disabled={locked}
              onclick={event => select(item.id, event.currentTarget)}>
              <strong>{words.reviewKinds[item.preview.type]}</strong>
              {@render source(item)}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="feedback" aria-live="polite">
      {#if reviews.deciding}
        <p>{words.reviewSubmitting}</p>
      {:else if reviews.outcome}
        <p>{words.reviewOutcomes[reviews.outcome]}</p>
      {/if}
      {#if reviews.failed}<p>{words.reviewUnavailable}</p>{/if}
      {#if !request && !reviews.outcome && !reviews.failed}
        <p>{reviews.loading ? words.reviewLoading : reviews.list.length ? words.reviewChoose : words.reviewEmpty}</p>
      {/if}
    </div>
    {#if request}
      {@const preview = request.preview}
      <section aria-labelledby="agent-review-kind">
        <h3 id="agent-review-kind">{words.reviewKinds[preview.type]}</h3>
        <p class="source">{@render source(request)}</p>
        {#if preview.type === "read"}
          <p>{words.reviewProvider}</p>
          <p>{words.reviewRepeat}</p>
          <dl>
            {#each Object.entries(preview.values) as [name, data] (name)}
              <dt>{@render field(name)}</dt>
              <dd>{@render value(data)}</dd>
            {/each}
          </dl>
          {#if preview.granted.length}
            <p>{words.reviewPreviousScope}</p>
            <ul class="fields">
              {#each preview.granted as name (name)}<li>{@render field(name)}</li>{/each}
            </ul>
          {/if}
        {:else if preview.type === "setting"}
          <p>{words.reviewOneChange}</p>
          <dl>
            <dt>{words.reviewStorage}</dt>
            <dd>{preview.was_explicit ? words.reviewExplicit : words.reviewDefault} → {preview.will_be_explicit ? words.reviewExplicit : words.reviewDefault}</dd>
          </dl>
          {#each preview.changes as change (change.field)}
            <h4>{@render field(change.field)}</h4>
            <dl>
              <dt>{words.reviewBefore}</dt>
              <dd>{@render value(change.before)}</dd>
              <dt>{words.reviewAfter}</dt>
              <dd>{@render value(change.after)}</dd>
            </dl>
          {/each}
        {:else if preview.type === "icon"}
          <p>{words.reviewOneChange}</p>
          <dl>
            <dt>{words.reviewIconTargets[preview.target]}</dt>
            <dd>{@render value(preview.name)}</dd>
            <dt>{words.reviewBefore}</dt>
            <dd>{@render artwork(preview.before)}</dd>
            <dt>{words.reviewAfter}</dt>
            <dd>{@render artwork(preview.after)}</dd>
          </dl>
        {:else}
          <p>{words.reviewProfileOnlySaves}</p>
          <dl>
            <dt>{words.name}</dt>
            <dd>{@render value(preview.name)}</dd>
            {#if preview.icon}
              <dt>{words.reviewAfter}</dt>
              <dd>{@render artwork(preview.icon)}</dd>
            {/if}
            <dt>{words.reviewShell}</dt>
            <dd>{@render value(preview.shell)}</dd>
            <dt>{words.startDirectory}</dt>
            <dd>
              {#if preview.place.type === "home"}
                {words.reviewHome}
              {:else}
                <p>{words.reviewLaunchPlace}</p>
                <p>{words.reviewFallback}
                  {#if preview.place.fallback.type === "home"}{words.reviewHome}
                  {:else}{@render value(preview.place.fallback.directory)}{/if}
                </p>
              {/if}
            </dd>
            <dt>{words.command}</dt>
            <dd>
              {#if preview.escaped_command !== null}
                <code dir="ltr">{preview.escaped_command}</code>
              {:else}{words.noCommand}{/if}
            </dd>
          </dl>
        {/if}
        <p class="value-note">{words.reviewValueNote}</p>
      </section>
    {/if}
  </div>
  <div class="buttons">
    <button type="button" aria-disabled={reviews.deciding} onclick={close}>{words.reviewClose}</button>
    {#if reviews.failed}
      <button type="button" aria-disabled={!reviews.canRefresh} onclick={event => void retry(event.currentTarget)}>
        {words.reviewRetry}
      </button>
    {/if}
    {#if request}
      <button type="button" aria-disabled={locked} onclick={event => void decide(request, false, event.currentTarget)}>
        {words.reviewDeny}
      </button>
      <button type="button" class="primary" disabled={!previewable} aria-disabled={locked || !previewable}
        onclick={event => void decide(request, true, event.currentTarget)}>
        {words.reviewActions[request.preview.type]}
      </button>
    {/if}
  </div>
</dialog>

<style>
  dialog {
    width: min(620px, calc(100vw - 24px));
    max-height: calc(100vh - 24px);
    box-sizing: border-box;
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
  }
  .review-content {
    overflow: auto;
    padding: 2px 4px;
  }
  .source, .requests button {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
  }
  .source, .feedback p, section p {
    margin-block: 6px;
  }
  .requests {
    display: grid;
    gap: 6px;
    margin: 0 0 12px;
    padding: 0;
    list-style: none;
  }
  .requests button {
    width: 100%;
    justify-content: start;
    text-align: start;
    white-space: normal;
    overflow-wrap: anywhere;
  }
  .requests button[aria-pressed="true"] {
    border-color: var(--working);
  }
  h3, h4, dl {
    margin-block: 12px 6px;
  }
  dl {
    grid-template-columns: minmax(0, 2fr) minmax(0, 3fr);
    gap: 6px 12px;
  }
  dt span, h4 span, .fields span {
    margin-inline-end: 8px;
  }
  code {
    font: 13px/1.5 "Cascadia Mono", Consolas, monospace;
    font-variant-ligatures: none;
    unicode-bidi: isolate;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    background: var(--background);
  }
  .artwork {
    display: grid;
    grid-template-columns: 32px minmax(0, 1fr);
    gap: 12px;
    align-items: center;
    overflow-wrap: anywhere;
  }
  .value-note {
    color: var(--secondary);
  }
  .buttons {
    flex-wrap: wrap;
  }
  [aria-disabled="true"] {
    opacity: 0.5;
    cursor: default;
  }
  @media (width < 520px) {
    dl { grid-template-columns: minmax(0, 1fr); }
    dd:not(:last-child) { margin-bottom: 6px; }
  }
</style>
