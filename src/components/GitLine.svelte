<script lang="ts">
  import { folder, type Entry } from "../lib/model";
  import type { Tab } from "../lib/sessions.svelte";
  import { description, upstream } from "../lib/git.svelte";

  let { tab, entry }: { tab?: Tab; entry: Entry } = $props();
  let repo = $derived(tab?.git.repo);
  let reason = $derived(tab?.git.reason);
  let path = $derived(tab?.cwd || entry.directory);
  let stale = $derived(tab && (tab.stale || tab.exited));
  let title = $derived([
    path + (stale ? "（前回確認時）" : ""),
    repo && description(repo),
    reason && ((repo ? "Git の情報が古くなっています。" : "Git の情報を取得できません。") +
      "メニューから更新してください。\n" + reason),
  ].filter(Boolean).join("\n"));
</script>

<span class="directory" {title}>
  <bdi>{folder(path)}</bdi>
  {#if stale}<span>前回</span>{/if}
  {#if reason}<span>{repo ? "古い情報" : "Git 取得不可"}</span>{/if}
  {#if repo}
    <bdi>· {repo.branch}</bdi>
    <span>{upstream(repo)}</span>
    {#if repo.staged}<span>S{repo.staged}</span>{/if}
    {#if repo.unstaged}<span>M{repo.unstaged}</span>{/if}
    {#if repo.untracked}<span>?{repo.untracked}</span>{/if}
    {#if repo.conflicted}<span class="conflict">!{repo.conflicted}</span>{/if}
  {/if}
</span>
