<script lang="ts">
  import { tick } from "svelte";
  import { questionText, submitsReply, validReplyText, type LiveQuestion } from "../lib/question-replies.svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws }: { ws: Workspace } = $props();
  const replies = $derived(ws.questionReplies);
  const words = $derived(ws.words);
  const timing = $derived(replies.pending.length > 0);
  let card = $state<HTMLElement>();
  let closeButton = $state<HTMLButtonElement>();
  let launcher = $state<HTMLButtonElement>();

  $effect(() => {
    if (!timing) return;
    const timer = setInterval(() => replies.expire(), 250);
    return () => clearInterval(timer);
  });

  function choose(id?: string) {
    replies.open(id);
  }

  function blocked() {
    return ws.quitting || ws.reviews.visible || ws.configuring || ws.confirm || ws.creating || ws.openingImage ||
      !!document.querySelector("dialog[open]");
  }

  function ownsFocus(control: HTMLElement) {
    const focused = document.activeElement;
    return !blocked() && (focused === control || !control.isConnected && focused === document.body);
  }

  async function open(button: HTMLButtonElement) {
    if (blocked()) return;
    choose();
    if (replies.failed && !replies.loading) void replies.refresh();
    await tick();
    if (ownsFocus(button)) closeButton?.focus();
  }

  async function close(control: HTMLElement) {
    if (blocked()) return;
    replies.close();
    await tick();
    if (!ownsFocus(control)) return;
    if (launcher?.isConnected) launcher.focus();
    else ws.focus();
  }

  // A held Enter must not run on into the control that gets the focus next.
  function keys(event: KeyboardEvent) {
    if (event.key === "Enter" && event.repeat && card?.contains(document.activeElement)) event.preventDefault();
    escape(event);
  }

  function escape(event: KeyboardEvent) {
    if (event.key !== "Escape" || event.defaultPrevented || event.isComposing || event.keyCode === 229 || blocked()) return;
    const focused = document.activeElement;
    if (!(focused instanceof HTMLElement) || !card?.contains(focused)) return;
    event.preventDefault();
    void close(focused);
  }

  async function chooseQuestion(select: HTMLSelectElement) {
    choose(select.value);
    await tick();
    if (!select.isConnected && ownsFocus(select)) closeButton?.focus();
  }

  async function retry(button: HTMLButtonElement) {
    if (blocked() || replies.loading) return;
    await replies.refresh();
    await tick();
    if (!button.isConnected && ownsFocus(button)) closeButton?.focus();
  }

  function source(question: LiveQuestion) {
    const tab = ws.sessions.get(question.tab);
    return tab?.key.generation === question.generation ? ws.tabs.find(entry => entry.id === question.tab) : undefined;
  }

  function hasLiveTab(question: LiveQuestion) {
    return !!source(question) && !ws.sessions.get(question.tab)?.exited;
  }

  async function send(question: LiveQuestion, button: HTMLElement, terminal = false) {
    if (blocked() || !hasLiveTab(question) || replies.composing === question.id || !terminal && !replies.canSend) return;
    const originalCard = card;
    const sending = replies.send(question.id, terminal);
    await tick();
    let control = button;
    if (originalCard === card && replies.question?.id === question.id && closeButton &&
        !button.isConnected && ownsFocus(button)) {
      control = closeButton;
      control.focus();
    }
    const result = await sending;
    if (terminal && result === "accepted" && replies.state === "terminal" &&
        originalCard === card && replies.visible && replies.question?.id === question.id &&
        hasLiveTab(question) && ownsFocus(control)) ws.select(question.tab);
  }
</script>

<svelte:window onkeydown={keys}/>

