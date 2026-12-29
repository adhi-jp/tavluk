<script lang="ts">
  import { fileName, gitReason, oneLine, upstream } from "../lib/git.svelte";
  import { folder } from "../lib/model";
  import type { Workspace } from "../lib/workspace.svelte";
  import Icon from "./Icon.svelte";

  let { ws }: { ws: Workspace } = $props();
  const words = $derived(ws.words);
  const tab = $derived(ws.active && ws.sessions.get(ws.active.id));
  const repo = $derived(tab?.git.repo);
  const untrusted = $derived(tab && !tab.exited ? tab.git.untrusted : undefined);
  const reason = $derived(untrusted ? "" : gitReason(tab?.git.reason, ws.locale));
  const place = $derived(repo?.root ?? untrusted ?? tab?.cwd ?? "");
  const sections = $derived((["conflicted", "staged", "unstaged", "untracked"] as const).filter(kind => repo?.[kind]));
  const note = $derived.by(() => {
    if (!ws.active || ws.active.kind) return words.noGitTab;
    if (!tab) return words.startForGit;
    if (repo) return tab.exited ? words.gitAfterExit : reason ? words.gitIsStale : "";
    if (tab.exited) return tab.git.outside ? words.noRepository : words.noGitTab;
    if (untrusted) return words.gitOffHere;
    if (reason) return words.gitFailed;
    return tab.git.outside ? words.noRepository : words.checking;
  });
</script>

{#if tab}
  <header>
    <strong class="name" title={place}><bdi>{folder(place)}</bdi></strong>
    {#if tab.stale && !tab.exited}<span class="last-known">{words.previous}</span>{/if}
    {#if !tab.exited}
      <button title={words.refreshGit} aria-label={words.refreshGit} onclick={() => tab.git.request(true)}>
        <Icon name="refresh"/>
      </button>
    {/if}
  </header>
{/if}
{#if repo}
  <div class="branch">
    <bdi title={repo.branch}>{repo.detached ? words.commit(repo.branch) : repo.branch}</bdi>
    <span title={repo.upstream}>{upstream(repo, ws.locale)}</span>
  </div>
{/if}
{#if note}
  <div class="git-note">
    <p>{note}</p>
    {#if reason && !tab?.exited}<p class="reason">{reason}</p>{/if}
    {#if tab && untrusted}<button onclick={() => ws.askTrust(tab)}>{words.trustFolder}</button>{/if}
  </div>
{/if}
{#if repo}
  {#key tab}
    <div class="files">
      {#each sections as kind (kind)}
        {@const files = repo.files[kind]}
        <h3>{words.gitSections[kind]} <span class="count">{repo[kind].toLocaleString(ws.locale)}</span></h3>
        <ul>
          <!-- Two names that are not UTF-8 can look the same, so a path is no key. -->
          {#each files as file, i (i)}
            {@const { name, parent } = fileName(file.path)}
            {@const change = words.fileKinds[file.state]}
            <li title={[file.path, file.from].filter(path => path !== undefined).map(oneLine).join("\n")}>
              <span class="kind" role="img" aria-label={change} title={change} data-kind={file.state}>{file.state}</span>
              <span class="file">
                <bdi class="path-name">{oneLine(name)}</bdi>
                {#if parent}<bdi class="path-parent">{oneLine(parent)}</bdi>{/if}
              </span>
              {#if file.from !== undefined}<span class="path-from">← <bdi>{oneLine(file.from)}</bdi></span>{/if}
            </li>
          {/each}
        </ul>
        {#if repo[kind] > files.length}<p>{words.firstFiles(files.length, repo[kind])}</p>{/if}
      {:else}
        <p>{words.noChanges}</p>
      {/each}
    </div>
  {/key}
{/if}
