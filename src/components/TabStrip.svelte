<script lang="ts">
  import CustomIcon from "./CustomIcon.svelte";
  import { tick } from "svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import { moveGroup, moveTab, rename as renameItem, shellName, type Group, type Entry } from "../lib/model";
  import GitLine from "./GitLine.svelte";
  import { groupStatus, groupStatusLabel, label, priority, tabStatus } from "../lib/attention";
  import { keyName, sidebarAction } from "../lib/keys";
  import { drop, type Item, type Action, type Menu } from "../lib/drag";
  import type { Shell } from "../lib/ipc";
  import type { LanguagePreference } from "../lib/language";
  import Icon from "./Icon.svelte";
  import Update from "./Update.svelte";
  import Context from "./Menu.svelte";

  let { ws }: { ws: Workspace } = $props();
  let groups = $derived(ws.layout.groups);
  const bell = $derived(ws.notices.unread ? ws.words.noticesWithUnread(ws.notices.unread) : ws.words.notices);
  const mail = $derived(ws.letters.unread() ? ws.words.unclaimedMessages(ws.letters.unread()) : ws.words.messages);
  const next = $derived(ws.nextAttention);
  const nextTab = $derived(next && ws.sessions.get(next.id));
  const nextLabel = $derived(nextTab && label(nextTab, ws.locale));
  const jumpLabel = $derived(next && nextLabel ? ws.words.nextAttentionDetail(next.name, nextLabel) : ws.words.nextAttention);
  let menu = $state.raw<Menu>();
  let dragged = $state.raw<Item>();
  let target = $state.raw<Item>();
  let after = $state(false);
  let tree: HTMLDivElement;
  let viewport = $state(Infinity);
  const limit = $derived(Math.min(600, viewport - (ws.view ? 400 : 320)));
  const width = $derived(Math.min(ws.layout.sidebarWidth, limit));

  function resize(x: number) {
    const resized = Math.round(Math.max(200, Math.min(limit, x)));
    if (resized !== width) ws.layout.sidebarWidth = resized;
  }

  function beginRename(group: Group, tab?: Entry) {
    group.collapsed = false;
    ws.editing = tab ?? group;
  }

  function actions(g: Group, t?: Entry, fromRow = false): Action[] {
    const i = t ? g.tabs.indexOf(t) : groups.indexOf(g);
    const move = (gap: number) => {
      if (t) moveTab(ws.layout, t, g, gap);
      else moveGroup(ws.layout, g, gap);
    };
    const list: Action[] = [
      t ? { get label() { return ws.words.duplicateTab; }, disabled: t.kind === "notices", run: () => ws.duplicate(t) }
        : { get label() { return ws.words.newTab; }, run: () => ws.newTab(g) },
      { get label() { return ws.words.newGroup; }, run: () => ws.newGroup() },
      { get label() { return ws.withKey(ws.words.rename, "rename"); }, run: () => beginRename(g, t) },
      { get label() { return ws.words.changeIcon; }, run: () => {
        const item = t ?? g;
        ws.iconEditor = { value: item.icon, apply: icon => item.icon = icon };
      } },
      { get label() { return ws.words.moveUp; }, disabled: !i, run: () => move(i - 1) },
      { get label() { return ws.words.moveDown; }, disabled: i === (t ? g.tabs : groups).length - 1, run: () => move(i + 2) },
    ];
    if (t) {
      const tab = ws.sessions.get(t.id);
      const trustedRoot = tab?.git.trustedRoot;
      if (!t.kind) list.unshift({ get label() { return ws.words.openFolder; }, disabled: !tab?.started, run: () => {
        if (tab) ws.openFolder(tab);
      } });
      if (tab && !tab.exited && tab.git.untrusted) {
        list.unshift({ get label() { return ws.words.trustFolder; }, run: () => ws.askTrust(tab) });
      } else if (tab && !tab.exited && trustedRoot) {
        list.unshift({ get label() { return ws.words.stopTrusting; }, run: () => ws.stopTrusting(tab, trustedRoot) });
      }
      if (!t.kind) list.unshift({ get label() { return ws.words.showGit; }, disabled: !tab, run: () => ws.showGit(t) });
      if (tab) list.unshift({ get label() { return ws.words.refreshGit; }, disabled: tab.exited, run: () => {
        tab.git.request(true);
        ws.focus();
      } });
      else if (ws.sessions.canStart(t)) list.unshift({ get label() { return ws.words.start; }, run: () => ws.start(t) });
      for (const other of groups) {
        if (other !== g) list.push({ get label() { return ws.words.moveTo(other.name); }, run: async () => {
          moveTab(ws.layout, t, other);
          if (fromRow) {
            await tick();
            document.getElementById("tab-" + t.id)?.focus();
          }
        } });
      }
      list.push({ get label() { return ws.words.closeTab; }, run: () => ws.close(t) });
    } else {
      list.push(
        { get label() { return g.collapsed ? ws.words.expand : ws.words.collapse; }, run: () => g.collapsed = !g.collapsed },
        { get label() { return ws.words.startAll; }, disabled: !g.tabs.some(tab => ws.sessions.canStart(tab)),
          run: () => ws.startAll(g) },
        { get label() { return ws.words.deleteGroup; }, disabled: groups.length === 1, run: () => ws.deleteGroup(g) },
      );
    }
    if (ws.ready && (t ? ws.letters.unread(t.id) : g.tabs.some(tab => ws.letters.unread(tab.id)))) {
      list.unshift({ get label() { return ws.words.messages; }, run: () => ws.openLetterPane() });
    }
    return list;
  }

  function profiles(): Action[] {
    const home = (shell: Shell, label: string, line = false): Action => ({
      label: ws.words.atHome(label), id: shell, line,
      run: () => ws.openProfile({ name: shellName(shell), shell, directory: "~" }),
    });
    const distros = ws.distributions?.map(name => home(`wsl:${name}`, ws.words.wslDistribution(name)));
    return [
      ...ws.settings.profiles.map(preset => ({
        label: preset.name, icon: preset.icon,
        detail: ws.profileDescription(preset),
        run: () => ws.openProfile(preset),
      })),
      home("pwsh", shellName("pwsh"), true),
      home("powershell", shellName("powershell")),
      ...distros ?? [ws.distributionsFailed ? home("wsl", ws.words.wslDefault)
        : { label: ws.words.wslLoading, id: "loading", disabled: true, run() {} }],
      { label: ws.words.editProfiles, id: "edit", line: true, run: () => ws.openSettings("profiles") },
    ];
  }

  function profileMenu(e: MouseEvent) {
    const box = (e.currentTarget as HTMLElement).parentElement!.getBoundingClientRect();
    void ws.loadDistributions();
    menu = { x: box.left, y: box.bottom + 3, name: ws.words.openProfile, get actions() { return profiles(); } };
  }

  function context(e: MouseEvent | KeyboardEvent, g: Group, t?: Entry) {
    e.preventDefault();
    if (!ws.ready) return;
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const x = e instanceof MouseEvent && e.clientX || rect.left + 24;
    const y = e instanceof MouseEvent && e.clientY || rect.bottom;
    menu = { x, y, name: (t ?? g).name, actions: actions(g, t, true) };
  }

  function terminalMenu(e: MouseEvent) {
    if (e.button > 0 || !ws.ready || !ws.active || !(e.target as Element)?.closest(".host")) return;
    const row = document.getElementById("tab-" + ws.active.id);
    const box = row?.getBoundingClientRect();
    menu = { x: 24, y: box?.bottom ?? 40, name: ws.active.name, actions: [
      { get label() { return ws.words.focusSidebar; }, run: async () => {
        ws.current.collapsed = false;
        await tick();
        document.getElementById("tab-" + ws.layout.active)?.focus();
      } },
      ...actions(ws.current, ws.active),
    ] };
  }

  function key(e: KeyboardEvent, g: Group, t?: Entry) {
    if (ws.editing || e.isComposing || e.target !== e.currentTarget) return;
    const rows = Array.from(tree.querySelectorAll<HTMLElement>('[role="treeitem"]'));
    const i = rows.indexOf(e.currentTarget as HTMLElement);
    const action = sidebarAction(ws.keymap, keyName(e));
    if (action === "rename") beginRename(g, t);
    else if (action === "delete") { if (t) ws.close(t); else ws.deleteGroup(g); }
    else switch (e.key) {
      case "ArrowDown": rows[i + 1]?.focus(); break;
      case "ArrowUp": rows[i - 1]?.focus(); break;
      case "Home": rows[0]?.focus(); break;
      case "End": rows.at(-1)?.focus(); break;
      case "ArrowLeft":
        if (t) document.getElementById("group-" + g.id)?.focus();
        else g.collapsed = true;
        break;
      case "ArrowRight": if (!t) g.collapsed = false; break;
      case "Enter": case " ":
        if (t) ws.select(t.id);
        else g.collapsed = !g.collapsed;
        break;
      case "F10": if (!e.shiftKey) return; context(e, g, t); break;
      case "ContextMenu": context(e, g, t); break;
      default: return;
    }
    e.preventDefault();
  }

  function edit(input: HTMLInputElement) {
    void tick().then(() => { input.focus(); input.select(); });
  }
  function finish(item: Item, value: string) {
    if (ws.editing !== item) return;
    renameItem(item, value);
    ws.editing = undefined;
  }

  function begin(e: DragEvent, item: Item) {
    dragged = item;
    e.dataTransfer!.effectAllowed = "move";
    e.dataTransfer!.setData("text/plain", String(item.id));
  }
  function over(e: DragEvent, item: Item) {
    if (!dragged) return;
    e.preventDefault();
    target = item;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    after = e.clientY > r.top + r.height / 2;
  }
  function end() { dragged = target = undefined; }
  function place(g: Group, t?: Entry) {
    if (dragged) drop(ws.layout, dragged, g, t, after);
    end();
  }
