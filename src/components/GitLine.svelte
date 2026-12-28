<script lang="ts">
  import { folder, type Entry } from "../lib/model";
  import type { Tab } from "../lib/sessions.svelte";
  import { messages, type Locale } from "../lib/language";
  import { description, gitReason, upstream } from "../lib/git.svelte";

  let { tab, entry, locale = "ja", trust }: {
    tab?: Tab; entry: Entry; locale?: Locale; trust?: () => void;
  } = $props();
  const words = $derived(messages[locale]);
  let repo = $derived(tab?.git.repo);
  let reason = $derived(gitReason(tab?.git.reason, locale));
  let untrusted = $derived(tab && !tab.exited && tab.git.untrusted);
  let path = $derived(tab?.cwd || entry.directory);
  let stale = $derived(tab && (tab.stale || tab.exited));
  let title = $derived([
    stale ? words.previousPath(path) : path,
    repo && description(repo, locale),
    reason && ((repo ? words.gitIsStale : words.gitFailed) + "\n" + reason),
  ].filter(Boolean).join("\n"));
</script>

<span class="directory" {title}>
  <bdi>{folder(path)}</bdi>
  {#if stale}<span>{words.previous}</span>{/if}
  {#if untrusted}
    <button tabindex="-1" title={words.gitOffHint + "\n" + untrusted} onclick={trust}>{words.gitOff}</button>
  {:else if reason}<span>{repo ? words.staleGit : words.unavailableGit}</span>{/if}
  {#if repo}
    <bdi>· {repo.branch}</bdi>
    <span>{upstream(repo, locale)}</span>
    {#if repo.staged}<span>{words.gitCount("staged", repo.staged)}</span>{/if}
    {#if repo.unstaged}<span>{words.gitCount("unstaged", repo.unstaged)}</span>{/if}
    {#if repo.untracked}<span>{words.gitCount("untracked", repo.untracked)}</span>{/if}
    {#if repo.conflicted}<span class="conflict">{words.gitCount("conflicted", repo.conflicted)}</span>{/if}
  {/if}
</span>
