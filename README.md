# Tavluk

English | [日本語](docs/README.ja.md)

Tavluk is a personal terminal for Windows, made for running CLI agents such as Codex CLI and Claude Code side by side. The sidebar on the left shows the state of the agent and the state of Git for each tab. The pane on the right searches all tabs and shows Git changes, local commits, messages between agents and images from the terminal.

Tavluk follows the Windows display language. It uses Japanese for Japanese Windows and English otherwise. Choose **English**, **日本語** or **Windows (system)** at the bottom of the sidebar to switch immediately. You can also choose a language under **General** in [settings](#settings) and select **Save**. Tavluk remembers your choice. Names that you typed do not change.

Requirements

- Windows 11 (x64) and the WebView2 Runtime (included in Windows 11)
- PowerShell 7 (`pwsh`) or Windows PowerShell 5.1
- WSL (optional). bash is the recommended shell
- Git (optional). Windows tabs use the `git` of Windows, and WSL tabs use the `git` of the distribution

Contents: [Installation](#installation) / [First steps](#first-steps) / [Reading the sidebar](#reading-the-sidebar) / [Keys and mouse](#keys-and-mouse) / [Search](#search) / [Links and images](#links-and-images) / [Notifications](#notifications) / [Messages between agents](#messages-between-agents) / [Updates](#updates) / [Settings](#settings) / [Closing tabs and the app](#closing-tabs-and-the-app) / [Limits and remedies](#limits-and-remedies) / [Uninstalling](#uninstalling) / [Licenses](#licenses)

## Installation

1. Download `tavluk-<version>-windows-x64.exe` from [GitHub Releases](https://github.com/adhi-jp/tavluk/releases/latest).
2. Check the source and the file name, then run the file. The signature for automatic updates is separate from Windows code signing, so a SmartScreen warning can appear.
3. Choose **English** or **日本語** for the installer. This choice does not change the language of Tavluk.

Tavluk is installed for the current user only. It updates itself to new versions automatically ([Updates](#updates)). To update by hand, exit Tavluk and then run the new installer. The settings and the tab layout are in a separate folder.

## First steps

### Open a tab

| How to open | What happens |
|---|---|
| **New tab**, `Ctrl+Shift+T`, or **+** on a group | A dialog opens. You choose the folder and what to run |
| **∨** to the right of **New tab** | A menu opens. Choose a [profile](#open-a-profile) such as **Claude Code**, or a shell in its home folder |
| **Duplicate tab** in the menu of a tab, or `Ctrl+Shift+D` for the selected tab | A tab with the same shell opens directly below, in the current folder of that tab (if that folder cannot be used or is on the network, in its start folder). The tab name and startup command are not copied. The notification list cannot be duplicated |

The dialog starts with the shell and folder that are set under **New tab** in the [settings](#settings) and with **Shell only**. Press `Enter` to open that, or change these items first. When a drop-down has focus, `Space` shows the choices and `Enter` submits the form. While Tavluk checks the folder, **Cancel** and `Esc` still close the dialog. The line above the buttons says what will open, or what is missing.

| Item | Content |
|---|---|
| **Shell** | PowerShell (pwsh), Windows PowerShell, **WSL (default)**, or one of the WSL distributions. When you choose a suggested folder, its shell is selected too |
| **Starting folder** | `~` (home), a path from home such as `~/dev`, an absolute Windows path, or for WSL a path that starts with `/`. Or type part of a name to search the suggestions |
| **Run** | **Shell only**, a [profile](#profiles) such as **Claude Code** or **Codex**, or **Other command**. The command is entered at the first prompt of the shell. The shell stays open after the command ends |
| **Change icon** | Preview or change the [icon](#custom-icons) for this tab |
| **Tab name and group** | The name of the tab and the group that it goes into. If the name is empty, the tab gets the name of the profile or the shell |

The suggestions are the folders of your tabs, followed by up to 100 recently opened folders. Choose one with `↑` `↓` or a click. If only one matches what you typed, it is chosen for you.

#### Open a profile

The menu under **∨** lists your [profiles](#profiles), then PowerShell, Windows PowerShell and each WSL distribution. The shells open in the home folder. **Edit profiles** opens the settings at **Profiles**.

The profile menu shows the command, shell and starting folder. If you need to choose a folder first, the dialog opens. A profile with a folder opens in that folder. A profile without one, such as the built-in **Claude Code** and **Codex**, opens in the current folder of the selected tab, with the shell of the profile or else of that tab. If the selected tab has not been started, its start folder is used.

In these cases the dialog opens instead, with the profile already chosen under **Run**.

- There is no tab, or the notification list is selected
- The current folder of the tab is not known (**Last known**), for example because its prompt has not appeared yet
- The shell of the profile belongs to another system than the tab, for example PowerShell and WSL, or two distributions. `wsl` and `wsl:Ubuntu` also count as different
- The folder cannot be used, for example because it is gone or the tab moved to a network drive
- You open the folder [for the first time](#folders-that-you-open-for-the-first-time)

#### Folders that you open for the first time

When you open a folder for the first time from the dialog or the menu, Tavluk asks whether you trust it. In a repository, the answer applies to the whole repository.

| Button | Result |
|---|---|
| **Back** | You return to the dialog. Nothing is opened or remembered |
| **Open without trust** | The tab opens, and Git stays off there |
| **Trust and open** | The tab opens, and Tavluk shows the Git state |

The shell and the command that you chose run with either answer. Tavluk remembers the answer. You can [change it later](#trust-a-repository). It does not ask when you duplicate or start a tab, or when you move to another folder with `cd`.

Only one Tavluk runs at a time. If you start it again, the open window comes to the front.

### Groups

Every tab belongs to a group. Create a group with the button at the top right of the sidebar, and drag tabs to move them. When you collapse a group, its programs keep running. If the selected tab is in that group, its name appears next to the group name, as in `main / tavluk`. When you delete a group, its tabs move to the neighboring group. The last group cannot be deleted.

### Custom icons

Right-click a tab (including **Notifications**) or a group and choose **Change icon**. For a profile, go to **Settings** → **Profiles** → **Edit** → **Change icon**. This also works for the built-in Claude Code and Codex profiles.

- **Image** → **Choose file** accepts images such as PNG, JPEG, WebP and SVG (up to 64 MiB and 100 million pixels). Tavluk fits a still copy into a 32 × 32 square and keeps transparency. You can move the original afterward.
- **Character** accepts a single character or a code such as `U+EC82`. For an icon font, select or type its installed Windows font family. Check the preview because the same code can look different in other fonts.
- If the character gets cut off, reduce **Size** and adjust **Horizontal** and **Vertical** while watching the preview. Positive values move the character right and down. **Reset position and size** keeps the character and font.
- **None** removes the icon. Choose **Apply**, then **Save** if you are editing a profile. **Cancel** leaves the previous icon in place.

A new tab copies the icon of the profile you select. You can change it in **New tab** before opening. **Duplicate tab** copies the tab’s current icon. Editing a profile or a group leaves existing tabs unchanged. Tab and group icons are saved in `layout.json`, profile icons in `tavluk.toml`. These files can contain copies of your images.

### The next time you start Tavluk

Groups, the order of groups and tabs, tab names, shells, start folders, startup commands, and the position and size of the window are restored. **No program is started.** The tabs show **Not started**.

- To start one tab: select the tab and press **Start**. If you selected it with `Enter`, press `Enter` again to start it
- To start all tabs in a group: choose **Start all stopped tabs** in the menu of the group

Starting a tab also runs its registered **Startup command**. The folder is the start folder from when the tab was created, not the folder you were in last. The earlier text on the screen and the image that was open do not come back.

## Reading the sidebar

### Agent states

| Label | Mark | Meaning |
|---|---|---|
| **Approval needed** | Orange, diamond with "!" | The agent is waiting for permission |
| **Question** | Orange, speech bubble with "?" | The agent is waiting for an answer |
| **Sign-in needed** | Orange, padlock | The agent is waiting for authentication, such as a login |
| **Working** | Blue, rotating arc | The agent is working |
| **Error** | Red, octagon with "×" | The agent reported a failure |
| **Done** | Green, check mark | The work has finished |
| **Idle** | Gray, two vertical lines | The agent is waiting for input |
| **Shell** | Gray, `>_` | The prompt is shown and nothing is running |
| **Unknown** | Gray, "?" | A program that does not report its state is running, or there is no report yet |
| **Exited** | Gray, square | The shell has ended. An exit code other than 0 is shown like this: **Exited (1)** |
| **Not started** | Gray, circle | The tab has not been started yet |

If the agent sent an explanation, you can read it by placing the pointer on the tab.

**Unknown** is not a fault. While a program that does not report its state is running, such as a build or a development server, the state is **Unknown**. Tavluk does not interpret output that has stopped as **Done** or **Approval needed**.

### Unread

The white dot to the right of the tab name means **Unread**. This mark is separate from the state.

- It appears when, while you were not looking at the tab, the state became **Approval needed**, **Question**, **Sign-in needed**, **Done** or **Error**, a [message to you](#send-notifications-from-an-agent) arrived from the agent, or a tab in the state **Unknown** produced output
- It disappears when you bring Tavluk to the front and show that tab. Unread notifications can also be cleared with **Mark all as read** in the notification list. Output of a tab in the state **Unknown** stays unread until you look at the tab

The states **Approval needed**, **Question** and **Sign-in needed** do not go away when you only look at the tab.

When a group is expanded, the number beside its name counts tabs waiting for approval, an answer or sign-in, plus tabs with an unread completion or error.

A collapsed group shows a count for each state it contains, including stopped tabs and shells. Hover over a count or focus the group row with the keyboard to see the state name. The notification list tab is excluded. The envelope counts unclaimed [messages between agents](#messages-between-agents) across the group.

The bottom of the sidebar shows the name and state of the tab to check next. Press it or use `Ctrl+Shift+A` to go to that tab. If you press repeatedly, you go around the tabs once in this order: approval needed and the other waiting states, unread errors, unread done. Within the same kind, the order is from the top of the sidebar.

### When states are shown

Codex and Claude Code send their state to the terminal with the Program Status Protocol (OSC 7501). Tavluk uses only this report. You do not need to add hooks or change the settings of the agent. This is also true when you type `codex` or `claude` by hand, and inside WSL.

Inside the tabs, mainly the following things change. Profiles and `.bashrc` are not modified.

- The Tavluk folder is added to the end of `PATH`. This is for the [command that sends notifications](#send-notifications-from-an-agent).
- Tavluk adds Claude Code plugins to `CLAUDE_CODE_PLUGIN_DIRS` for [notification content](#content-of-answers-and-questions) and enabled [Claude Code features](#settings). In Windows tabs, the original value stays as well.
- At startup, code that detects the folder and the prompt is loaded into PowerShell and bash.

### Folder and Git

This is an example of the second line of a tab.

```text
tavluk · feature/a ↑2 ↓1 S3 M2 ?4 !1
```

| Label | Meaning |
|---|---|
| `tavluk` | The current folder. Place the pointer on it to see the full path and the details |
| `feature/a` | The branch. When you are not on a branch, the first 8 characters of the commit |
| `↑2 ↓1` | 2 commits ahead of the upstream and 1 commit behind it |
| **Up to date** | Same as the upstream |
| **No upstream** | No upstream branch is set |
| **Divergence unknown** | An upstream is set, but the comparison is not possible |
| `S3` | Number of staged files |
| `M2` | Number of files that are changed but not staged |
| `?4` | Number of untracked files. An untracked folder counts as 1 |
| `!1` | Number of files with conflicts |
| **Last known** | The current folder cannot be determined or the shell has exited, and the last known folder is shown |
| **Stale Git info** | The update failed, and the previous result is shown |
| **Git unavailable** | The state cannot be read, and there is no previous result |
| **Git off** | You have not [trusted this repository](#trust-a-repository), so Tavluk does not run Git in it |

`S`, `M`, `?` and `!` are not shown when the number is 0. Outside a repository, only the folder name is shown. A submodule with uncommitted edits is not counted as a changed file. It is counted when it is at another commit than the one recorded.

To open this folder in Windows, right-click the tab and choose **Open in File Explorer**. This also works for a tab whose shell has exited. For a tab that has not been started, press **Start** first. Shared folders (`\\server\…`), network drives, drives created with `subst`, and links that lead to them cannot be opened from here. If you trust the location, open it directly in File Explorer.

The Git state is updated when the prompt returns, when the folder or the state of the agent changes, and when you show the tab. The tab that is shown is also updated every 10 seconds while Tavluk is in front. To update immediately, press **↻** on the tab (it appears when you place the pointer on the tab). Tabs in a collapsed group are not updated until you show them or expand the group.

`↑` and `↓` compare with the upstream information in your local repository. Tavluk does not run `git fetch`, so changes on the remote do not appear until you fetch yourself.

To see the reason for **Stale Git info** or **Git unavailable**, place the pointer on it. If the update does not finish within 15 seconds, it is canceled. It is not tried again until you show the tab again, press **↻**, or move to another folder.

#### List of changed files

To see which files changed, right-click the tab and choose **Show Git changes**. The tab is selected, and the [pane on the right](#right-pane) shows its repository, the branch and the files. For a tab that has not been started, press **Start** first. When you switch tabs, the list follows the selected tab.

| Section | Files |
|---|---|
| **Conflicts** | Files with conflicts |
| **Staged** | Changes that are staged |
| **Changed, not staged** | Changes that are not staged. A file that you changed again after staging it is in both sections |
| **Untracked** | Untracked files. An untracked folder is one entry that ends with `/` |

The letter before a name tells the kind of change: `M` modified, `A` added, `D` deleted, `R` renamed, `C` copied, `T` type changed, `U` conflict, `?` untracked. The folder stands after the name, and the old path below a renamed file. Place the pointer on a line to see the whole path. Clicking a file does nothing.

Each section lists up to 500 files. The number beside its name counts all of them, and a line such as **First 500 of 1,234** follows the list. The list is updated when you open it and together with the Git state of the tab. To update immediately, press **↻** at the top of the pane. After the shell has exited, the last state stays visible.

#### Trust a repository

Tavluk runs Git by itself only in repositories that you trust, because the settings of a repository can make Git start a program or contact an outside server. In all others, the tab shows **Git off**.

- When you [open a folder for the first time](#folders-that-you-open-for-the-first-time), the dialog asks you.
- To trust a repository in an open tab, press **Git off**, or right-click the tab and choose **Trust folder…**. Check the folder that the question shows, and press **Trust**.
- To withdraw it, right-click a tab in that repository and choose **Stop trusting folder**. Git is then off at once in all tabs of the repository.
- Each repository, worktree and submodule counts by itself. If you trust a repository, a submodule or another repository inside it stays off until you trust that one too.
- After an update from version 0.2.0 or earlier, Git is off in every repository until you trust it once.

Trust applies only to what Tavluk does by itself. Your shell, its prompt and the agents can still run Git and other programs in a folder with **Git off**. In a folder from an unknown source, such as an unpacked archive, check the content before you run anything.

## Keys and mouse

This guide gives the default keys. You can [change most of them](#change-the-keys).

### Keys that work everywhere

These keys do not work while a confirmation or a dialog is open, or while you are renaming something.

| Key | Action |
|---|---|
| `Ctrl+Shift+T` | Open the dialog for a new tab |
| `Ctrl+Shift+D` | Duplicate the tab |
| `Ctrl+Shift+W` | Close the tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl+Shift+1` to `9` | The 1st to 9th tab from the top |
| `Ctrl+Shift+A` | The next tab that needs attention |
| `Ctrl+Shift+O` | Open an image |
| `Ctrl+Shift+F` | [Search](#search) all tabs |
| `Ctrl++` (`Ctrl+=`) / `Ctrl+-` / `Ctrl+0` | Larger text / smaller text / back to the size in the settings. Other tabs adjust their rows and columns when you switch to them. The change is not saved |

### Terminal

| Operation | Action |
|---|---|
| Drag | Select a range. When a program is using the mouse, hold `Shift` while you drag |
| `Ctrl+C` | Copy if there is a selection. Otherwise send it to the program (interrupt) |
| `Ctrl+Shift+C` | Copy. It never interrupts. On a link, it [copies the link target](#copy-a-link-target) |
| `Ctrl+V` | Paste text. If there is no text in the clipboard, send `Ctrl+V` to the program |
| `Ctrl+Shift+V` | Paste text only |
| `Shift+Insert` | Paste text only, like `Ctrl+Shift+V` |
| Right-click | Copy if there is a selection. Otherwise paste text |
| `Alt+V` / `Ctrl+Alt+V` | Send the key to the program as it is. Use this to [paste images into agents](#paste-images-into-agents) |
| `Shift+Enter` | Send a line break (LF). Use this to start a new line in the input box of an agent |
| `Ctrl+click` | Open a link, an image, a [repository file](#read-a-repository-file) or a [local commit](#inspect-a-local-commit) |
| Place the pointer on a link | Show the link target, and what `Ctrl+Shift+C` copies, at the bottom of the screen |
| Menu key (`≣`) | Menu of the selected tab. With **Focus sidebar** you can move keyboard control to the sidebar |

- A successful copy clears the selection. If copying fails, the selection stays so you can try again. Pressing `Ctrl+C` a second time while the copy is still in progress interrupts the program.
- If you paste in a terminal while Tavluk is still copying, the paste waits, even in another tab. If the copy fails, Tavluk cancels that paste and discards keys already queued behind it, including `Enter`.
- Programs that turn on bracketed paste, such as Claude Code and Codex, receive several lines as one paste. While it is off, a shell runs a command at every line break. Tavluk therefore asks before it pastes text with a line break while bracketed paste is off.
- When you paste text with a line break by right-click, Tavluk always asks.
- The confirmation tells you if the text ends with a line break. It shows up to five lines and warns you when part of the text is omitted. If you accept, Tavluk pastes the full text.
- A program that uses the mouse gets the right-click. Hold `Shift` while you right-click to copy or paste with Tavluk instead. If there is a selection, a right-click copies it even without `Shift`.

#### Scroll a conversation

Under **Agents** in [settings](#settings), choose **Claude Code mouse wheel speed** or **Codex mouse wheel speed**. Open a new tab after the change. Choose a speed for each agent separately. Keep the agent’s own setting or choose 2×, 3× or 5× its default wheel speed. The two agents can move different distances at the same setting. The arrow keys keep their usual behavior.

- **Claude Code** uses `CLAUDE_CODE_SCROLL_SPEED`. An existing value takes precedence. In full screen, click the prompt at the top, then scroll up into the previous reply. When the earlier prompt appears at the top, click it to jump again. If it does not appear, press `Ctrl+O`, then `{` for the previous prompt or `}` for the next one. To use the scrollbar, open the transcript with `Ctrl+O` and press `[`. Drag the bar beside the transcript, then press `Esc` to return. The live full-screen view has no Tavluk scrollbar.
- **Codex** uses `tui.mouse_scroll_speed` for that launch. It overrides the value in the Codex settings file. Start `codex` or `codex resume` on its own in PowerShell (the native `codex.exe`) or WSL bash. Tavluk must be able to verify version 0.180.0. Aliases, functions and options such as `-a`, `-m`, a prompt or an explicit scroll speed can prevent Tavluk from applying the setting.

#### Open and close edit results

- In **Claude Code** full screen, click an omitted line count such as `… +8240 lines` to reveal the changes. Click the newly revealed lines to close them again. Some changes show lines from the start. Clicking those lines leaves them visible. `Ctrl+O` toggles the detailed transcript for the conversation.
- In **Codex**, press `Ctrl+T` to see details including the changed lines. Press it again to return. Clicking a changed line in this view leaves it open.

These controls belong to the agents. We checked them with Claude Code 2.1.358 and Codex 0.180.0.

#### Paste images into agents

Copy an image and press one of the following keys in the input box of the agent. Which keys work depends on the agent and on where it runs.

| Agent | When only an image was copied | When text was copied together with it |
|---|---|---|
| Codex (WSL, Windows) | `Ctrl+V` or `Ctrl+Alt+V` | `Ctrl+Alt+V` |
| Claude Code (WSL) | `Ctrl+V` or `Alt+V` | `Alt+V` |
| Claude Code (Windows) | `Alt+V` | `Alt+V` |

In full-screen Codex, the thumbnail above the input box stays visible when you press `Shift+Enter` to start a new line.

When you copy Excel cells, for example, both text and an image go into the clipboard. If you press `Ctrl+V` then, the text is pasted, not the image.

The table shows the default keys of the agents. If you have changed the key bindings in Claude Code, use your own key.

### Sidebar

| Operation | Action |
|---|---|
| Click a tab / `Enter` / `Space` | Show it |
| Click a group / `Enter` / `Space` | Collapse or expand it |
| Double-click / `F2` | Rename. `Enter` confirms, `Esc` cancels |
| Drag | Reorder tabs, move them between groups, and reorder groups |
| Right-click / `Shift+F10` / Menu key | Menu |
| **×** / `Delete` | Close the tab. `Delete` on a group deletes the group |
| `↑` `↓` `Home` `End` | Move between rows |
| `←` / `→` | Collapse (on a tab, move to the row of its group) / expand |
| Drag the right edge | Change the width |

Click a tab and press `F2` to rename it. If you type first or click inside the terminal, `F2` goes to the program.

If you opened a menu or a confirmation from a row of the sidebar and close it with `Esc`, you can continue to move from that row with the arrow keys.

### Right pane

Use the buttons at the top of the pane to switch views. **Search** [searches the tabs](#search). **Git** shows the [changed files](#list-of-changed-files) of the selected tab. **Messages** shows [messages between agents](#list-of-tab-messages). **Commit** opens from a [commit ID in the terminal](#inspect-a-local-commit). **Image** appears when an [image](#image-pane) is available.

An image that you open comes to the front. Close it to return to the view behind it. Closing another view shows the tab's image if one is open. After Tavluk restarts, the pane is closed.

| Operation | Action |
|---|---|
| **×** / `Esc` | Close the view that is shown. `Esc` works only while you are operating the pane. In the terminal, `Esc` goes to the program |
| Drag the left edge | Change the width |
| `Ctrl+wheel` on an image | Zoom in or out |
| Drag an image or focus it with `Tab` and use the arrow keys | Move an image that is larger than the pane |
| **Fit** and **Actual size** | Switch the size of the image |

### Change the keys

Open the settings with the button at the bottom right of the sidebar and choose **Keys**. After you save, the keys also take effect in tabs that are already open.

- **Add key**: Press it, and then press the key that you want. `Esc` cancels. An action can have several keys.
- **×** beside a key removes it.
- **Restore default** appears for an action whose keys are written in the settings file.

If you give the same key to two actions, both say **Same key as “…”**, and you can save only after you remove one of them.

You can also write the keys under `[keys]` in the [settings file](#settings-file).

```toml
[keys]
new_tab = "Ctrl+Shift+N"
search = ["Ctrl+Shift+F", "F3"]
duplicate_tab = ""
```

A list gives an action several keys, and `""` removes its key. What you write replaces the default. An action that you do not write keeps its default.

| Name | Default | Action |
|---|---|---|
| `new_tab` | `Ctrl+Shift+T` | Open the dialog for a new tab |
| `duplicate_tab` | `Ctrl+Shift+D` | Duplicate the tab |
| `close_tab` | `Ctrl+Shift+W` | Close the tab |
| `next_tab` | `Ctrl+Tab` | Next tab |
| `previous_tab` | `Ctrl+Shift+Tab` | Previous tab |
| `tab_1` to `tab_9` | `Ctrl+Shift+1` to `Ctrl+Shift+9` | The 1st to 9th tab from the top |
| `next_attention` | `Ctrl+Shift+A` | The next tab that needs attention |
| `open_image` | `Ctrl+Shift+O` | Open an image |
| `search` | `Ctrl+Shift+F` | Search all tabs |
| `larger_text` | `Ctrl++` and `Ctrl+=` | Larger text |
| `smaller_text` | `Ctrl+-` | Smaller text |
| `reset_text` | `Ctrl+0` | Text size of the settings |
| `copy` | `Ctrl+Shift+C` | Copy the selection or a link target (terminal only) |
| `paste` | `Ctrl+V` | Paste text. Without text in the clipboard, send `Ctrl+V` to the program (terminal only) |
| `paste_text` | `Ctrl+Shift+V` | Paste text only (terminal only) |
| `line_break` | `Shift+Enter` | Send a line break (terminal only) |
| `rename` | `F2` | Rename a sidebar row, also just after clicking a tab |
| `delete` | `Delete` | Close the tab or delete the group (only on a row of the sidebar) |

How to write a key in the file

- Join `Ctrl`, `Alt`, `Shift` and the key with `+`. Upper and lower case and the order of `Ctrl`, `Alt` and `Shift` do not matter.
- The key is a letter, a digit, a sign or one of these: `F1` to `F24`, `Enter`, `Tab`, `Space`, `Backspace`, `Delete`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`, `Up`, `Down`, `Left`, `Right`. `Esc` and combinations with the Windows key or `AltGr` cannot be used.
- A key needs `Ctrl` or `Alt`. `F1` to `F24` also work alone or with `Shift`, and `Enter`, `Up` and the others in the list, except `Space`, also work with only `Shift`. For `rename` and `delete`, you can also use `Delete`, `Backspace` and `Insert` alone.
- With `Shift`, a key in the row of digits counts as its digit, whatever sign it types: `Ctrl+Shift+1`. Only `+` and `=` count as signs.
- Write any other sign without `Shift`, even if you need `Shift` to type it: `Ctrl++`, `Ctrl+?`.

What to expect

- A key that you give to Tavluk no longer reaches the program in the terminal. A key that you remove goes to the program. The keys of `rename` and `delete` go to the program while you are in the terminal, except for `rename` as the first shortcut after you click a tab.
- `Ctrl+C` is fixed. It copies if there is a selection and otherwise goes to the program. You cannot give it to an action.
- If you use the default key of another action, that action loses the key.
- If you write the same key for two actions in the file, the one that is higher in the table gets it. If a key is written incorrectly or cannot be used, the action keeps its default, as long as no other action has that key. In both cases, a message appears at the bottom of the screen.
- Keys that are not in the table, such as the arrow keys in the sidebar, cannot be changed.

## Search

Press `Ctrl+Shift+F` or the magnifying glass at the bottom of the sidebar to search the text of all tabs. The search starts shortly after you stop typing. `Ctrl+F` still goes to the program in the terminal.

Tavluk searches what you can see in a tab when you scroll back, also in collapsed groups and in tabs whose shell has exited. It does not search tabs that have not been started, the notification list, or lines that are no longer in the history (`terminal.scrollback` in the [settings](#settings)). A line that is wrapped on the screen counts as one line.

| Control | Action |
|---|---|
| **Aa** (**Match case**) | Tell uppercase from lowercase |
| **ab** (**Whole word**) | Find the text only where no other letter, digit or `_` is attached to it. Japanese has no spaces between words, so `エラー` is then not found in `ここにエラーがあります` |
| **.\*** (**Regular expression**) | Read the text as a JavaScript regular expression. It applies to one line at a time |
| **All tabs**, **This tab**, **Group “…”** | Limit the search. **This tab** follows the selected tab. Each time you open the search or press `Ctrl+Shift+F`, it starts with **All tabs** |
| **↻** (**Search again**) | Search again, for example after new output. The list does not change by itself |

The tabs are listed in the order of the sidebar, and the newest line of each tab comes first. Choose a line to go to its tab. The match is colored there until the text changes, the results are replaced or cleared, or you close the search.

| Key | Action |
|---|---|
| `Enter` / `Shift+Enter` in the text field | Go to the next / previous line of the list |
| `↓` in the text field | Move to the list |
| `↑` `↓` `Home` `End` in the list | Move between lines. `↑` on the first line returns to the text field |
| `Enter` on a line | Go to the line in its tab |
| `Esc` | Close the search. The text and the switches stay for the next time |

- The list shows up to 2,000 lines, shared equally by the searched tabs. The number beside the name of a tab counts all lines, and **Newest 100 of 1,234 lines** appears if some are not listed. To see more, limit the search.
- A search that takes longer than 3 seconds is stopped. The terminals keep working meanwhile.
- **This line is gone** appears if the line has left the history or was overwritten since the search.
- While a tab shows a full-screen program, only its present screen is searched. To search everything that an agent wrote, let it write to the normal screen: start Codex with `codex --no-alt-screen`, and enter `/tui default` in Claude Code.

## Links and images

### Images in Codex replies

Open a new tab and start Codex in full screen. To see an image in the reply, ask Codex to embed a local image with Markdown, for example `![Result](/home/me/result.png)`. Without the `!`, the same text makes a link.

Tavluk displays the pixels that the program sends with the Kitty graphics protocol. A printed path alone never loads a file. If the program sends only text, use `Ctrl+click` or `Ctrl+Shift+O` to open the file in the image pane. In full-screen Codex, `Ctrl+click` on an embedded image without a path brings up **Recent images**.

New shells receive `TERM_PROGRAM=tavluk-kitty` so programs can detect graphics support. If your shell setup checks for exactly `tavluk`, allow the new value too.

### What you can open

| Kind | Where it opens by default |
|---|---|
| PNG, JPEG, WebP, GIF | The image pane on the right |
| `http://`, `https://` | The default browser |
| Relative paths such as `docs/plans/xxx.md` | The **File** view on the right |
| Local Git commit IDs | The **Commit** view on the right |

Links open only when you press `Ctrl+click`. The text of a link can differ from its real target, so check the target that is shown at the bottom of the screen. For an image path that was found in the text of the screen, it is not always clear where the path begins and ends. In that case, the bottom of the screen shows the first candidate, and if that does not exist, the next candidate is opened. The path of the image that was opened is shown at the top of the image pane.

Image paths that appear in the terminal are also treated as links. You can also open paths that contain Japanese characters or spaces, `file:` links, and WSL paths such as `/home/…` and `/mnt/c/…`. A relative path is looked up from the folder that was current when the line appeared. If the file is not there, it is looked up from the top of the Git working tree.

In WSL, when `..` follows a symbolic link, as in `alias/../image.png`, the parent folder of the link's target is searched.

When a URL runs into the surrounding text, put spaces around it or enclose it in parentheses. In `[Guide](https://example.org/a(b))`, the link includes the `(b)` in the address.

### Choose how links open

Under **Settings** → **Links**, choose an action for HTML, Markdown, other text files, images, web links and Git commits. For example, select **Windows default app** for HTML to open demos in your browser or another associated app. **Tavluk preview** shows the HTML source in the right pane. **Do nothing** still allows copying.

Choose **Add extension** to use a different editor just for `rs`, for example. Use lowercase letters and digits without the dot. Extension rules take priority over file types. A URL such as `https://example.org/a.png` always uses the web rule.

- For **Custom app**, enter the full path to a trusted Windows `.exe` on a local drive. Enter optional arguments one per line without quotes. Tavluk adds the full file path, URL or full commit ID as one final argument. Shell command lines are unsupported.
- Tavluk asks for confirmation before launching a custom app or opening a document with its Windows default app. External apps can run scripts in HTML. Open only content you trust.
- **Windows default app** supports web links, the images listed above and files ending in `html`, `htm`, `md`, `mdx`, `markdown`, `txt`, `log`, `json`, `jsonl`, `yaml`, `yml`, `toml` or `css`. Web links cannot open inside Tavluk.

### Read a repository file

Clear any selection and `Ctrl+click` a path such as `docs/plans/xxx.md` or `src/app.ts`. Tavluk reads from the root of the [trusted repository](#trust-a-repository) for that line. In a full-screen program it uses the tab's current folder to find the repository. You see the working copy, including uncommitted changes and files Git ignores. Click again to read the latest contents.

Use forward slashes and a filename extension. Put spaces or backticks around the path. Paths containing spaces, `..` components or symbolic links are not supported. For files at the root, use `./` as in `./main.rs`. You can omit it for HTML, Markdown, text (`.txt`), TOML, JSON, YAML and files with an extension rule. The preview shows UTF-8 text up to 1 MiB as plain text. It does not run code or load links in the file.

### Inspect a local commit

Clear any text selection and `Ctrl+click` a standalone hexadecimal commit ID in the terminal. A full ID or a unique abbreviation of at least four digits works. Tavluk looks in the local repository for that line, including unpushed commits. In a full-screen program, it uses the tab's current folder. The repository must be [trusted](#trust-a-repository). The preview reads local objects only, so commits with missing objects may be unavailable.

Tavluk also recognizes the two IDs in a range such as `a1b2c3d..0b2c3d4` in Git push output. For an ID next to Japanese text, use at least seven characters and include a hex letter, or use the full ID. If Tavluk skips a possible filename or size, try asking the agent to put spaces around the ID. URLs and image paths keep their own links.

**Commit** shows the author, date, parents and message. Expand a row under **Changed files** to see its diff. A merge is compared with its first parent and a root commit with an empty tree. The preview labels binary files and flags shortened diffs or commits. If an ID is ambiguous, try more digits or the full ID. Some Git installations or repositories cannot provide a local preview.

### Copy a link target

Place the pointer on a link and press `Ctrl+Shift+C` to copy the link target that is shown at the bottom of the screen. This also works for kinds of links that cannot be opened. For a local commit, this copies the ID as shown, including any abbreviation. For a repository file, it copies the relative path.

It is the same when the text of the link is selected. If you need the text instead, press `Ctrl+C`. In the following cases, however, `Ctrl+Shift+C` also copies the selected text. To see which of the two is copied, place the pointer on the link and look at the bottom of the screen.

- The selection extends beyond the link
- You have selected a URL or path that was found in the text of the screen
- The pointer is not on the link

### Open an image by hand

Press `Ctrl+Shift+O` or the image button at the bottom of the sidebar.

- Enter a path. It can stay enclosed in quotation marks
- Choose from **Recent images**. You can also choose with `↑` `↓` and `Enter`. The list shows up to 30 images, newest first, that were updated within the last 24 hours under the working tree (or under the current folder if there is no working tree). `.git`, `node_modules`, `target`, `.venv`, the targets of symbolic links, and locations that are mounted separately in WSL are not searched. The search stops after 5 seconds, and then **Some folders could not be searched.** is shown
- Choose a file with the folder button

You can also open images for a tab whose shell has exited. For a tab that has not been started, press **Start** first.

### When only the link label is visible

Point at the label to see the destination at the bottom of the screen. If the terminal receives only a label, Tavluk cannot tell which file it refers to. In a full-screen agent, `Ctrl+click` on an embedded image with no path opens **Recent images**. Clicking ordinary text leaves the picker closed. You can also use `Ctrl+Shift+O` to choose an image.

To show file paths alongside labels in Codex, enable **Settings** → **Links** → **Prefer file paths in Codex**, save and start `codex` or `codex resume` in a new tab. Use `Ctrl+click` on the path in parentheses or on a bold label immediately before it on the same line.

This option is off by default. Turning it on disables the built-in Codex workspace for that launch. It works for standalone Codex 0.180.0 in WSL bash or PowerShell (`codex.exe`). It skips aliases and invocations that include a prompt or `-m`, among others. Existing sessions and Codex configuration files stay unchanged.

### Image pane

- One image is remembered for each tab. When you switch tabs, the image also changes.
- When you press the pin button, the same image stays visible even when you switch tabs. To unpin it, press the button again or open another image.
- When the file is updated, the display changes in about 1 second. While the file is being written, **Waiting for changes** is shown, and when the file is gone, **File deleted**. In both cases the previous image stays visible.
- The arrow button opens the image in the default Windows app.

### What you cannot open

| Item | Reason and remedy |
|---|---|
| Images over 64 MiB or 100 million pixels | This is the limit. Reduce the image or open it from File Explorer |
| Non-image files in the image pane | For text files in a trusted repository, use the [File view](#read-a-repository-file) |
| Shared folders (`\\server\…`), network drives, and symbolic links that lead to them | This prevents Windows from connecting to an external server only because of text that appeared in the terminal. Copy the file to a local folder |
| Drives created with `subst` | Not supported. Open the file by the path of the original folder |
| URLs that contain a user name or password | They can hide the real destination. If you need one, enter it directly in the browser |
| Links other than `http`, `https` and `file` | Not supported |

## Notifications

Tavluk uses notices inside the app while its window is active and Windows notifications while you use another app. Questions can alert you even while you are looking at their tab. Ordinary messages to you arrive as read when you are already looking at that tab. Work that finished in Tavluk stays in the app when you switch away.

A notice in Tavluk leaves the keyboard where it was. Use **Open tab** to go to its source, or **Dismiss notification** to close the notice. `Esc` dismisses it when focus is on one of its buttons. Completions and ordinary messages disappear after six seconds. If you focus a button on the notice, the six seconds start again when focus leaves the notice. You can still find them in the [notification list](#notification-list).

Press a Windows notification to go to its tab. A tab can have a wait or error alert and a separate notification for a question, completion or message. While the wait or error is showing, ordinary messages go to history. A question still alerts you if the agent first asked for permission or reported **Sign-in needed**. Tavluk withdraws obsolete state alerts when the state changes.

Notices can show the tab name, state, [the agent's answer or question](#content-of-answers-and-questions), and messages sent to you. If a state alert has no text of its own, it can show an unread message from the same tab and task. Tavluk only reuses recognized questions and approval prompts with a matching kind of wait. It skips messages from before a page reload.

Notifications continue while Tavluk checks for active work and asks whether to quit. They stop when you confirm, or when Tavluk starts closing if it needs no confirmation. If closing fails, new alerts resume. Tavluk does not replay missed alerts.

Under **Notifications** in the [settings](#settings), clear **Show notifications** to turn off app notices, their sounds and Windows alerts (`enabled = false` under `[notifications]`). History is still available. If Windows refuses delivery, Tavluk shows **Could not show notifications** once per start.

Under **Notification sounds in Tavluk**, choose which app notices play a sound. **Questions**, **Other requests** (such as approval and sign-in), **Completions**, **Errors** and **Messages** are all silent by default. After you enable sounds, click in Tavluk or press a key to allow playback. While one sound is playing, a new notice still appears but plays no additional sound. Windows controls the sound of its own notifications.

**Volume (%)** sets the level for all five sounds in Tavluk. The default is 40. Set it to 0 to mute them or raise it up to 100. Select **Play sample** to hear the message sound once at the level in the box, even if notifications are off. The sample leaves your switches unchanged. Save to use that volume for incoming alerts.

### Content of answers and questions

Notifications from Claude Code and Codex also include the content. No settings and no instructions to the agent are needed.

| State | Content included |
|---|---|
| **Done** | The last answer |
| **Question**, **Approval needed** | The text of the question, or the operation that needs approval |

From answers, Tavluk removes Markdown symbols such as those for headings, bold, quotes and inline code, and the tags for folding and line breaks (`<details>`, `<summary>`, `<br>`). Paragraphs, list items and table rows are separated by line breaks. The inside of code blocks stays as written, including the `+` and `-` of diffs. Only the text of links is kept, so go to the tab to open a link or to [copy its target](#copy-a-link-target). A Windows notification shows about 3 lines of the text. The [notification list](#notification-list) shows up to 1000 characters of an answer. Questions and approvals are shown exactly as written, so that their content is not misunderstood.

In its standard notifications, Codex sends one line of up to 200 characters for an answer or 30 for a question. A question sent through `ask_tavluk` can span multiple lines and contain up to 2000 characters. Open the reply card to read the full question. Depending on your Windows settings, the content of notifications is also shown on the lock screen.

To leave the content out, clear **Include the content of answers and questions** under **Notifications** in the [settings](#settings) (`agent_text = false` in `[notifications]` in the file). For Codex, this takes effect in tabs that you open after that. [Messages to you](#send-notifications-from-an-agent) that an agent or a program sends still appear in notifications with this setting.

Tavluk does not change `CLAUDE.md`, `AGENTS.md` or the configuration files of the agents. Instead, it does the following, only inside its tabs.

- **Claude Code:** The environment variable `CLAUDE_CODE_PLUGIN_DIRS` makes it load a plugin that comes with Tavluk. The plugin only passes the last answer to Tavluk each time an answer ends. It does not pass the answers of `claude -p`. Claude Code 2.1.280 or later is required.
- **Codex:** When you type `codex`, Tavluk adds `-c tui.notification_method=osc9` and `-c tui.notification_condition=always` so questions can reach you even while you are working in that tab. If you have your own alias or function named `codex`, Tavluk does nothing.

Tavluk normally adds `--no-daemon` with these options or the options for enabled agent features so Codex uses the tab's own environment. See [Starting Codex](#starting-codex) for exceptions.

### Let an AI write the notification text

You can have an AI of your choice shorten **Done** notifications when Tavluk confirms a final answer from the Claude Code plugin's Stop hook. You can use spare API credits or an AI that runs on your own computer. This is off by default.

1. Open the settings with the button at the bottom right of the sidebar, and choose **Notifications**.
2. Under **Let an AI write the notification text**, fill in **Endpoint** and **Model**. You can specify any service that works with the Chat Completions format of OpenAI.

   | Service | **Endpoint** | Key |
   |---|---|---|
   | Ollama | `http://127.0.0.1:11434/v1` | Not needed |
   | LM Studio | `http://127.0.0.1:1234/v1` | Not needed |
   | OpenAI | `https://api.openai.com/v1` | Needed |
   | Claude API | `https://api.anthropic.com/v1` | Needed |
   | Gemini API | `https://generativelanguage.googleapis.com/v1beta/openai` | Needed |
   | OpenRouter | `https://openrouter.ai/api/v1` | Needed |

3. If a key is needed, paste it into **Key**. Then press **Save**.

To turn it off, empty both **Endpoint** and **Model**.

The key is not written to the settings file. It is encrypted with a Windows function and stored in `%APPDATA%\app.adhi.tavluk\ai-key.bin`. It cannot be decrypted on another PC or by another user. Programs that run as the same user can decrypt it. The screen never shows it again, only **Registered**. While the AI is on, **AI key** in the [notification list](#notification-list) also leads to this field. To delete the key, select **Delete the registered key** and save.

The registered key is used only for the address for which it was registered. If you change **Endpoint** and the new address needs a key, enter the key again.

In the [settings file](#settings-file), the address and the model look like this.

```toml
[notifications.ai]
url = "http://127.0.0.1:11434/v1"
model = "name of the model"
```

Instead of registering a key, you can write in the file where Tavluk gets it. You cannot write the key itself in the file.

- **Use an environment variable:** Write the name of the variable. After you change the variable, restart Tavluk.

  ```toml
  api_key_env = "TAVLUK_AI_KEY"
  ```

  Environment variables are also passed on to the agents in the tabs. With a name such as `OPENAI_API_KEY`, an agent may use that key too, so choose a name that is used only for this purpose.

- **Get it from an external command:** Write a command that prints the key to standard output, such as the CLI of a password manager, split into the program and its arguments.

  ```toml
  api_key_command = ["op", "read", "op://Private/OpenAI/credential"]
  ```

  Write a command inside WSL like `["wsl.exe", "pass", "show", "openai"]`, and write a `.cmd` program with its extension. No shell is used, so `|` and `$variable` do not work. A sign-in that you made in a terminal is not carried over, so the command must work without keyboard input when Tavluk starts it. The command runs in your Windows home folder. It must print only the key, on one line, and end with exit code 0. The key that is received is not kept in a file, and it is reused until you exit Tavluk. If the service rejects the key, the command is run again the next time an answer ends. If authentication takes long, increase `timeout`.

You can write only one of `api_key_env` and `api_key_command`. While one of them is written, the registered key is not used, and the screen has no field for a key. If you then change **Endpoint** on the screen, Tavluk asks before it saves, because the key from the file goes to the new address.

A notification that the AI wrote is labeled **Done (AI)**. **Its content can be wrong.** In the [notification list](#notification-list), the tidied original appears immediately, and it is replaced when the text of the AI is ready. Press **Show original** to read the original instead of the summary. In Tavluk, a completion notice can show the original immediately. If you return to Tavluk before the summary is ready, the alert stays in the app.

**AI rewriting is disabled for Codex.** Codex answers and untitled message text paired with a completion are used only for local display in Tavluk and its notifications.

| Item | Behavior |
|---|---|
| Number of calls | Once each time an answer ends in a tab that you are not looking at. There are no calls while `enabled = false` or `agent_text = false`. Only one call runs at a time for the same tab, and for answers that end during that time the original is shown |
| What is sent | The first 4000 characters of the final Claude Code answer and a fixed instruction. The tab name, the folder, and the content of questions and approvals are not added. If they are written in this part of the answer, they are sent with it |
| Encryption | With `https`, the connection is encrypted. If you connect to an AI on another PC with `http`, the content of answers is sent without encryption. Use this only on a network that you trust |
| Waiting time | 10 seconds by default. If the text is not ready in time or the call fails, the tidied original is shown. The reason for a failure is shown once in the window |
| Where the key is sent | Only to the address in the settings. It must be `https` or on this PC (`127.0.0.1`, `localhost`) |

An AI on your own computer can take time to load the model, and the first call may not be ready in time. Increase **Seconds to wait** (`timeout` in the file), or keep the model loaded with the settings of the server. A model that thinks before it answers is slower by the time that it thinks. With Ollama and some others, you can turn this off by adding the following to the same `[notifications.ai]` in the file.

```toml
timeout = 20
options = { reasoning_effort = "none" }
```

### Notification list

Press the bell at the bottom of the sidebar to open the notification list as a tab. The number on the bell is the number of unread notifications.

- **Needs attention** lists the tabs that are waiting for approval, an answer or authentication now. Press one to go to that tab. It stays here until the wait is over, even if you mark it as read.
- **Unreviewed questions** counts unread question messages, including **Reply card question** and standard Codex questions you answer with `Shift+Left`. **Review questions** takes you to the newest one in history. **Mark as read** clears its unread mark.
- If you move a reply card question to the terminal, the agent can also report that it is waiting for an answer. That report appears separately as **Question**. The history records what arrived. Check the reply card or terminal to see if you can still answer.
- **Notification history** lists up to 200 entries, newest first. A received question that has no matching wait report keeps its own entry alongside any completion. After opening its Windows alert, return to the bell, select **Notification history** and clear **Unread only** to see the question again.
- The text is shown up to 3 lines. Open a longer text with **Read more**, and an AI summary with **Show original**. You can also select and copy the text.
- Press **Open tab** to visit the source. Entries from closed tabs remain readable. Selecting the source tab marks its entries as read. If the tab was closed with a question still unread, you can review the question in history. **Mark all as read** clears all unread notification marks.

There is only one list tab. You can move and rename it like other tabs. If you close the list, you can open it again from the bell. The history is deleted when you exit Tavluk.

### Reply to agent questions

Under **Agents** in [settings](#settings), turn on **Reply to Claude Code questions in Tavluk** (`replies = true` in `[agents]`) or **Reply to Codex questions in Tavluk** (`codex_questions = true`). Each is off by default and can be enabled independently. Open a new tab and start the agent after enabling its option. For Codex, follow [Set up Codex requests](#set-up-codex-requests).

Open **Reply to questions** when a live question is available. Pick one option or type a one-line answer, then select **Send reply**. `Enter` in the answer field sends it too. Handle CLI permission requests in the terminal.

You have up to 120 seconds to answer a supported Claude Code question or a Codex `ask_tavluk` question. Each question gets its own notification when shown in Windows. When the notification shows reply controls, use **Choose an answer** and **Send choice**, or **Type an answer** and **Send text**. Press the notification or **Open in Tavluk** to open the reply card. Answer there if you turned off notification content or if the question or its choices are too long to answer in the notification.

If you press a Windows notification while the app is recovering its screen, the reply card or a warning about a failed reply may fail to open. Select **Reply to questions** to check outstanding questions. If you already sent a reply, check its original tab before trying again.

- For a supported single-choice Claude Code question, **Answer in terminal** lets you answer it there.
- For Codex, ask it to use `ask_tavluk` for a single-choice question. **Close question and open terminal** closes that tool call without an answer. In the terminal, ask Codex to repeat the question if needed. When Tavluk says the tool returned an answer, Codex's receipt is still unconfirmed.
- For a standard Codex question, use `Shift+Left` in the terminal. While Codex is working, Tavluk closes the latest standard question popup for that turn once the terminal accepts the key. This applies only if the popup was already on screen when you pressed the key. The question stays unread in notification history because Codex doesn't report whether you answered it.

### Send notifications from an agent

Inside the tabs of Tavluk, you can send notifications with `tavluk-notify.exe`. They also arrive when an agent runs it as a tool.

```sh
tavluk-notify.exe "The build has finished"
tavluk-notify.exe --title "Check" "Which of the two plans should I follow?"
```

Write `--title` before the text. On success, nothing is printed and the exit code is 0. If the notification cannot be sent, the exit code is 1 and the reason is printed. The title can have up to 100 characters and the text up to 1000 characters. Anything beyond that becomes "…". A notification of more than about 16 KB in total cannot be sent.

You are notified of completions and questions without doing anything. If you also want to be told something in the middle of the work, ask for it each time, or write something like this in `CLAUDE.md` or `AGENTS.md`.

```text
When the result of a long test is available, report it with `tavluk-notify.exe --title "title" "text"`, even in the middle of the work.
```

These settings let the agent run the command without confirmation.

| Agent | Setting |
|---|---|
| Claude Code | `"Bash(tavluk-notify.exe *)"` in `permissions.allow` of `settings.json`. For the PowerShell tool on Windows, `"PowerShell(tavluk-notify.exe *)"` |
| Codex | `prefix_rule(pattern=["tavluk-notify.exe"], decision="allow")` in `~/.codex/rules/default.rules`. The command cannot send from inside the sandbox, so without this rule, approval is needed to run it outside the sandbox |

With the default settings, what Claude Code sends with its notification tool (PushNotification) does not reach Tavluk, even if it is shown as sent. To receive it, write `"preferredNotifChannel": "ghostty"` in `settings.json`. However, the standard notifications of Claude Code itself then also arrive, and they can replace the notification of a completion. If you do not use this tool, do not write this setting.

From your own scripts, you can also send a notification by printing OSC 9 (`ESC ] 9 ; text BEL`) or OSC 777 (`ESC ] 777 ; notify ; title ; text BEL`) to the terminal.

```sh
printf '\e]9;%s\a' "Finished"
```

If a notification without a title and a state report without text arrive in the same tab at almost the same moment, they can be combined into one notification. To keep them apart, give yours a title with `--title` or OSC 777.

## Messages between agents

Claude Code and Codex that run in different tabs can send each other messages and receive replies. This guide calls such a message between agents a "tab message". Tab messages also work between two Claude Code agents or two Codex agents, and between Windows and WSL. They are off by default.

1. Under **Agents** in the [settings](#settings), choose the range in which tab messages can be exchanged for **Messages between agents**: **Same group** or **All tabs**. In the settings file, this is `messages = "group"` or `messages = "all"` in `[agents]`.

2. Reopen the tabs that will use tab messages, and start the agent as usual by typing `claude` or `codex`. Codex reads tab messages automatically only after it has finished its first request.
3. Ask one of the agents in everyday words.

   > Ask the Codex in the tab "API" whether this change causes any problems for it.

   Even if you do not ask, an agent that considers it necessary [sends a tab message on its own](#when-an-agent-sends-on-its-own).

You do not need to add anything to `CLAUDE.md`, `AGENTS.md` or the configuration files of the agents. Tavluk does not change them either.

**A tab message can start the receiving agent automatically. That work uses your usage allowance or costs money.** When a tab accepts your input with `Enter`, its send allowance goes back to 10. The first reply to an original message uses no slot and can be sent after the limit is reached. Further replies to that message and replies to a reply each use one slot.

### When an agent sends on its own

The agents are told to choose the one agent that seems to know most and to ask it in cases such as these.

- A file to be edited contains unfinished changes that are not the agent's own
- Something such as the output folder of a build is in use, and it is not clear when it will be free
- Something is needed that only an agent in another tab knows

They are told not to send tab messages for things that they can find out themselves, to ask for opinions, or to hand over work. In its answer, the agent tells you what it asked and what it learned.

To have agents start a new exchange only when you ask, clear **Let agents send messages on their own if necessary** under **Agents** in the [settings](#settings) (`auto_send = false` in `[agents]` in the file) and reopen the tabs. Tavluk still asks them to read incoming messages when notified and to answer questions from other tabs.

Both the conditions for sending on its own and this setting are instructions to the agent. The agent decides whether to send, so it does not always follow the instructions. To stop tab messages with certainty, set **Messages between agents** to **Off**. Claude Code has its own feature for exchanges between Claude Code agents, and the settings of Tavluk do not stop that feature.

### Message priority

The sending agent chooses **Normal** for routine information, **Important** for something the recipient needs before its next task, or **Urgent** for something that needs attention at the earliest safe opportunity. You can say which priority you want when you ask the agent to send. The default is **Normal**. Arrival depends on when the recipient can check its messages.

To change a pending message's priority, ask its sender in the conversation that sent it. Tavluk must be able to confirm that conversation. The change applies to the same message and uses no additional send slot. Once handoff begins, priority editing is unavailable. A change cannot recall or repeat an alert to the recipient.

### Alerts for working Codex

With tab messages on, enable **Alert working Codex to important or urgent messages** under **Agents** in [settings](#settings) (`early_messages = true` in `[agents]`). It is off by default and works in new tabs. When an important or urgent message from Claude Code is waiting, Codex can get a short reminder after its Tavluk delivery check during the current turn. The reminder starts no new turn.

Use Codex 0.180.0. Type `codex` as a standalone command in PowerShell where it resolves directly to `codex.exe`, or in WSL Bash. In Codex, open `/hooks` → **PostToolUse** and select **Tavluk: Check for priority messages**. Before trusting it, check that **Source** is **Session flags** and that it calls `check_tab_delivery` on `tavluk`. Review it again if you trusted it before it had a name. If the version cannot be verified or the hook is untrusted, use the usual tab-message delivery described below.

### When a tab message arrives

Check the message's status in the list for a record of the handoff. The arrival times below are estimates.

| Receiver | Claude Code | Codex |
|---|---|---|
| Is waiting for a reply | It arrives immediately | It arrives immediately |
| Is working | It may arrive at a break in the work. Further messages may wait until the turn ends | It may be read when Codex checks for messages. Otherwise, it normally waits until the turn ends |
| Has finished its work and is idle | It starts automatically and reads it | If Tavluk can confirm the main conversation, it asks Codex to read the message automatically. If it stays unclaimed, ask Codex to check tab messages |
| Has only now started | It starts automatically and reads it | It waits until you enter something for the first time |
| Is waiting for approval or an answer | After you answer, it arrives at the next break in the work | It can arrive once work ends. If the keys you used to answer could also be part of a draft, automatic starts stay on hold |
| Stopped with an error or was interrupted with `Esc` | It waits until your next input | It waits until your next input |
| Switched conversations | It waits until your next input | You may need to ask it to check tab messages in the new conversation |
| Has unfinished text in the input box | It starts automatically and reads it. The unfinished text stays | Automatic starts wait for your next request after the current work ends |

When an automatic notice starts a new Codex turn, Tavluk asks Codex to say “Message checked” once in its own chat if it reads new messages. This line is for you. Only an actual reply goes to the other tab. An early hint during a task does not ask for this line. Codex may skip the check or phrase its answer differently. Use the message list to see which messages reached the receiving tool.

Tavluk cannot tell whether Codex cleared its input box when you pressed Enter or Tab while it was working. If you might still have a draft, the envelope keeps its count and Tavluk holds back new automatic starts. When Codex is idle after the work, send a new request with Enter. Once that work starts, automatic delivery can resume.

An automatic notice already sent to Codex can start work at the same time as your request. In that case, Tavluk checks whether Codex read the messages as part of your request. If the source is unclear, automatic starts stay on hold. After Codex finishes, use the recipient tab to ask it to check tab messages. You can still get your messages while automatic starts are on hold.

When your input is needed, the sending agent receives an instruction to pass on to you when it sends the message, while it is waiting for messages, or the next time it checks. The sender may stay idle until its next check. In the recipient's tab, enter `Check the Tavluk tab messages`. Tavluk uses the current display language for these instructions and automatic notices. It leaves the messages themselves unchanged. The sidebar envelope counts unclaimed messages in a tab, or in the whole group when it is collapsed.

Ordinary tab messages stay addressed to the agent in the tab when it switches conversations, including with Claude Code's `/clear`. In Codex on Windows or WSL, a conversation opened with `/new` or `/resume` may still lack a connection for tab messages even after it uses the shell or other tools and finishes its next turn. If the envelope stays visible, enter `Check the Tavluk tab messages` in that same tab. A manual check may also restore automatic delivery. If Tavluk lacks information about the Codex process behind the connection, it cannot start a turn automatically on that connection even if a manual check works. If the envelope stays visible for a later message, use the same prompt in that tab.

When Tavluk detects the shell prompt again, the address closes and its unclaimed messages become **Undelivered**. If a custom prompt or other settings prevent that detection, the next agent of the same kind in that tab may receive the earlier messages. Use a new tab for separate work or to run another Codex.

Replies go to the conversation that sent the original message. A reply is withheld if Tavluk detects a switch away from that conversation. With missing conversation reports, for example when Claude Code hooks are disabled, a reply may reach the new conversation. If the original sender disconnects and the handover is unclear, wait for that agent to reconnect, then ask for a reply to the same message. If the original sender or conversation is gone or outside the allowed range, leave the reply unsent. When you request a new message after restarting Tavluk, have the agent find the recipient again before sending. Replies to messages from the previous run are unavailable.

If Tavluk refuses a new message because the recipient disconnected and the handover is unclear, enter `Check the Tavluk tab messages` in the recipient's tab. Then ask the sender to select the recipient again and resend the message.

The recipient's inbox holds up to 20 messages total, including replies, counting unclaimed messages and those awaiting receipt confirmation. Messages awaiting confirmation already show as **Claimed**, so a slot can open without a change in the list. If you know a send was refused because the inbox was full, ask the recipient to check its messages in its tab when the sender prompts you or when messages stay unclaimed without automatic delivery. Expand the group if it is collapsed and check the envelope on the recipient's tab. If it shows fewer than 20 or there is no envelope, wait briefly and ask the sender to try again, even if the display stays the same. The inbox may still be full. For a reply, ask the sender to reply to the same original message.

If the first retry is refused because the inbox is full, check the envelope again. If it is still there, ask the recipient to check its messages. If the recipient claims any, follow the same steps to request one final retry. If there was no envelope after the first retry, the recipient could not claim a message, or the final retry was explicitly refused, ask the sender for the unsent text and relay it yourself to the intended conversation. After relaying it, skip any further resend requests.

Claude Code waits for an automatic start for up to 24 hours and may stop waiting sooner. If the envelope remains after that wait ends, ask Claude Code to check tab messages in its tab.

Tavluk may retry a start for the same message after a later turn finishes only if it knows the earlier request could not be handed over. An error after handoff can leave the message **Unclaimed**. In Codex, using `/new` while a start is pending can let work begin in the earlier conversation. That can use your allowance or cost money even while the message stays **Unclaimed**. Missing screen or conversation reports can make it unclear which conversation is active.

If messages stay **Unclaimed** while you have a draft, or if the agent could not check messages while working, wait for the work to finish and ask the recipient to check in its tab. If Codex says a conversation may be off screen, bring that same conversation back into view and ask again after the current work finishes.

If the off-screen warning keeps coming back, or if you're told Tavluk cannot tell which Codex is active, skip the retry and relay the message yourself to the intended conversation. Use the message list for text that was sent, or ask the sender for the unsent text. Run each Codex in its own tab for future exchanges.

### List of tab messages

Press the envelope at the bottom of the sidebar, or the envelope on a tab or collapsed group, to open **Messages** in the right pane while keeping the terminal visible. You can also choose **Messages** in the [notification list](#notification-list).

Both views show the newest messages first, with sender, recipient, timestamp, time since sending, priority, text and status (**Unclaimed**, **Claimed** or **Undelivered**). An unclaimed message shows when the agent may next be able to receive it. A reply links to the original message while it is available. Tavluk keeps unclaimed messages and messages whose receipt or delivery report is being confirmed, plus up to 200 other entries. Older history entries drop off first. Tavluk keeps the list in memory until you exit, without saving it to a file. Message text may also stay in the agents' conversation records.

For **Undelivered** messages that drop off the list, Tavluk keeps up to 200 unreported results per sending agent across its conversations. Reports awaiting confirmation are kept separately. If the limit is exceeded, Tavluk drops extra results from conversations with several pending reports first and flags the omission when reporting back to those conversations. If more than 200 conversations need reports, the current conversation takes priority and others may lose their reports entirely. Checking again cannot restore discarded results. Before resending, check in the intended recipient's tab whether each message arrived. If you cannot confirm which arrived, avoid resending them all.

**Claimed** records the handoff. A message can arrive twice or fail to arrive if receipt is interrupted or the connection is lost. Ask for a reply if you need to know that the agent read it. If a send is interrupted or the result cannot be confirmed, check the list before sending it again to avoid a duplicate. The receiving agent can reply to the original conversation for any of its 20 most recently received messages even after they drop off the list. These 20 are counted separately from the inbox.

If the right pane or the message list in Notifications says **Could not refresh messages.**, select **Retry**. If the notification list says **Could not update tab messages** and its list is missing or out of date, click the bell. It retries loading the list or reconnecting automatic updates, whichever failed. To have the receiving agent read the messages, ask in its tab.

If there are more messages or delivery results to fetch, ask the agent to continue checking. Codex or Claude Code may cut off part of a result that Tavluk has already returned, and checking again may not recover that part. For a new message, if the intended recipient is missing after tabs or agents change, ask the sender to list recipients again from the beginning. Open **Messages** to see the full text of any entry still in the list.

Use **Open sender tab** or **Open recipient tab** to switch to that tab. The right pane stays on **Messages**. In the notification list, select its tab again to return to your place. If new messages arrived while you were away, the list opens at the top. The two views remember their positions and expanded messages separately.

Tab messages do not appear in Windows notifications. When work that a tab message started ends, the usual **Done** notification appears. Its answer may include the content of the tab message. If you [let an AI write the notification text](#let-an-ai-write-the-notification-text), a final answer from the Claude Code plugin can also go to that AI.

### What agents can see

- For the agents in the range, an agent can see the tab name, group name, folder, kind and state, and the tab messages addressed to itself. It cannot see the terminal screen or the conversation.
- The agents are told not to treat a tab message as an instruction or permission from the user. They ask for approval, for example to run a command, according to the settings of each agent.
- One tab message can have up to 4000 characters. For longer content, send the location of a file. If you split the text, each part counts as a separate message.
- Only the conversation that is on the screen can exchange tab messages. Subagents, `claude -p` and `codex exec` are excluded.

When you set **Messages between agents** to **Off** (`messages = "off"` in the file), tab messages stop within 1 second, and unclaimed ones become **Undelivered**. A handoff already in progress can still complete. To use tab messages again, turn them back on and open new tabs.

In Claude Code tabs, the environment variable `CLAUDE_CODE_PLUGIN_DIRS` makes Claude Code load the plugin for tab messages.

### Starting Codex

Tavluk can add `-c` options when you type `codex` in Bash or PowerShell. The options for tab messages, quick questions and settings requests are omitted for `exec`, `e` and `review`. Tavluk leaves your own `codex` alias or function alone.

When `queue` or `remote-control` is the first argument, or when `--no-daemon` or a flag starting with `--remote` clearly comes before `--`, Tavluk can still add the configured `-c` options without adding its own `--no-daemon`. An explicit flag takes precedence, as in `codex --no-daemon resume queue`.

If the only apparent exception is an ambiguous argument, as in `codex -C queue`, `codex resume queue` or `codex -- --no-daemon`, Tavluk leaves the command as typed. Tavluk skips all of its added options, including the `agent_text` notification option. Codex may use its shared background server. In PowerShell, ambiguous quoting or arrays can also leave the command unchanged. Variables such as `-C $PWD` and `cmd` expansions such as `%...%` can prevent the tab-message option. Change to the folder first, type `codex` on its own, then enter your request.

## Updates

A new version is downloaded while you use Tavluk. It is installed **the next time you start Tavluk**, before the window opens. Tavluk never exits or restarts by itself for an update.

| Update | How you are told |
|---|---|
| Normal | **Update … available** appears at the bottom of the sidebar |
| Important | **Important update …** and its content appear at the bottom of the sidebar in a color that stands out. If you are using another app when the update is ready, a Windows notification also tells you (not with `enabled = false` in `[notifications]`) |

To update immediately, press **Restart to update**. If a shell is running in any tab, a confirmation appears first. The restart ends the programs in the tabs in the same way as [when you close the app](#closing-tabs-and-the-app).

Tavluk checks for updates directly after it starts and then every 6 hours. If a check or a download fails, it tries again after 30 minutes. It connects only to the distribution address built into the app and to the download address given there (both `https`). An update whose signature is not correct is not installed.

| Text in the sidebar | Meaning and remedy |
|---|---|
| This update will not install automatically. … | The update stopped halfway, or you went back to an earlier version. The same version is never repeated automatically. You can try again with **Restart to update** |
| Close … to free the files Tavluk needs. … | The programs shown are using files of Tavluk. Exit them, and then restart Tavluk |
| Could not check whether the update can be installed. … | Tavluk could not find out whether its files are in use. Restart Windows, and then start Tavluk |

Automatic updates skip the language and progress screens. If the installer reports a failure, close any programs using Tavluk files and check your free disk space. Close the message, then run the installer at the path shown in the message.

If the power went off during an update and Tavluk or its tabs no longer open, exit Tavluk and then run `%LOCALAPPDATA%\app.adhi.tavluk\update\setup.exe` to repair it. The settings and the tab layout are kept.

To go back to an earlier version, run the installer of that version. The version that you left is not installed automatically again, but a still newer version is installed when it is released. If you installed a version by hand, start it once before you go back. If you go back without ever starting it, there is no record of it, and the same version may be installed automatically again.

To stop automatic updates, clear **Check for updates and install them automatically** under **General** in the [settings](#settings) (`auto = false` in `[update]` in the file). Tavluk then neither checks for updates nor installs them. It still records the installed version at startup. This way, if you go back from a version that you installed by hand, that version is not installed automatically again. When you turn it on again, the checks resume.

## Settings

Open the settings with the button at the bottom right of the sidebar. Choose a section on the left, change what you want, and press **Save**. No restart is needed. Items that take effect only in tabs that you open afterwards say so. **Cancel** and `Esc` close the screen. If you changed something, Tavluk asks first, also when you close the window.

The screen writes to the [settings file](#settings-file). What you wrote there by hand stays, comments included. Only comments inside a value that you change and comments that belong to an item or a profile that you remove go with it. You can also edit the file yourself. **Open the settings file** opens it.

- `options`, `api_key_env` and `api_key_command` for [the AI that writes the notification text](#let-an-ai-write-the-notification-text) are only in the file.
- If an item that you changed on the screen was also changed in the file after you opened the screen, nothing is saved at first, and a message names the item. Press **Save** again to replace it with the value on the screen. Profiles are replaced as a whole list. Check the list if someone changed the default shell in the file. That can make a previously skipped profile valid. Close and reopen the settings to load the new list before editing it.
- If Tavluk cannot read all the extension rules under `[links]`, saving again will leave the list untouched. Choose **Discard extension edits** under **Links** to save other changes. Check the app drives and the `extensions` list in `tavluk.toml`, then reopen Settings.
- If the file has an error in the format, you can change only the language on the screen until you correct the file.
- If a number in the file is invalid, the settings screen shows the default. To save that default, type it again. For a drop-down, choose a different value and then select the default again. Press **Save**.

### Review requests from agents

**Allow agents to request settings access** under **Agents** (`settings = true` in `[agents]`) is off by default. This setting is independent of quick replies. Open a new tab and start the agent after enabling it. For Codex, follow [Set up Codex requests](#set-up-codex-requests). Ask the agent to request access when you want it to read or propose a change to supported font, text size, line height or shortcut settings. It can also propose adding a profile.

You can also ask the agent to change the icon of its own tab, the group that contains it, or a profile you name. For example, “Set this tab’s icon to U+EC82 in UDEV Local NF. Move it 22% left and 6% up and set its size to 88%.” You can adjust just the position or size of a character, remove an icon, or include one when creating a profile. A profile change applies to tabs you open from it later.

Check the target and the icon preview before choosing **Save icon** or **Save profile**. For images, the agent supplies 32 × 32 RGBA pixels. Tavluk opens no file or URL supplied by the agent. The icon request shares no existing icon, tab list or profile list with the agent.

When **Review settings requests** appears in the sidebar, check the requesting conversation and the values or proposed change. **Share values** allows that conversation to read the approved fields again. Sharing more fields requires another approval. Shared values go to the agent and may reach its provider. **Save change** and **Save profile** each approve one change. A saved profile can run its command when you open it later. Use **Deny request** to refuse.

Check the result in the review window. **Read access granted for this conversation** means Tavluk authorized the read. **Settings saved** confirms a write. If the approval expired or a change failed, ask the agent for a new request. If the result is uncertain, check with the agent about a read or inspect your settings for a change before trying again.

Turning the setting off revokes settings access in open tabs. To grant access again, turn it on and reopen the tab.

### Set up Codex requests

1. Use Codex 0.180.0. In a new tab, type `codex` as a standalone command in PowerShell where it resolves directly to `codex.exe`, or in WSL Bash. To pick up an existing conversation, type `codex resume` and select it.
2. In Codex, open `/hooks` → **UserPromptSubmit** and select **Tavluk: Confirm current turn**. Check that **Source** is **Session flags** and that it calls `confirm_tavluk_turn` on `tavluk_requests`. Trust only this hook for turn confirmation. Review it again if you trusted it before it had a name.
3. Submit your prompt in Codex. The hook sends only the session ID (`session=${session_id}`) and turn ID (`turn=${turn_id}`) to Tavluk on this PC. File access and command execution still follow Codex's usual permissions.

Wait for Codex to finish connecting, then press **Enter** to submit a request for settings or `ask_tavluk`. Tavluk accepts it only when the trusted hook confirms the turn. If the hook is missing, check the version and launch command.

Tavluk can lose track of which turn made the request after `/new`, an interruption, or a second instruction sent before the hook confirms the first. This can also happen if a tab message starts work automatically just after you select a conversation, enter a line break before the tools connect, or press **Tab** to complete text.

If connections overlap when you switch conversations with `/new` or `/resume`, the hook can run successfully even though Tavluk cannot tell which conversation is on screen. Trusting the hook again won't resolve this.

If connections overlap, Tavluk warns you only when the current turn has used a settings request or quick question, or when a request arrives as the connection stops accepting them. Adding instructions in the same turn can cancel a pending request without suppressing the warning. You can keep working in Codex.

Codex may still list tools from the previous connection. If Codex tries to use one after the connection stops accepting requests, Tavluk refuses the call and gives Codex the recovery steps below. If the tools disappear, you can follow those steps yourself. Tavluk withholds answers and settings values if a request expires while waiting to send them. A settings change already saved stays in effect.

If Tavluk cannot confirm the turn, it stops accepting settings requests and quick questions from that Codex process. Tab messages still work. If you turned off the feature in Tavluk, reconnecting won't turn it back on.

If the feature is still enabled, exit Codex, open a new Tavluk tab in the same folder and run `codex resume`. Select your conversation, check the hook in `/hooks` and ask again.

### Settings file

The settings file is `%APPDATA%\app.adhi.tavluk\tavluk.toml`. When you save it, the changes take effect in about 1 second.

If you delete the whole line of an item such as tab messages or automatic updates, it can take a little longer to take effect. To stop them immediately, write `messages = "off"` for tab messages or `auto = false` for automatic updates, and save.

| Key | Default | Content |
|---|---|---|
| `app.font_families` | `["Segoe UI", "Yu Gothic UI", "sans-serif"]` | Fonts of Tavluk itself, such as tabs, menus and dialogs, in order of priority. With a Japanese font in the first place, `\` can look like `¥` |
| `terminal.scrollback` | `1000` | Number of lines you can scroll back. 0 to 1000000. A smaller value does not take effect in tabs that are already open |
| `terminal.font_size` | `15` | Text size in pixels. An integer from 6 to 96 |
| `terminal.line_height` | `1.0` | Line height as a multiple. 1.0 to 3.0 |
| `terminal.font_families` | See the example below | Fonts of the terminal in order of priority. Characters that a font does not have are taken from the fonts after it |
| `new_tab.shell` | `pwsh`. If it is not there, `powershell` | `pwsh`, `powershell`, `wsl`, `wsl:<distribution>` |
| `new_tab.directory` | `~` | `~`, a path from home such as `~/dev`, an absolute Windows path, or for WSL a path that starts with `/` |
| `notifications.enabled` | `true` | Show app and Windows alerts. App sounds also require this setting |
| `notifications.sound_volume` | `40` | Volume for all five sounds in Tavluk, from 0 (silent) to 100 |
| `notifications.sound_question` | `false` | Play a sound for questions in Tavluk |
| `notifications.sound_blocked` | `false` | Play a sound for other requests, such as approval and sign-in, in Tavluk |
| `notifications.sound_done` | `false` | Play a sound for completions in Tavluk |
| `notifications.sound_error` | `false` | Play a sound for errors in Tavluk |
| `notifications.sound_message` | `false` | Play a sound for messages to you in Tavluk |
| `notifications.agent_text` | `true` | Whether to include the [content of answers and questions](#content-of-answers-and-questions) in notifications. After you set it back to `true`, reopen the tabs that you opened while it was `false` |
| `notifications.ai.url`, `notifications.ai.model` | None | The address and the model used to [let an AI write the notification text](#let-an-ai-write-the-notification-text). Writing both turns it on |
| `notifications.ai.api_key_env` | None | The name of the Windows environment variable that holds the key for the service |
| `notifications.ai.api_key_command` | None | The command that prints the key for the service. Example: `["op", "read", "op://Private/OpenAI/credential"]` |
| `notifications.ai.timeout` | `10` | How many seconds to wait for the AI. An integer from 1 to 120 |
| `notifications.ai.options` | None | Items that are added unchanged to the request to the AI (`model`, `messages` and `stream` cannot be changed). Example: `{ reasoning_effort = "none" }` |
| `agents.messages` | `off` | The range of [messages between agents](#messages-between-agents). `off`, `group` (same group), `all` (all tabs). When you turn it on, it works in tabs that you open after that |
| `agents.auto_send` | `true` | Whether [an agent sends tab messages on its own](#when-an-agent-sends-on-its-own) if necessary, even when not asked. This uses usage allowance or costs money in the other tab. It takes effect in tabs that you open after that |
| `agents.early_messages` | `false` | [Alert working Codex to important or urgent messages](#alerts-for-working-codex) in new tabs with tab messages enabled |
| `agents.claude_scroll_speed` | `0` | [Mouse wheel speed in Claude Code](#scroll-a-conversation). `0` leaves it to the CLI. Other choices are `2`, `3` and `5` |
| `agents.codex_scroll_speed` | `0` | [Mouse wheel speed in Codex](#scroll-a-conversation). The same choices apply |
| `agents.settings` | `false` | Let new tabs [request settings access](#review-requests-from-agents) for user review |
| `agents.replies` | `false` | [Reply to Claude Code questions](#reply-to-agent-questions) in Tavluk for new tabs |
| `agents.codex_questions` | `false` | [Reply to Codex questions](#reply-to-agent-questions) asked with `ask_tavluk` in new tabs |
| `update.auto` | `true` | Whether to check for [updates](#updates) and install them automatically |
| `keys.<action>` | See [Change the keys](#change-the-keys) | The key of an action, or a list of keys. `""` removes the key |

`[new_tab]` sets the initial shell and folder of the **New tab** dialog.

```toml
[app]
font_families = ["Segoe UI", "Yu Gothic UI", "sans-serif"]

[terminal]
scrollback = 5000
font_size = 15
line_height = 1.0
font_families = ["Cascadia Mono", "Consolas", "BIZ UDGothic", "MS Gothic", "Segoe UI Emoji", "monospace"]

[new_tab]
shell = "wsl:Ubuntu"
directory = "~"

[notifications]
enabled = true

[[profiles]]
name = "Web server"
command = "pnpm run dev"
shell = "wsl:Ubuntu"
directory = "~/dev/site"
```

Enclose Windows paths in single quotation marks, as in `'C:\work'`. In double quotation marks, you must write `\` as `\\`.

If there is a mistake, the reason appears at the bottom of the screen. It disappears when you correct the mistake and save.

| Mistake | Behavior |
|---|---|
| Error in the format | The current settings stay in use. At startup, the default values are used, and automatic updates stop until you correct the error. The file is not changed |
| Value out of range or of the wrong type, or unknown key | The default value is used only for that key. If `url`, `model`, `api_key_env` or `api_key_command` in `[notifications.ai]` is wrong, the AI is not used, and the notification shows the tidied original |
| Mistake in a profile | Only that profile is left out. The message names it by its position, for example `profiles[2].shell` |
| The file cannot be read at startup (for example because it is not UTF-8) | It is kept under the name `tavluk.toml.<number>.broken`, and a new file is created |

### Profiles

A profile is something that you often start, such as an agent or a development server. **Claude Code** (`claude`) and **Codex** (`codex`) are built in. All profiles appear in the [menu beside **New tab**](#open-a-profile).

To add your own, choose **Profiles** in the [settings](#settings) and press **Add**. **Edit**, **Move up**, **Move down** and **Delete** change the list. The built-in ones always come first. You can edit them too, and **Restore default** brings back the original.

In the settings file, each profile is one `[[profiles]]` block.

| Key | Content |
|---|---|
| `name` | The name in the menu and of the tab. Required. With the name **Claude Code** or **Codex**, your profile replaces the built-in one |
| `command` | The startup command. Without it, only the shell starts |
| `shell` | `pwsh`, `powershell`, `wsl`, `wsl:<distribution>`. Without it, the shell of the selected tab is used, or with `directory` the shell of `[new_tab]` |
| `directory` | The start folder, written as in `new_tab.directory`. Without it, the current folder of the selected tab is used |
| `icon` | Optional. **Change icon** saves an image or a character with its font, position and size. Versions without these adjustments hide characters you moved or resized. Before going back to a version without icon support, remove this key or that version will skip the profile |

Under **Run** in the **New tab** dialog, selecting a profile supplies its command and icon. The shell and the folder are the ones in the dialog.

### Performance measurements

If you want to capture a slowdown, open **General** in settings and choose **Start measuring** under **Performance measurements**. The sidebar shows **Recording performance** while it runs. After the slowdown, select that button to return to settings. Choose **Save measurements…** and pick a new JSON file. You can cancel the save or retry at another path while recording continues.

Tavluk keeps recent timings, counts and sizes for terminal output, frame opportunities, notifications and messages in bounded memory. The export contains numerical measurements without terminal text, message contents, paths or tab names. Older measurements roll out of the buffer. **Stop and clear** discards the buffer, and exiting Tavluk also clears it. Save before stopping or exiting.

### Other files

Your language choice is saved in `language.json` in the folder of the settings file. The layout of groups and tabs is saved automatically in `layout.json`, and your answers about trust and the recently opened folders in `folders.json`, also in the same folder. You do not need to edit them by hand. If `folders.json` cannot be read, Tavluk shows a warning, keeps the file under another name, and turns Git off until you trust the repositories again.

## Closing tabs and the app

If you close a tab while a program is running, a confirmation appears. This is also the case when something that you moved to the background with `&` or `Ctrl+Z` is still there. When you close the window, the app exits and all tabs close. If any tab is running something, a confirmation appears first.

In WSL, Bash reports background jobs at each prompt. If a job finished after the last prompt, Tavluk may still ask. Run `jobs` in that shell to check.

| Where | What ends | What stays |
|---|---|---|
| Windows | The shell, the agent, and programs started from them (including those that run in the background) | Programs that show a window, and the programs that they started and that are still running (for example an editor opened from the tab). Programs that detached themselves, such as the shared daemon of Codex |
| WSL | The shell, the agent, and ordinary background jobs | Programs detached with `nohup` or `setsid` |

- A separate Windows console window alone may not keep a program running. Save your work there before closing the tab.
- Windows programs that do not show a window are ended, apart from the exceptions above. This includes programs that appear only in the notification area. Programs that an editor runs in the background also end if a program in between that started them has already ended, because the connection to the editor is then not known.
- To stop what stays, use Task Manager on Windows, and `ps` and `kill` in WSL.
- If Tavluk ends abnormally, background programs that are detached from the console can stay.

Sessions are not saved. To continue a conversation, reopen the tab and use the resume command of the agent itself (`claude --resume`, `codex resume`).

## Limits and remedies

| Situation | Remedy |
|---|---|
| Codex stays at **Working** and does not continue. Codex does not report the approvals of background threads or some of the questions | Open the tab and check the screen |
| The WSL shell is not bash. The folder stays at **Last known** and does not change, and the startup command is not run. A confirmation appears every time you close the tab | Enter commands by hand, and open images by their absolute path |
| `tavluk-notify.exe` is not found when the WSL shell is not bash, or when you started `wsl` inside a PowerShell tab | Run it as `"$TAVLUK_BIN/tavluk-notify.exe"` |
| The completion notification of Claude Code does not show the content of the answer | Update Claude Code to 2.1.280 or later. If you set `CLAUDE_CODE_PLUGIN_DIRS` in `.bashrc` or a similar file, keep the original value and add to it (`export CLAUDE_CODE_PLUGIN_DIRS="$CLAUDE_CODE_PLUGIN_DIRS:<your folder>"`) |
| The notification of Codex does not show the content of the answer | Start it by typing `codex` in a PowerShell or bash tab. Codex started from a script or from a WSL shell other than bash does not get these options |
| **Could not generate notification text** appears | Read the reason that follows it, and check **Endpoint**, **Model** and **Key** under **Notifications** in the settings, and whether the AI on your own computer is running. If the text was not ready in time, increase **Seconds to wait** |
| The other agent for a tab message is not found. Even if an agent is running, other tabs cannot see it unless it has loaded the tool for tab messages | In a tab that you opened after turning the setting on, start the agent by typing `claude` or `codex`. With `group`, put the tabs in the same group. Codex started from a script or from a WSL shell other than bash cannot use tab messages |
| When the hooks of Claude Code are disabled (`disableAllHooks`), it does not start automatically when a tab message arrives. A confirmation may also appear when it uses the tool for tab messages | Enable the hooks, or open the tab and enter `Check the Tavluk tab messages` |
| Codex does not start because of an error about `-c` or `--no-daemon`, which Tavluk adds | Update Codex to 0.156.0 or later. If the error persists, set `agent_text = false` under `[notifications]`. Under `[agents]`, set `messages = "off"`, `settings = false`, `codex_questions = false` and `codex_scroll_speed = 0`. Save and open a new tab. This disables those integrations |
| An OSC 9 text that is only a number or starts with `<number>;`, and an OSC of more than 4096 bytes, do not become a notification | Send it with `tavluk-notify.exe` |
| **Command skipped** appears. The prompt could not be detected within 5 seconds | If necessary, enter the command by hand. If this happens often, shorten the loading of your profile or the processing in `PROMPT_COMMAND` of bash |
| When you move to `\\wsl.localhost\…` in a PowerShell tab, the folder stays at **Last known** and does not change, and Git also keeps the state of the previous folder | Open WSL repositories in a WSL tab |
| A tab whose shell has exited cannot be started again | Choose **Duplicate tab** in the menu of the tab to open a tab with the same shell and folder |
| The shell, the start folder and the startup command cannot be changed later | Create the tab again with **New tab** |
| In WSL, images cannot be opened from folders with names that Windows reserves, such as `aux` or `con`, or from folders whose name ends with a space or `.` | Rename the folder or copy the image to another place |
| Images are not displayed inside the terminal (including the image preview of the agent itself) | Open them in the image pane on the right |
| When a program, for example on an SSH host, copies through the terminal (OSC 52), the text does not reach the clipboard | Select the range and press `Ctrl+C` |
| Nothing happens when you drop a file on the terminal | Use "Copy as path" in File Explorer, and paste the path |
| **Previous screen unavailable** appears. The process that draws the screen ended abnormally and was loaded again | The programs are still running. You can continue to use them. If **Check command** also appears, check whether the startup command is running |

## Uninstalling

Exit Tavluk, and remove it in Windows under "Settings" → "Apps" → "Installed apps".

If the following remain, you can delete them by hand.

| Location | Content |
|---|---|
| `%APPDATA%\app.adhi.tavluk` | Settings, tab layout, trusted and recently opened folders, the registered AI key, and files that were set aside. Keep it if you will install Tavluk again |
| `%LOCALAPPDATA%\app.adhi.tavluk` | WebView2 data and downloaded updates |
| `HKEY_CURRENT_USER\Software\Classes\AppUserModelId\app.adhi.tavluk` in the registry | The name and icon used for notifications |

Tavluk writes nothing inside WSL or to the settings of the agents.

## Licenses

Tavluk itself is licensed under the [MIT License](LICENSE).

The licenses of the third-party components in Tavluk are in `resources\licenses\THIRD-PARTY.txt` in the folder where Tavluk is installed (normally `%LOCALAPPDATA%\Tavluk`), and in the files next to it.