</script>

{#snippet rename(item: Item)}
  <input aria-label={ws.words.rename} class="rename" use:edit value={item.name}
    onblur={e => finish(item, e.currentTarget.value)}
    onkeydown={e => {
      if (e.isComposing) return;
      if (e.key === "Enter" || e.key === "Escape") {
        e.preventDefault();
        const row = e.currentTarget.parentElement;
        finish(item, e.key === "Escape" ? "" : e.currentTarget.value);
        row?.focus();
      }
    }}/>
{/snippet}

{#snippet mailBadge(count: number)}
  {#if count}
    {@const description = ws.words.unclaimedMessages(count)}
    <button class="mail" aria-label={description} title={description} tabindex="-1"
      onclick={() => ws.openLetterPane()}><Icon name="mail" size={14}/>{count}</button>
  {/if}
{/snippet}

<svelte:window bind:innerWidth={viewport} oncontextmenu={terminalMenu} onpointerdowncapture={ws.clearClick} onblur={ws.clearClick}/>

<nav aria-label={ws.words.terminal} inert={ws.quitting} style:width={width + "px"}>
  <header>
    <div class="split">
      <button class="new" disabled={!ws.ready} title={ws.withKey(ws.words.newTab, "new_tab")} onclick={() => ws.newTab()}>
        <Icon name="plus"/> {ws.words.newTab}
      </button>
      <button aria-label={ws.words.openProfile} title={ws.words.openProfile} aria-haspopup="menu" disabled={!ws.ready}
        onclick={profileMenu}><Icon name="down"/></button>
    </div>
    <button aria-label={ws.words.newGroup} title={ws.words.newGroup} disabled={!ws.ready}
      onclick={() => ws.newGroup()}><Icon name="group" size={18}/></button>
  </header>

  <div role="tree" aria-label={ws.words.groupsAndTabs} class="tree" bind:this={tree}>
    {#each groups as group, gi (group.id)}
      {@const current = group.collapsed && group === ws.current ? ws.active : undefined}
      {@const counts = group.collapsed ? groupStatus(group.tabs, id => ws.sessions.get(id)) : []}
      {@const attention = group.collapsed ? 0 : group.tabs.filter(t => priority(ws.sessions.get(t.id))).length}
      {@const unread = group.collapsed ? group.tabs.reduce((total, tab) => total + ws.letters.unread(tab.id), 0) : 0}
      {@const detail = ws.words.statusCounts([
        ...counts.map(({ state, count }) => ws.words.statusCount(groupStatusLabel(state, ws.locale), count)),
        ...(unread ? [ws.words.unclaimedMessages(unread)] : []),
      ])}
      <div class="group row" id={"group-" + group.id} role="treeitem" aria-level="1" aria-selected="false" aria-expanded={!group.collapsed}
        aria-label={group.collapsed ? group.name : undefined} aria-describedby={detail || current ? "group-status-" + group.id : undefined}
        aria-posinset={gi + 1} aria-setsize={groups.length} tabindex="0"
        class:before={target === group && !after} class:after={target === group && after}
        draggable={!ws.editing} ondragstart={e => begin(e, group)} ondragend={end}
        ondragover={e => over(e, group)} ondrop={() => place(group)}
        onkeydown={e => key(e, group)} oncontextmenu={e => context(e, group)}
        ondblclick={() => beginRename(group)} onclick={e => {
          if (!ws.editing && !(e.target as Element).closest("button,input")) group.collapsed = !group.collapsed;
        }}>
        <Icon name={group.collapsed ? "right" : "down"} size={14} />
        {#if ws.editing === group}
          {@render rename(group)}
        {:else}
          <span class="group-heading">
            <span class="name" title={group.name}><CustomIcon value={group.icon}/>{group.name}</span>
            {#if current}
              <span aria-hidden="true">/</span>
              <bdi class="current-tab" title={current.name}><CustomIcon value={current.icon}/>{current.name}</bdi>
            {/if}
          </span>
        {/if}
        {#if attention}<span class="count" aria-label={ws.words.attentionCount(attention)}>{attention}</span>{/if}
        {@render mailBadge(unread)}
        <button class="minor" title={ws.words.addToGroup} aria-label={ws.words.addToNamedGroup(group.name)}
          disabled={!ws.ready} tabindex="-1" onclick={() => ws.newTab(group)}><Icon name="plus"/></button>
        <button class="minor" aria-label={ws.words.namedGroupMenu(group.name)} title={ws.words.groupMenu} tabindex="-1"
          disabled={!ws.ready} onclick={e => context(e, group)}><Icon name="more"/></button>
        {#if detail || current}<span id={"group-status-" + group.id} hidden>{current?.name} {detail}</span>{/if}
        {#if counts.length}
          <span class="group-counts" aria-hidden="true">
            {#each counts as { state, count } (state)}
              {@const name = groupStatusLabel(state, ws.locale)}
              <span class="group-count" data-state={state} title={ws.words.statusCount(name, count)}>
                <span class="mark"><Icon name={state} size={14}/></span><span class="group-count-name">{name}</span>{count.toLocaleString(ws.locale)}
              </span>
            {/each}
          </span>
        {/if}
      </div>
      {#if !group.collapsed}
        {#each group.tabs as entry, ti (entry.id)}
          {@const tab = ws.sessions.get(entry.id)}
          {@const state = entry.kind ? "bell" : tab?.exited ? "exited" : tab?.state ?? "stopped"}
          <div role="treeitem" aria-level="2" aria-selected={ws.active === entry} tabindex="0"
            aria-posinset={ti + 1} aria-setsize={group.tabs.length}
            class="tab row" class:active={ws.active === entry} id={"tab-" + entry.id}
            class:before={target === entry && !after} class:after={target === entry && after}
            draggable={!ws.editing} ondragstart={e => begin(e, entry)} ondragend={end}
            ondragover={e => over(e, entry)} ondrop={() => place(group, entry)}
            data-state={state} title={tab?.msg}
            oncontextmenu={e => context(e, group, entry)} onkeydown={e => key(e, group, entry)}
            ondblclick={() => beginRename(group, entry)}
            onclick={e => {
              if (ws.editing || (e.target as Element).closest("button,input")) return;
              if (e.detail === 1) ws.clickTab(entry);
              else ws.select(entry.id, false);
            }}>
            <span class="mark"><Icon name={entry.kind ? "bell" : tabStatus(tab)}/></span>
            {#if ws.editing === entry}
              {@render rename(entry)}
            {:else}
              <span class="name" title={entry.name}><CustomIcon value={entry.icon}/>{entry.name}</span>
            {/if}
            {#if tab?.unread || ws.notices.has(entry.id)}<span class="unread" role="img" aria-label={ws.words.unread}></span>{/if}
            {@render mailBadge(ws.letters.unread(entry.id))}
            <span class="state" title={tab?.msg}>{entry.kind ? ws.words.unreadCount(ws.notices.unread) : tab?.label ?? ws.words.notStarted}</span>
            <button class="minor close" aria-label={ws.words.closeNamedTab(entry.name)} title={ws.words.closeTab} tabindex="-1"
              onclick={() => ws.close(entry)}><Icon name="close" size={14}/></button>
            {#if tab && !tab.exited}
              <button class="minor refresh" title={ws.words.refreshGit} aria-label={ws.words.refreshNamedGit(entry.name)}
                tabindex="-1" onclick={() => { tab.git.request(true); ws.focus(); }}><Icon name="refresh" size={13}/></button>
            {/if}
            {#if !entry.kind}<GitLine {tab} {entry} locale={ws.locale} trust={() => { if (tab) ws.askTrust(tab); }}/>{/if}
            {#if tab?.restored}<span class="note">{ws.words.previousScreenLost}</span>{/if}
            {#if tab?.warning}<span class="note" title={tab.warning}>{tab.restored ? ws.words.checkCommand : ws.words.skippedCommand}</span>{/if}
          </div>
        {/each}
      {/if}
    {/each}
  </div>

  <div class="review-notice" aria-live="polite">
    {#if ws.reviews.list.length || ws.reviews.failed}
      <button type="button" onclick={() => ws.openAgentReviews()} aria-haspopup="dialog">
        <Icon name="auth"/>
        {ws.reviews.list.length ? ws.words.reviewPending(ws.reviews.list.length) : ws.words.reviewUnavailableButton}
      </button>
    {/if}
  </div>
  <Update {ws}/>
  {#if ws.profiling.session}
    <button class="recording" onclick={() => ws.openSettings("general")}>{ws.words.recording}</button>
  {/if}

  <footer>
    <button class="jump" aria-label={jumpLabel} title={ws.withKey(jumpLabel, "next_attention")}
      data-state={nextTab?.state} disabled={!next} onclick={() => ws.attention()}>
      <Icon name="attention"/>
      {#if next}
        <span class="jump-target"><bdi>{next.name}</bdi><span class="state">{nextLabel}</span></span>
      {:else}
        <span class="jump-empty">{ws.words.nextAttention}</span>
      {/if}
    </button>
    <button title={bell} aria-label={bell} disabled={!ws.ready} onclick={() => ws.openNotices()}>
      <Icon name="bell" size={18}/>
      {#if ws.notices.unread}<span class="count">{ws.notices.unread}</span>{/if}
    </button>
    <button class="open-mail" title={mail} aria-label={mail} aria-pressed={ws.view === "letters"} disabled={!ws.ready}
      onclick={() => ws.openLetterPane()}>
      <Icon name="mail" size={18}/>
    </button>
    <button title={ws.withKey(ws.words.searchTabs, "search")} aria-label={ws.words.searchTabs} disabled={!ws.ready}
      onclick={() => ws.show("search")}><Icon name="search" size={18}/></button>
    <button title={ws.withKey(ws.words.openImage, "open_image")} aria-label={ws.words.openImage} disabled={!ws.active || !ws.sessions.get(ws.active.id)}
      onclick={() => ws.chooseImage()}><Icon name="image" size={18}/></button>
    <button title={ws.words.openSettings} aria-label={ws.words.openSettings} onclick={() => ws.openSettings()}>
      <Icon name="settings" size={18}/>
    </button>
  </footer>
  <label class="language">
    <span>{ws.words.language}</span>
    <select value={ws.language.preference} disabled={!ws.ready} aria-busy={ws.savingLanguage}
      onchange={e => {
        const choice = e.currentTarget.value as LanguagePreference;
        e.currentTarget.value = ws.language.preference;
        void ws.setLanguage(choice);
      }}>
      <option value="system">{ws.words.systemLanguage}</option>
      <option value="en" lang="en">{ws.words.nativeNames.en}</option>
      <option value="ja" lang="ja">{ws.words.nativeNames.ja}</option>
    </select>
  </label>
  <div class="grip" role="slider" aria-label={ws.words.sidebarWidth} aria-orientation="horizontal"
    aria-valuemin="200" aria-valuemax={limit} aria-valuenow={width} tabindex="0"
    onpointerdown={e => { if (!e.button) e.currentTarget.setPointerCapture(e.pointerId); }}
    onpointermove={e => { if (e.currentTarget.hasPointerCapture(e.pointerId)) resize(e.clientX); }}
    onkeydown={e => {
      if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
        e.preventDefault();
        resize(width + (e.key === "ArrowRight" ? 12 : -12));
      }
    }}></div>
</nav>

{#if menu}<Context {menu} dismiss={() => menu = undefined} cancel={() => ws.focusAfterCancel()}/>{/if}

<style>
  .review-notice button {
    margin: 4px 10px;
    justify-content: start;
    text-align: start;
    white-space: normal;
  }
</style>
