# Tavluk

Windows terminal for CLI AI agents: Tauri 2 and Rust behind a Svelte 5 page with xterm.js. User guide: [README.md](README.md) (English) and [docs/README.ja.md](docs/README.ja.md) (Japanese). Building and releasing: [docs/development.md](docs/development.md).

## Layout
- `src-tauri/src/pty/`: ConPTY, processes and jobs, sessions, output transport. `osc.rs` and `status.rs`: agent state. `shell.rs`: command lines and environment. `message.rs`, `inbox.rs` and `bin/tavluk-notify.rs`: messages that agents send to the user. `ai.rs`: notification text written by an AI, and its key. `update.rs`: automatic updates.
- `src-tauri/src/settings.rs`: reads `tavluk.toml`. `settings_edit.rs`: what the settings screen shows and writes into it. `fonts.rs`: installed fonts.
- `src-tauri/src/messages/`: messages that agents in different tabs send each other. `desk.rs` holds every rule and does no input or output, `mod.rs` the pipe and the threads. `bin/tavluk-agent.rs`: MCP server and hooks that run in the tabs. `holders.rs`: which programs use a file.
- `src-tauri/src/paths.rs`: the only gate from terminal text to a file. `git.rs`, `images.rs`, `preview.rs`, `open.rs` build on it. `folders.rs`: trusted, refused and recent folders.
- `src/lib/`: page logic without markup, tested in `tests/unit/`. `src/components/`: markup.
- `src-tauri/resources/shell/`: scripts loaded into the user's PowerShell and bash.
- `src-tauri/resources/claude/`: plugin that Claude Code loads in our tabs through `CLAUDE_CODE_PLUGIN_DIRS`. Its Stop hook starts `tavluk-notify.exe --claude-stop` by a path relative to the plugin: keep both in the same places in the installer. The same holds for `resources/claude-messages/` and `tavluk-agent.exe`, loaded only with `[agents] messages` on.

## Working copy
- The WSL checkout is the source. `tools/windows/sync.sh` copies it to `%LOCALAPPDATA%\tavluk-mirror` and prints the path. Each sync overwrites the mirror and deletes extra files: never edit there, and copy back a lockfile that changed there.
- `conpty.dll` and `OpenConsole.exe` are not in Git. `tools/windows/fetch-conpty.ps1` puts them into the mirror, and sync keeps them.

## Checks
Use pnpm, and install only with `pnpm install --frozen-lockfile`.

| Where | Commands |
| --- | --- |
| WSL or Windows, repository root | `pnpm run check`, `pnpm test`, `pnpm run build` |
| WSL or Windows, `src-tauri/` | `cargo fmt --check` |
| Windows only, `src-tauri/` | `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` |
| Windows only, repository root | `./tools/windows/build-installer.ps1` (NSIS installer), `./tools/windows/release.ps1` (signed update, needs the signing key) |

- Run `pnpm run build` before clippy and the Rust tests: Tauri embeds `dist` at compile time.
- `cargo test` needs the ConPTY files, both PowerShell versions, `node.exe` on `PATH`, and WSL with bash and git. Report what you could not run.
- An installed Tavluk and its agents may be running on the same PC. Start a test instance only with `TAVLUK_DATA_DIR` set to a separate folder: it gets its own settings, layout and notification id, and runs beside the installed one.
- Tests that start real processes stop only what they started, by handle or process id. Never `taskkill /IM`, `wsl --shutdown` or `wsl --terminate`.
- `vite build --mode e2e` exposes `window.__tavluk` for driving the page. Never put that build into an installer.

## Pinned versions
- `@xterm/*` is one beta set. Change all packages together, never to a range. The code uses the private `_core.coreService.onUserInput`; check it, and have a person type Japanese into both agents after every update. Look then also at a search match in a full-screen program: the typings promise decorations only for the normal screen.
- ConPTY: version and SHA-256 in `fetch-conpty.ps1` change together. Never fall back to the ConPTY in Windows: Claude Code then stops reporting its state without any error.
- `tauri` and `tauri-build` are exact in `Cargo.toml`; both lockfiles are committed.
- `src-tauri/windows/installer.nsh` relies on names in the installer template of `@tauri-apps/cli`. After changing that package, update a separately named build from one version to the next, on a PC with Defender: Windows Sandbox has none, and it reads each new file.

