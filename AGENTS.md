# Tavluk

Windows terminal for CLI AI agents: Tauri 2 and Rust behind a Svelte 5 page with xterm.js. User guide: [README.md](README.md).

## Layout
- `src-tauri/src/pty/`: ConPTY, processes and jobs, sessions, output transport. `osc.rs` and `status.rs`: agent state. `shell.rs`: command lines and environment. `message.rs`, `inbox.rs` and `bin/tavluk-notify.rs`: messages that agents send to the user.
- `src-tauri/src/paths.rs`: the only gate from terminal text to a file. `git.rs`, `images.rs`, `preview.rs`, `open.rs` build on it.
- `src/lib/`: page logic without markup, tested in `tests/unit/`. `src/components/`: markup.
- `src-tauri/resources/shell/`: scripts loaded into the user's PowerShell and bash.
- `src-tauri/resources/claude/`: plugin that Claude Code loads in our tabs through `CLAUDE_CODE_PLUGIN_DIRS`. Its Stop hook starts `tavluk-notify.exe --claude-stop` by a path relative to the plugin: keep both in the same places in the installer.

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
| Windows only, repository root | `pnpm tauri build` (NSIS installer) |

- Run `pnpm run build` before clippy and the Rust tests: Tauri embeds `dist` at compile time.
- `cargo test` needs the ConPTY files, both PowerShell versions, `node.exe` on `PATH`, and WSL with bash and git. Report what you could not run.
- An installed Tavluk and its agents may be running on the same PC. Start a test instance only with `TAVLUK_DATA_DIR` set to a separate folder: it gets its own settings, layout and notification id, and runs beside the installed one.
- Tests that start real processes stop only what they started, by handle or process id. Never `taskkill /IM`, `wsl --shutdown` or `wsl --terminate`.
- `vite build --mode e2e` exposes `window.__tavluk` for driving the page. Never put that build into an installer.

## Pinned versions
- `@xterm/*` is one beta set. Change all packages together, never to a range. The code uses the private `_core.coreService.onUserInput`; check it, and have a person type Japanese into both agents after every update.
- ConPTY: version and SHA-256 in `fetch-conpty.ps1` change together. Never fall back to the ConPTY in Windows: Claude Code then stops reporting its state without any error.
- `tauri` and `tauri-build` are exact in `Cargo.toml`; both lockfiles are committed.

## Rules that are easy to break
- Terminal text is untrusted, including directory reports, link targets and agent messages. It must never cause network access or run anything. Check a path with `LocalFiles` before touching it: a server name alone makes Windows connect. Only Ctrl+click opens, and only images and http(s).
- Git also runs in directories that a program printed. Keep the options that stop repository configuration from running commands, and never fetch. One accepted exception: `git status` runs the clean filters of an ordinary repository.
- The page gets image ids, never file paths to load. Keep the CSP and `capabilities/default.json` minimal.
- Agent state comes only from OSC 7501. Silence is never "done" or "waiting"; without a report the state is unknown.
- Messages for the user come only from OSC 9, OSC 777 and the pipe, all through `Message::new`. They are plain text to show and never change the agent state or the "needs the user" count.
- One end of a turn gives one notification. An `answer` from the pipe is not a message: it waits in its tab, is shown only with the next "done", and is forgotten when the state changes, so that an answer refused by a Stop hook of the user never shows. A message without a title and a state without a text wait 300 ms for each other, because Codex sends both in no fixed order. The `msg` of OSC 7501 is the third source of text; `status.rs` checks it.
- The pipe names a tab by id and generation. A silent client must not delay others or the exit of the application.
- The notification list is an ordinary layout entry with `kind: "notices"` and no process: ask `sessions.canStart` before starting anything. Its content stays in memory and is never written to disk.
- Rust answers `OSC 7501;?` before it publishes the output that held the query. Claude Code stays silent if another reply comes first.
- Acknowledge every output byte, from xterm's write callback. The reader pauses at 512 KiB unacknowledged, so a missed one freezes the tab.
- Hidden tabs keep their terminal: it must answer queries. Do not unmount it.
- Input belongs to the tab and generation of the key press, also when a paste is still being read. Never look up the active tab later.
- Processes are created suspended, assigned to the tab's job, then resumed. The job allows breakaway and does not kill on handle close. Closing ends its members except programs with a visible window and their children. Never search for processes by name.
- Nothing starts by itself after a restart. A reload of the page attaches to running sessions and starts none.
- `codex` typed in a tab gets `-c tui.notification_method=osc9`. In PowerShell the option is written into the typed line: a function loses `--`, splits `a,b` and passes no piped input.
- Shell scripts keep the user's prompt, hooks and exit status. Never write to the user's shell or agent configuration.
- Installed copies may already have `layout.json` and `tavluk.toml` files: new layout fields need a serde default, and an unreadable file is renamed, not overwritten.
- Interface text is Japanese, short, and says what to do. Update README.md when behaviour changes.
