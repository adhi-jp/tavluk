<script lang="ts">
  import { tick } from "svelte";
  import type { Workspace } from "../lib/workspace.svelte";
  import { moveGroup, moveTab, type Group, type Entry } from "../lib/model";
  import GitLine from "./GitLine.svelte";
  import { label, priority } from "../lib/attention";
  import { drop, type Item, type Action, type Menu } from "../lib/drag";
  import { ipc } from "../lib/ipc";
  import Icon from "./Icon.svelte";
  import Update from "./Update.svelte";
  import Context from "./Menu.svelte";

  let { ws }: { ws: Workspace } = $props();
  let groups = $derived(ws.layout.groups);
  let bell = $derived("通知の一覧" + (ws.notices.unread ? "（未読 " + ws.notices.unread + " 件）" : ""));
  const next = $derived(ws.nextAttention);
  const nextTab = $derived(next && ws.sessions.get(next.id));
  const nextLabel = $derived(nextTab && label(nextTab));
  const jumpLabel = $derived(next && nextLabel ? "次の要確認タブ：" + next.name + "（" + nextLabel + "）" : "次の要確認タブ");
  let menu = $state<Menu>();
  let dragged = $state.raw<Item>();
  let target = $state.raw<Item>();
  let after = $state(false);
  let tree: HTMLDivElement;

  function resize(x: number) {
    ws.layout.sidebarWidth = Math.round(Math.min(600, innerWidth - 320, Math.max(200, x)));
  }

  function beginRename(group: Group, tab?: Entry) {
    group.collapsed = false;
    ws.editing = tab ?? group;
  }

  function actions(g: Group, t?: Entry): Action[] {
    const i = t ? g.tabs.indexOf(t) : groups.indexOf(g);
    const move = (gap: number) => {
      if (t) moveTab(ws.layout, t, g, gap);
      else moveGroup(ws.layout, g, gap);
    };
    const list: Action[] = [
      { label: "新しいタブ", run: () => ws.repeat(g, t) },
      { label: "指定して開く…", run: () => ws.creating = g },
      { label: "新しいグループ", run: () => ws.newGroup() },
      { label: "名前を変更　F2", run: () => beginRename(g, t) },
      { label: "上に移動", disabled: !i, run: () => move(i - 1) },
      { label: "下に移動", disabled: i === (t ? g.tabs : groups).length - 1, run: () => move(i + 2) },
    ];
    if (t) {
      const tab = ws.sessions.get(t.id);
      if (tab) list.unshift({ label: "Git の状態を更新", disabled: tab.exited, run: () => {
        tab.git.request(true);
        ws.focus();
      } });
      else if (ws.sessions.canStart(t)) list.unshift({ label: "開始", run: () => ws.start(t) });
      for (const other of groups) {
        if (other !== g) list.push({ label: "移動先　" + other.name, run: () => moveTab(ws.layout, t, other) });
      }
      list.push({ label: "タブを閉じる", run: () => ws.close(t) });
    } else {
      list.push(
        { label: g.collapsed ? "展開" : "折りたたむ", run: () => g.collapsed = !g.collapsed },
        { label: "未起動のタブをすべて開始", disabled: !g.tabs.some(tab => ws.sessions.canStart(tab)),
          run: () => ws.startAll(g) },
        { label: "グループを削除", disabled: groups.length === 1, run: () => ws.deleteGroup(g) },
      );
    }
    return list;
  }

  function context(e: MouseEvent | KeyboardEvent, g: Group, t?: Entry) {
    e.preventDefault();
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const x = e instanceof MouseEvent && e.clientX || rect.left + 24;
    const y = e instanceof MouseEvent && e.clientY || rect.bottom;
    menu = { x, y, name: (t ?? g).name, actions: actions(g, t) };
  }

  function terminalMenu(e: MouseEvent) {
    if (e.button > 0 || !ws.active || !(e.target as Element)?.closest(".host")) return;
    const row = document.getElementById("tab-" + ws.active.id);
    const box = row?.getBoundingClientRect();
    menu = { x: 24, y: box?.bottom ?? 40, name: ws.active.name, actions: [
      { label: "サイドバーに移動", run: async () => {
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
    switch (e.key) {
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
      case "Delete": if (t) ws.close(t); else ws.deleteGroup(g); break;
      case "F2": beginRename(g, t); break;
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
    if (value.trim()) item.name = value.trim();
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
  <input aria-label="名前を変更" class="rename" use:edit value={item.name}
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

<svelte:window oncontextmenu={terminalMenu}/>

<nav aria-label="端末" inert={ws.quitting} style:width={ws.layout.sidebarWidth + "px"}>
  <header>
    <div class="split">
      <button class="new" disabled={!ws.ready} title="新しいタブ (Ctrl+Shift+T)" onclick={() => ws.repeat()}>
        <Icon name="plus"/> 新しいタブ
      </button>
      <button aria-label="指定して開く" title="指定して開く" disabled={!ws.ready}
        onclick={() => ws.creating = ws.current}><Icon name="down"/></button>
    </div>
    <button aria-label="新しいグループ" title="新しいグループ" disabled={!ws.ready}
      onclick={() => ws.newGroup()}><Icon name="group" size={18}/></button>
  </header>

  <div role="tree" aria-label="グループとタブ" class="tree" bind:this={tree}>
    {#each groups as group, gi (group.id)}
      {@const count = group.tabs.filter(t => priority(ws.sessions.get(t.id))).length}
      <div class="group row" id={"group-" + group.id} role="treeitem" aria-level="1" aria-selected="false" aria-expanded={!group.collapsed}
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
          <span class="name" title={group.name}>{group.name}</span>
        {/if}
        {#if count}<span class="count" aria-label={count + " 件の要確認"}>{count}</span>{/if}
        <button class="minor" title="このグループにタブを追加" aria-label={group.name + " にタブを追加"}
          tabindex="-1" onclick={() => ws.repeat(group)}><Icon name="plus"/></button>
        <button class="minor" aria-label={group.name + " のメニュー"} title="グループのメニュー" tabindex="-1"
          onclick={e => context(e, group)}><Icon name="more"/></button>
      </div>
      {#if !group.collapsed}
        {#each group.tabs as entry, ti (entry.id)}
          {@const tab = ws.sessions.get(entry.id)}
          {@const mail = ws.letters.unread(entry.id)}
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
              if (!ws.editing && !(e.target as Element).closest("button,input")) ws.select(entry.id, e.detail === 1);
            }}>
            <span class="mark"><Icon name={state === "blocked" && (tab?.kind === "auth" || tab?.kind === "question") ? tab.kind : state}/></span>
            {#if ws.editing === entry}
              {@render rename(entry)}
            {:else}
              <span class="name" title={tab?.msg ?? entry.name}>{entry.name}</span>
            {/if}
            {#if tab?.unread || ws.notices.has(entry.id)}<span class="unread" role="img" aria-label="未読"></span>{/if}
            {#if mail}
              {@const description = "未取得の伝言 " + mail + " 件"}
              <span class="mail" role="img" aria-label={description} title={description}><Icon name="mail" size={14}/>{mail}</span>
            {/if}
            <span class="state" title={tab?.msg}>{entry.kind ? "未読 " + ws.notices.unread : tab?.label ?? "未起動"}</span>
            <button class="minor close" aria-label={entry.name + " を閉じる"} title="タブを閉じる" tabindex="-1"
              onclick={() => ws.close(entry)}><Icon name="close" size={14}/></button>
            {#if tab && !tab.exited}
              <button class="minor refresh" title="Git の状態を更新" aria-label={entry.name + " の Git の状態を更新"}
                tabindex="-1" onclick={() => { tab.git.request(true); ws.focus(); }}><Icon name="refresh" size={13}/></button>
            {/if}
            {#if !entry.kind}<GitLine {tab} {entry}/>{/if}
            {#if tab?.restored}<span class="note">以前の画面は失われました</span>{/if}
            {#if tab?.warning}<span class="note" title={tab.warning}>{tab.restored ? 'コマンド要確認' : 'コマンド未実行'}</span>{/if}
          </div>
        {/each}
      {/if}
    {/each}
  </div>

  <Update {ws}/>

  <footer>
    <button class="jump" aria-label={jumpLabel} title={jumpLabel + " (Ctrl+Shift+A)"}
      data-state={nextTab?.state} disabled={!next} onclick={() => ws.attention()}>
      <Icon name="attention"/>
      {#if next}
        <span class="jump-target"><bdi>{next.name}</bdi><span class="state">{nextLabel}</span></span>
      {:else}
        <span class="jump-empty">次の要確認タブ</span>
      {/if}
    </button>
    <button title={bell} aria-label={bell} disabled={!ws.ready} onclick={() => ws.openNotices()}>
      <Icon name="bell" size={18}/>
      {#if ws.notices.unread}<span class="count">{ws.notices.unread}</span>{/if}
    </button>
    <button title="画像を開く (Ctrl+Shift+O)" aria-label="画像を開く" disabled={!ws.active || !ws.sessions.get(ws.active.id)}
      onclick={() => ws.chooseImage()}><Icon name="image" size={18}/></button>
    <button title="設定を開く" aria-label="設定を開く" onclick={() => ipc.edit().catch(ws.report)}>
      <Icon name="settings" size={18}/>
    </button>
  </footer>
  <div class="grip" role="slider" aria-label="サイドバーの幅" aria-orientation="horizontal"
    aria-valuemin="200" aria-valuemax="600" aria-valuenow={ws.layout.sidebarWidth} tabindex="0"
    onpointerdown={e => e.currentTarget.setPointerCapture(e.pointerId)}
    onpointermove={e => { if (e.currentTarget.hasPointerCapture(e.pointerId)) resize(e.clientX); }}
    onkeydown={e => {
      if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
        e.preventDefault();
        resize(ws.layout.sidebarWidth + (e.key === "ArrowRight" ? 12 : -12));
      }
    }}></div>
</nav>

{#if menu}<Context {menu} dismiss={() => menu = undefined} cancel={() => ws.focusAfterCancel()}/>{/if}