## Rules that are easy to break
- Terminal text is untrusted, including directory reports, link targets and agent messages. It must never cause network access or run anything. One deliberate exception: with `[notifications.ai]` set, `ai.rs` sends the last answer of a finished turn to that one address. Nothing else is sent, nothing from the text chooses the address, and the reply is only plain text for the notification. Check a path with `LocalFiles` before touching it: a server name alone makes Windows connect. Only Ctrl+click opens, and only images and http(s). One command in the menu of a tab also opens: a local folder that passed `LocalFiles`, shown in File Explorer as a folder and never run as a program.
- Git starts only at a root that the user trusts. `git.rs` finds the root without Git, never follows a link named `.git`, and asks `folders.rs` directly before the one place that starts Git, also after a wait. Git runs exactly there and never searches above: Windows holds the root open until Git has ended, WSL compares it in the process that becomes Git. Images need no Git. Keep the options that stop repository configuration from running commands, and never fetch. Without `--ignore-submodules=dirty` Git also runs inside submodules, which the user has not approved. In a trusted repository `git status` runs its clean filters.
- A decision about trust holds for one root in one environment. Only the dialog for a new tab and the profiles ask; `cd`, duplicate, **Start** and a restart never do. Without trust the shell and the chosen command still run.
- A folder that a shell reported stays `reported` when it becomes a suggestion or the folder of a profile: `LocalFiles` checks it before anything touches it. Only a path that the user typed may name a share.
- The page gets image ids, never file paths to load. Keep the CSP and `capabilities/default.json` minimal.
- With `[agents] messages` on, a message starts a turn of the receiving agent. This is the one automatic start of paid work, and the user chose it with that setting. Keep its limits: 10 messages per tab after the last Enter of the user, where only the first answer to a question is free; one call per resting hook of Claude Code and per finished turn of Codex; none after Esc, an error or a question, and none into a conversation that is not on the screen. Only accepted input of the user refills the 10; a reply of the terminal never does. `auto_send` only chooses which text `tavluk-agent.exe` gives the agent, because Tavluk cannot tell whether the user asked for a message. The first line of that text stays within 250 characters: Codex shows its model no more until it looks for the tools. After a change of the text, try it with both agents, also on work that needs no message.
- A message goes only through `tavluk-agent.exe` and its pipe, never through the terminal: nothing is typed into a tab. Its text reaches the other agent marked as not from the user, and the page as plain text. It is no notification and changes neither the agent state nor the "needs the user" count.
- A tab proves itself with a random token that ends with the shell. The rules live in `desk.rs` under a set clock: change a rule there with a test that fails without it, and keep files, pipes and locks out of it.
- `tavluk-agent.exe` lives as long as the agent, and a running one blocks an update. It must end within a second when Tavluk closes its pipe, also with a full stdout or a running `codex queue`. Create the next pipe instance before the present one can close.
- Agent state comes only from OSC 7501. Silence is never "done" or "waiting"; without a report the state is unknown.
- Messages for the user come only from OSC 9, OSC 777 and the pipe, all through `Message::new`. They are plain text to show and never change the agent state or the "needs the user" count.
- One end of a turn gives one notification. An `answer` from the pipe is not a message: it waits in its tab, is shown only with the next "done", and is forgotten when the state changes, so that an answer refused by a Stop hook of the user never shows. A message without a title and a state without a text wait 300 ms for each other, because Codex sends both in no fixed order. The `msg` of OSC 7501 is the third source of text; `status.rs` checks it.
- An update never closes or restarts Tavluk by itself. It is applied in one place: `setup`, before the window. The button is an ordinary restart after the question about open tabs.
- Each release is tried once by itself. Never delete the staged update: it stops repetition, keeps away a version the user went back from, and is the installer for a repair. An installation is complete when the registry names its version, not when the new `tavluk.exe` runs.
- The installer replaces `tavluk.exe` in one step and every other file in place: with one of those in use it stops half-way. Ask the Restart Manager about all files first. A program that only reads `update\setup.exe` is no running installer. A start that meets the running installer exits at once: it holds `tavluk.exe`.
- `important_below` in `Cargo.toml` is a threshold and never goes down. The version stands only in `Cargo.toml` and `Cargo.lock`.
- The key for `[notifications.ai]` comes from one of three places: `ai-key.bin` (entered by the user, encrypted with DPAPI, bound to the url), `api_key_env`, `api_key_command`. Never put it as plain text in a settings file or into the Windows Credential Manager. A key never reaches the page, a message or a log, and goes only to the configured address, over https or to this machine. Messages about the command never contain its output.
- Only answers are tidied as Markdown and sent to the AI. Questions, approvals and messages of other programs are shown as they came and never sent. The list gets the tidied original at once; only the Windows notification waits for the AI, and it says `Done (AI)` or `完了（AI）`. In the list the generated text stands in place of the original until the entry is unfolded, never beside it. Keep expansion and navigation separate. A late summary must never change the action of the tab button.
- Keep live waits separate from history. Reading history never resolves a wait or acknowledges unrelated terminal output. A completion stays in the app if Tavluk has focus at the report or at delivery. Never replay it on blur. Withdraw obsolete state notifications and keep ordinary messages from replacing an outstanding wait or error on Windows.
- The pipe names a tab by id and generation. A silent client must not delay others or the exit of the application.
- The notification list is an ordinary layout entry with `kind: "notices"` and no process: ask `sessions.canStart` before starting anything. Its content stays in memory and is never written to disk.
- Rust answers `OSC 7501;?` before it publishes the output that held the query. Claude Code stays silent if another reply comes first.
- Acknowledge every output byte, from xterm's write callback. The reader pauses at 512 KiB unacknowledged, so a missed one freezes the tab.
- Hidden tabs keep their terminal: it must answer queries, and the search reads it. Do not unmount it.
- A search pattern runs only in `search-worker.ts`, which is ended after 3 seconds: in the page a regular expression can stop the input and output of every tab. A result holds the lines of its tab, never a row or marker of xterm: both point elsewhere once a hidden tab gets its width. A match is coloured, never selected: a selection changes what `Ctrl+C` and the right click do.
- The right pane shows one view at a time: search, Git, or the image of the tab, which covers the others when it is opened. The list of changed files comes from the same `git status` call as the numbers, at most 500 per kind. It only displays: a file name is untrusted text.
- Input belongs to the tab and generation of the key press, also when a paste is still being read. Never look up the active tab later. A paste is decided at its turn in the queue. Keys behind it wait for the answer and are dropped with a refused paste; replies of the terminal pass it. A `paste` event of the browser (`Shift+Insert`) takes the same way as our own keys: xterm would send its lines without the question.
- Every shortcut is looked up by the name that `keyName` in `keys.ts` gives a key press. The settings hold and show the same name. Rust checks only the form of `[keys]`, the page everything else. A key that the user wrote wins over a default without a message, so a new default never breaks a settings file. `Ctrl+C` is never an action, and a key that types a character needs `Ctrl` or `Alt`.
- The settings screen writes `tavluk.toml` only through `settings_edit.rs`, and only the names in its list. `api_key_command` starts a program: neither it nor `api_key_env` or `options` may come from the page. The text is exchanged at the place of the value, never printed again from a parsed document: comments, order and unknown keys belong to the user.
- A save never overwrites a change from outside unasked. Each group of values has a stamp of what the screen was shown; values that act only together share one, such as the address of the AI, its model and the source of its key. A new setting needs its name in `settings_edit.rs`, in `settings-form.svelte.ts` and in both guides.
- Processes are created suspended, assigned to the tab's job, then resumed. The job allows breakaway and does not kill on handle close. Closing ends its members except programs with a visible window and their children. Never search for processes by name.
- Nothing starts by itself after a restart. A reload of the page attaches to running sessions and starts none.
- `codex` typed in a tab gets `-c tui.notification_method=osc9` with `agent_text` on, and `-c mcp_servers.tavluk=…` with messages on, except for `exec`, `e` and `review`. Either puts `--no-daemon` first, so that Codex keeps the environment of its tab, except with `queue`, `remote-control`, `--remote*` or `--no-daemon`. In PowerShell the options are written into the typed line: a function loses `--`, splits `a,b` and passes no piped input.
- Shell scripts keep the user's prompt, hooks and exit status. Never write to the user's shell or agent configuration.
- Installed copies may already have `layout.json`, `folders.json` and `tavluk.toml` files: new layout fields need a serde default, and an unreadable file is renamed, not overwritten. A name that Tavluk gives needs `autoName`: it then follows the display language, and a name that the user typed never changes.
- Keep interface text short and actionable in both English and Japanese. Use the message catalogs for new text. When behaviour changes, update README.md and docs/README.ja.md together. Both are for users: quote interface text as it appears on the screen, and put development notes into docs/development.md.