{#if replies.visible}
  <section bind:this={card} id="question-replies" aria-labelledby="question-replies-title">
    <div class="heading">
      <strong id="question-replies-title"><Icon name="question"/>{words.questionRepliesTitle}</strong>
      <button bind:this={closeButton} type="button" aria-label={words.questionReplyClose}
        onclick={event => void close(event.currentTarget)}><Icon name="close"/></button>
    </div>
    {#if replies.pending.length > 1 || replies.pending.length === 1 && !replies.selectedPendingId}
      <label class="selection">
        {words.questionChoose}
        <select value={replies.selectedPendingId ?? ""} onchange={event => void chooseQuestion(event.currentTarget)}>
          {#if !replies.selectedPendingId}
            <option value="" disabled>{words.questionChoosePrompt}</option>
          {/if}
          {#each replies.pending as { question } (question.id)}
            <option value={question.id}>{words.questionListItem(
              source(question)?.name ?? words.reviewTab(question.tab), questionText(question.question))}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if replies.question}
      {@const question = replies.question}
      {@const tab = source(question)}
      {@const editing = replies.editable && hasLiveTab(question)}
      {@const text = replies.draft?.type === "text" ? replies.draft.text : ""}
      {@const invalidText = replies.composing !== question.id && !!text && !validReplyText(text)}
      <div class="meta">
        <span>{words.reviewAgents[question.agent]}</span>
        <bdi title={tab?.name}>{tab?.name ?? words.reviewTab(question.tab)}</bdi>
        {#if editing}<span>{words.questionTime(replies.remaining)}</span>{/if}
      </div>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Read the prompt before tabbing to the choices.) -->
      <div class="details" tabindex="0" role="group" aria-labelledby="question-reply-prompt">
        <p class="question" id="question-reply-prompt" dir="auto">{questionText(question.question)}</p>
        {#if editing}
          <p class="reply-note">{question.agent === "codex" ? words.questionCodexNote : words.questionReplyNote}</p>
          <fieldset aria-labelledby="question-reply-prompt">
            {#each question.options as option, index (index)}
              <label class="option">
                <input type="radio" name="question-reply-choice"
                  checked={replies.draft?.type === "choice" && replies.draft.index === index}
                  onchange={() => replies.compose(question.id, { type: "choice", index })}/>
                <span>
                  <bdi>{questionText(option.label)}</bdi>
                  {#if option.description}<bdi class="reply-note">{questionText(option.description)}</bdi>{/if}
                </span>
              </label>
            {/each}
          </fieldset>
          <label>
            {words.questionReplyText}
            <textarea rows="1" value={text} dir="auto"
              aria-invalid={invalidText}
              aria-describedby={invalidText ? "question-reply-invalid-text" : undefined}
              onblur={() => replies.composing = undefined}
              oncompositionstart={() => replies.composing = question.id}
              oncompositionend={event => {
                replies.composing = undefined;
                replies.compose(question.id, { type: "text", text: event.currentTarget.value });
              }}
              onkeydown={event => {
                if (!submitsReply(event) || replies.composing === question.id) return;
                event.preventDefault();
                if (!event.repeat) void send(question, event.currentTarget);
              }}
              oninput={event => replies.compose(question.id, { type: "text", text: event.currentTarget.value })}></textarea>
          </label>
          {#if invalidText}
            <p class="reply-note" id="question-reply-invalid-text">{words.questionInvalidText}</p>
          {/if}
        {/if}
      </div>
      <div class="actions">
        {#if tab}<button onclick={() => ws.select(question.tab)}>{words.openTab}</button>{/if}
        {#if editing}
          <button aria-disabled={replies.composing === question.id}
            onclick={event => void send(question, event.currentTarget, true)}>
            {question.agent === "codex" ? words.questionCodexUseTerminal : words.questionUseTerminal}
          </button>
          <span class="remaining" aria-hidden="true">{words.questionTime(replies.remaining)}</span>
          <button class="primary" aria-disabled={!replies.canSend || replies.composing === question.id}
            onclick={event => void send(question, event.currentTarget)}>{words.questionSend}</button>
        {/if}
      </div>
    {/if}
    <div class="feedback" role="status">
      {#if replies.state && replies.state !== "waiting"}
        <p>{replies.state === "terminal" && replies.question?.agent === "codex"
            ? words.questionCodexTerminal : words.questionStates[replies.state]}</p>
      {:else if replies.editable && replies.question && !hasLiveTab(replies.question)}
        <p>{words.questionStates.stale}</p>
      {:else if !replies.pending.length && !replies.question && !replies.failed}
        <p>{words.questionEmpty}</p>
      {/if}
      {#if replies.failed}<p>{words.questionReadFailed}</p>{/if}
    </div>
    {#if replies.failed}
      <div class="actions">
        <button aria-disabled={replies.loading} onclick={event => void retry(event.currentTarget)}>{words.reviewRetry}</button>
      </div>
    {/if}
  </section>
{:else if replies.pending.length || replies.failed}
  <div class="launcher">
    <button bind:this={launcher} type="button" class="primary" aria-expanded="false"
      onclick={event => void open(event.currentTarget)}>
      <Icon name="question"/>{replies.pending.length ? words.questionPending(replies.pending.length) : words.questionRetry}
    </button>
  </div>
{/if}

<style>
  section, .launcher { align-self: end; pointer-events: auto; }
  section {
    width: min(390px, 100%);
    min-height: 34px;
    display: flex;
    flex-direction: column;
    max-height: 68vh;
    gap: 7px;
    padding: 9px 10px;
    border: 1px solid var(--line);
    border-inline-start: 3px solid var(--accent);
    border-radius: 6px;
    background: var(--raised);
    overflow: auto;
    overscroll-behavior: contain;
  }
  .launcher button { background: var(--raised); }
  .heading, .meta, .actions { display: flex; align-items: center; flex-wrap: wrap; gap: 4px 8px; }
  .heading { justify-content: space-between; flex-wrap: nowrap; }
  .heading button { flex: none; }
  strong { display: flex; align-items: center; gap: 6px; }
  strong :global(svg) { color: var(--accent); }
  .meta, .reply-note { color: var(--secondary); font-size: 12px; }
  .meta { font-variant-numeric: tabular-nums; }
  .meta bdi { flex: 1 0 5em; min-width: 0; white-space: nowrap; text-overflow: ellipsis; overflow: hidden; }
  .actions { justify-content: end; }
  .remaining { display: none; margin-right: auto; color: var(--secondary); font-size: 12px; font-variant-numeric: tabular-nums; }
  .actions button:not(.primary) { border-color: var(--line); }
  p { margin: 0; overflow-wrap: anywhere; }
  .feedback:empty { display: none; }
  [aria-disabled="true"] { opacity: 0.5; cursor: default; }
  .details {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 7px;
    min-height: min(120px, 30vh);
    overflow: auto;
    overscroll-behavior: contain;
  }
  @media (height < 550px) {
    .details { flex: none; overflow: visible; min-height: 0; }
    .actions .remaining { display: block; }
  }
  @container (width < 320px) {
    .details { flex: none; overflow: visible; min-height: 0; }
    .actions .remaining { display: block; }
  }
  .question { font-weight: 600; user-select: text; unicode-bidi: isolate; }
  .question, .option bdi { white-space: pre-wrap; }
  fieldset { gap: 4px; }
  .option { display: flex; gap: 7px; align-items: baseline; overflow-wrap: anywhere; }
  .option span { min-width: 0; }
  .option bdi { display: block; }
  .option input { flex: none; width: auto; margin: 0; accent-color: var(--working); }
  textarea {
    resize: vertical;
    min-width: 0;
    min-height: 30px;
    padding: 4px 7px;
    color: inherit;
    font: inherit;
    border: 1px solid var(--line);
    border-radius: 5px;
    background: var(--background);
  }
</style>
