<script lang="ts">
  import { oneLine } from "../lib/git.svelte";
  import type { CommitReport } from "../lib/ipc";
  import type { Messages } from "../lib/language";

  let { words, token, report }: { words: Messages; token: string; report?: CommitReport } = $props();
  function fileLabel(path: string) {
    return oneLine(path).replace(/[\u202a-\u202e\u2066-\u2069]/g, "\uFFFD");
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard access to the scrollable commit preview.) -->
<section class="commit-detail" aria-label={words.commitView} tabindex="0">
  <h2>{words.commit(report?.kind === "commit" ? report.id : token)}</h2>
  {#if !report}
    <p role="status">{words.commitLoading}</p>
  {:else if report.kind !== "commit"}
    <p role="status">{words.commitProblems[report.kind]}</p>
  {:else}
    <dl class="commit-meta">
      <dt>{words.commitRoot}</dt><dd><bdi>{fileLabel(report.root)}</bdi></dd>
      <dt>{words.commitAuthor}</dt><dd><bdi>{report.author}</bdi></dd>
      <dt>{words.commitDate}</dt><dd><time datetime={report.date}>{report.date}</time></dd>
      {#if report.parents.length}
        <dt>{words.commitParents}</dt>
        <dd>
          {#each report.parents as parent, index (index)}
            <code>{parent}</code>
          {/each}
        </dd>
      {/if}
    </dl>
    {#if report.message}<p class="commit-message">{report.message}</p>{/if}
    {#if !report.parents.length}<p>{words.commitRootChanges}</p>{/if}
    {#if report.parents.length > 1}<p>{words.commitFirstParent}</p>{/if}
    {#if report.truncated}<p>{words.commitLimit}</p>{/if}
    <h3>{words.commitFiles}</h3>
    {#each report.files as file (file.key)}
      {@const change = words.fileKinds[file.state as keyof typeof words.fileKinds] ?? words.commitFileChanged}
      <details>
        <summary>
          <span class="commit-file-kind">{change}</span>
          {#if file.from !== undefined}<bdi>{fileLabel(file.from)}</bdi> → {/if}
          <bdi>{fileLabel(file.path)}</bdi>
        </summary>
        {#if file.binary}<p>{words.commitBinary}</p>{/if}
        {#if file.patch && !file.binary}<pre><code>{file.patch}</code></pre>{/if}
        {#if file.truncated}<p>{words.commitDiffLimit}</p>{/if}
      </details>
    {:else}
      <p>{words.noChanges}</p>
    {/each}
  {/if}
</section>

<style>
  .commit-detail {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 12px;
    overflow-wrap: anywhere;
    scrollbar-gutter: stable;
  }
  h2 { margin: 0 0 9px; display: block; font-size: 15px; }
  h3 { margin: 14px 0 6px; font-size: 13px; }
  p { margin: 8px 0; }
  .commit-meta { grid-template-columns: minmax(0, 1fr); gap: 2px; margin: 0 0 10px; }
  .commit-meta dd + dt { margin-top: 5px; }
  .commit-meta code { display: block; }
  .commit-message { white-space: pre-wrap; }
  details { border: 1px solid var(--line); border-radius: 5px; padding: 5px 7px; }
  details + details { margin-top: 5px; }
  summary { cursor: pointer; }
  .commit-file-kind { color: var(--secondary); margin-inline-end: 5px; }
  pre { margin: 8px 0 0; white-space: pre-wrap; background: var(--background); padding: 6px; }
</style>
