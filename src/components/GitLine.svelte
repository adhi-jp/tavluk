<script lang="ts">
  import { folder, type Entry } from "../lib/model";
  import type { Tab } from "../lib/sessions.svelte";
  import { messages, type Locale } from "../lib/language";
  import { description, upstream } from "../lib/git.svelte";

  let { tab, entry, locale = "ja" }: { tab?: Tab; entry: Entry; locale?: Locale } = $props();
  const words = $derived(messages[locale]);
  let repo = $derived(tab?.git.repo);
  let reason = $derived(tab?.git.reason);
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
  {#if reason}<span>{repo ? words.staleGit : words.unavailableGit}</span>{/if}
  {#if repo}
    <bdi>· {repo.branch}</bdi>
    <span>{upstream(repo, locale)}</span>
    {#if repo.staged}<span>S{repo.staged}</span>{/if}
    {#if repo.unstaged}<span>M{repo.unstaged}</span>{/if}
    {#if repo.untracked}<span>?{repo.untracked}</span>{/if}
    {#if repo.conflicted}<span class="conflict">!{repo.conflicted}</span>{/if}
  {/if}
</span>
