# Development

This page explains how to build, test and release Tavluk; see [README.md](../README.md) for the user guide and [AGENTS.md](../AGENTS.md) for the rules when you change code.

## Build and test

Keep the source in WSL and build in a copy on Windows, `%LOCALAPPDATA%\tavluk-mirror`. Each sync overwrites the copy, so never edit files there. You can delete the copy when you no longer build Tavluk.

You need:

- Windows: the latest stable Rust (MSVC), Visual Studio Build Tools (C++ and the Windows SDK), Node.js 22 (22.12 or later) or 24, pnpm, and Git for the tests
- WSL: `rsync`

1. In WSL, sync from the repository root with [sync.sh](../tools/windows/sync.sh).

   ```sh
   tools/windows/sync.sh
   ```

   The script prints the path of the copy. It keeps dependencies and build outputs in the copy. It stops if the folder is not empty and has no `.tavluk-build-mirror` marker.

2. In PowerShell on Windows, prepare the copy. `fetch-conpty.ps1` downloads Microsoft's ConPTY, which Tavluk uses for terminal processing, and checks its hash. Run it the first time and whenever the ConPTY version changes.

   ```powershell
   cd $env:LOCALAPPDATA\tavluk-mirror
   powershell -ExecutionPolicy Bypass -File tools\windows\fetch-conpty.ps1
   pnpm install --frozen-lockfile
   ```

3. Run the checks and tests. `cargo test` starts real PowerShell 7, Windows PowerShell and WSL (bash and git) processes. It also needs the ConPTY files, and `git.exe` and `node.exe` on the Windows `PATH`. The process tests briefly open windows. The notification history tests use temporary Windows notification IDs, suppress banners and sound, then clear their entries. To run just those two tests from `src-tauri`, use `cargo test --locked --lib -- windows_toast_history windows_question_history`. Test builds of the app still deliver real notifications according to their settings.

   ```powershell
   pnpm run check
   pnpm test
   pnpm run build
   cd src-tauri
   cargo fmt --check
   cargo clippy --locked --all-targets -- -D warnings
   cargo test --locked
   cd ..
   ```

4. Build the Windows x64 installer.

   ```powershell
   .\tools\windows\build-installer.ps1
   ```

   The script runs Tauri and renames the installer to `tavluk-<version>-windows-x64.exe` in `src-tauri\target\release\bundle\nsis\`.

   When changing Tauri or its NSIS hooks, check that manual setup offers both languages and shows progress. Test updates on a separately named build. With `/P /UPDATE /R`, the installer should skip both screens and restart the app on success. If a file cannot be replaced, check that the installer shows repair instructions, leaves the registered version unchanged and does not restart the app.

### Right pane checks

Use `Ctrl+click` on a commit ID in a trusted repository to open **Commit**. Click the view buttons to switch between **Search**, **Git**, **Messages**, **Commit** and **Image**, reopening the commit from the terminal as needed. Close views with **×** and with `Esc` while the pane has focus, and check that focus returns to the terminal. At the minimum pane width, click each view button and the close button and check that the controls stay clear of one another.

### Language resources

Keep English and Japanese interface text in the UTF-8 catalogs in [src/lib/locales](../src/lib/locales) for the page and [src-tauri/i18n](../src-tauri/i18n) for Rust. Add the same keys to both locales. For a new template, declare its arguments in [resources.ts](../src/lib/locales/resources.ts) or [language_schema.rs](../src-tauri/build_support/language_schema.rs) and keep the names consistent in both translations. Use the generated Rust formatters or the page formatters for substitution. The Rust build and the frontend catalog checks validate keys, arguments and nonempty strings.

Keep installer strings in [strings.nsh](../src-tauri/windows/i18n/strings.nsh), tool text under [tools/i18n](../tools/i18n) and fixed agent instructions under [i18n/messages](../src-tauri/i18n/messages) and [i18n/requests](../src-tauri/i18n/requests). Rust embeds the agent instructions at compile time. Keep only files needed at runtime under `src-tauri/resources`. Preserve stable protocol tokens and fixed text read by a client. Put language-dependent test inputs and expected text in fixtures under [tests/fixtures](../tests/fixtures) or [src-tauri/tests/fixtures](../src-tauri/tests/fixtures). Keep expectations independent of production formatters and catalogs.

Run `pnpm run check:language` for the language source check and its own tests. It also runs through `pnpm run check`. When a catalog changes, run the frontend and Rust tests and switch languages in a running test instance to check displayed strings and accessible names.

### Terminal images

Keep the image addon on the same xterm.js commit as the terminal. The Kitty decoder uses WebAssembly, so exercise a production build with the app's content security policy. Leave the Kitty keyboard extension off. Check the private `_storage.addImage` call in `fitGraphics` after an update. Remove the adjustment once the addon preserves the row count at fractional cell sizes.

In a new WSL Bash tab, display a local Markdown image in a full-screen Codex reply. Check the image, the following text and a tab switch. At 125% scaling, place a three-row image in the last three rows and verify that the first row stays in place. Check Japanese input in both Codex and Claude Code.

### Tab-message tool checks

- Copy recipient addresses and message IDs in full, including the sequence number and the 16-digit hexadecimal suffix for this Tavluk run. Check that a previous run's recipient addresses, reply IDs and continuation values are rejected. If some tab locations are still being saved, read to the last page, wait briefly, then start over once without `after`. Report any remaining gaps to the user.
- `list_tab_agents` uses `after` and `next` to continue after a recipient. `read_tab_messages` uses `sent_from` and `sent_next` to start outgoing reminders at a message ID, inclusive. Omit `wait_seconds` or set it to `0` with `sent_from`. Incoming messages and first notices for undelivered messages or messages that need user action take priority over reminders.
- When `more` or `sent_more` is positive, continue in the same turn with `wait_seconds=0`. Pass `sent_next` as `sent_from` when present. Keep the same starting point when it is absent. `sent_omitted` counts only repeated notices, and `sent_more` counts first notices that did not fit. With only `sent_omitted`, continue only if you need the remaining statuses. When `failures_dropped` is reported, tell the user the lost reports cannot be recovered and avoid bulk resends.
- Treat `now` and `after_turn` as arrival estimates. For `needs_user`, check that `tell_user` reaches the sender at send time or in a pending or later read.
- Check that `send_tab_message` defaults to `normal` and returns the chosen priority. To test `revise_tab_message`, use the full ID in the confirmed originating conversation while the message is still unclaimed. Verify that the original ID and send allowance are preserved and that both message views update. Exercise conversation switches and a receiver reading while the revision is attempted. A signal or an arrival estimate alone does not establish receipt.
- Check entries with lower IDs that become visible between pages, results before and after delivery failures or cancelled reads, and delivery held while the main Codex conversation is unconfirmed. Exercise the `HISTORY`, `INBOX`, `TEXT`, `BATCH`, `LIST_BYTES`, `READ_BYTES` and `SENT_RESERVE` boundaries in `desk.rs`, including Japanese text and emoji.
- Tavluk sets `output_token_limit = 10000` only for Codex's `read_tab_messages`. Output limits vary by client and settings, so check the visible results in both Codex and Claude Code.
- After updating Codex, test normal delivery, `/new` and `/resume`, and recovery after a manual check on Windows and WSL. On Windows, a wake with `since` checks the timestamp of the last complete rollout record in `YYYY-MM-DDTHH:MM:SS.mmmZ` format. The tail starts at 8 KiB and can grow to 1 MiB. A missing record or a timestamp that is invalid or older than `since` leaves the wake on hold during lookup, for up to about 60 seconds. On WSL, verify which rollout files the parent still holds, including cases where a file is deleted or renamed while open.

### Agent settings requests and question replies

- Exercise the default-off options under `[agents]` independently. Enable each in a new tab, then disable it with a request pending. Cover Codex and Claude Code in Windows and WSL. The settings and question channel uses its own launch flags and token. Tool registration grants neither tab-message access nor authority to start work.
- For settings requests, check field filtering, approval of an expanded read scope, revocation at conversation changes, and a stale change preview after an outside edit. Each write requires its own decision in Tavluk. Saving a proposed profile only adds it to the file. Check the result in the review window against the saved file. A conflict after approval must show that the change failed. A slow save can still finish after the window reports an unknown result. Confirm that a second click cannot repeat it.
- Check that no consent or answer can cross a tab generation, connection or conversation. For Codex, exercise `/new` with both a reused server and overlapping connections. Exercise a Tab-queued submission on both sides of a message wake, including before the Working report and across a helper reconnect. An ambiguous caller must be refused. A standalone Tab and a later manual turn must not disable the service by themselves. Confirm recovery by relaunching Codex and choosing the conversation with `codex resume` at startup.
- Check a Claude Code single-choice question, a Codex `ask_tavluk` question and an ordinary Codex `Shift+Left` question. Check the live card, notification history and expiry separately. The native Codex question and CLI approval prompts are answered in the terminal. An `ask_tavluk` result sent by the tool does not confirm that Codex received it.
- For `early_messages`, verify the gate against Codex 0.180.0 running directly as `codex.exe` via PowerShell or standalone in WSL Bash. In `/hooks` → **PostToolUse**, select **Tavluk: Check for priority messages**. Verify **Session flags** as the source and `tavluk/check_tab_delivery` as the target before trusting it. Check that the fixed hint carries no message text and starts no turn. Also test the usual delivery with the feature off, with the hook untrusted and with a version that fails verification.

### Performance measurement exports

Use **Start measuring** under **General** in an isolated test instance. Save once while idle and again after the workload, then stop the collector. The export uses two independent monotonic clocks. Compare intervals within each clock. A frame sample measures time between callbacks, without tying a paint to a terminal write.

Each sample contains elapsed milliseconds since recording started, a stage code, a count or byte volume, and a duration in microseconds where relevant. The native buffer holds up to 32,768 samples and the page buffer up to 16,384. The export has separate loss counts for the native and page buffers. The native count also includes samples skipped when the collector is busy. See the stage definitions in [profiling.rs](../src-tauri/src/profiling.rs) and [profiling.svelte.ts](../src/lib/profiling.svelte.ts).

Test buffer wrap, disabling and saving to a new local file. Cancel a save or try saving to an existing path and check that recording continues and the existing file is preserved. Inspect the export for unexpected fields or strings using synthetic terminal and message content.

## License notices

The installer contains the licenses of the third-party components, from `src-tauri/resources/licenses/`. [licenses.mjs](../tools/licenses.mjs) writes `THIRD-PARTY.txt` there from the crates in `Cargo.lock` and the npm packages that the page imports. Run it after every change of a lockfile or of an import from a package. CI stops if the file is out of date.

1. In the Windows copy, after a sync and `pnpm install --frozen-lockfile`, run the script. It uses no network, so `cargo fetch` first gets the crates.

   ```powershell
   cargo fetch --locked --manifest-path src-tauri\Cargo.toml
   node tools\licenses.mjs
   ```

2. Copy `src-tauri\resources\licenses\THIRD-PARTY.txt` back to the repository in WSL, and commit it. `node tools\licenses.mjs --check` only compares.

If a package has no license file and the script knows no text for its license, it stops. Then add the source of the text at the top of the script.

The other files in the folder are unchanged copies, and nothing checks them. Compare them by hand when their component changes:

| File | Copied from |
|---|---|
| `RUST-STANDARD-LIBRARY.html` | `share\doc\rust\COPYRIGHT-library.html` in the folder that `rustc --print sysroot` prints |
| `WEBVIEW2-LOADER.txt` | `LICENSE.txt` in the NuGet package `Microsoft.Web.WebView2`, in the version of the loader in `webview2-com-sys` |
| `NSIS.txt`, `NSIS-TAURI-UTILS.txt` | `COPYING` and `LICENSE_MIT` in the NSIS folders that `pnpm tauri build` puts into `%LOCALAPPDATA%\tauri` |
| `TINY-INFLATE.txt`, `UNICODE-TRIE.txt` | `LICENSE` in the npm packages `tiny-inflate` and `unicode-trie`. `@xterm/addon-unicode-graphemes` contains their code without the license |

## Publish an update

[GitHub Actions](../.github/workflows/release.yml) builds the Windows x64 version. A push to `main` or a manual run on `main` only checks and builds. A push that changes only Markdown files starts nothing. The checks, the tests and the installer build run as three jobs side by side, so this part of a run takes as long as the slowest of them. Each job starts with the same four steps: change them in all three jobs together. The workflow uses the Rust version in its `RUSTUP_TOOLCHAIN`: raise it only after all checks above have passed with the new version, and then also compare `RUST-STANDARD-LIBRARY.html` ([License notices](#license-notices)). **When you push a new stable version tag, the workflow automatically signs the installer that passed the checks and publishes it on GitHub Releases. If a check or the build fails, nothing is published. With the setup below, no approval on GitHub is needed.**

### Set up GitHub once

1. Use the public repository [adhi-jp/tavluk](https://github.com/adhi-jp/tavluk) as the distribution source. Tavluk gets updates without signing in. Before you make the source public, check what becomes visible, including the history.
2. In GitHub, open Settings → Rules → Rulesets and protect the tags `v*`. Allow only release managers to create them, and forbid updates and deletions. Also review changes to `main` and to the workflow.
3. In Settings → Environments, create the [environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) `release`. Set Deployment branches and tags to **Selected branches and tags**, and add only `v*` with the type **Tag**. Turn **Required reviewers** off.
4. After you set up this protection, add these two secrets to the **Environment secrets of `release`**. Do not use repository or organization secrets with the same names.

   | Name | Value |
   |---|---|
   | `UPDATER_KEY` | The exact content of the private key file for Tavluk. Do not use the file name or the `.pub` file |
   | `UPDATER_KEY_PASSWORD` | The password of that key. Not needed for a key without a password |

   Also keep the private key and its password in a safe place outside GitHub and the repository. The public key and the update address that released versions trust are built in from `plugins.updater` in [tauri.conf.json](../src-tauri/tauri.conf.json). If you lose the private key, released versions can no longer update automatically.

Only if you publish independently from another distribution source, create a separate key with `pnpm tauri signer generate -w <key path>`, and change both `pubkey` (the content of the `.pub` file) and `endpoints`. For updates of Tavluk itself, use the existing key.

### Publish a version

1. Set `version` in `src-tauri/Cargo.toml` to a higher value than every released version. Run `cargo update --workspace --offline` in `src-tauri`, and commit `Cargo.toml` together with `Cargo.lock`. For an important update, also set `important_below` in `[package.metadata.update]` to the new version: users of older versions are then notified. Never lower this value afterwards.
2. Run all the tests above on Windows, because CI leaves out the tests that need a real WSL environment or a desktop. To try the workflow without publishing, open **Build and release Windows x64** in Actions, choose Run workflow and select `main`.
3. Review the commit to publish and its workflow before you tag it, because the workflow in the tagged commit is the one that runs. Give that commit on `main` a tag of the form `v<number>.<number>.<number>`, and push both together: then only the run of the tag builds the commit. This example is for version `0.2.0` when `HEAD` is the reviewed commit. The subject of the annotation becomes the description of an important update (500 characters at most). It is in Japanese because the Japanese interface shows it.

   ```sh
   git tag -a v0.2.0 HEAD -m "伝言を取り消した後、すぐに再取得できるようにしました"
   git push --atomic origin main refs/tags/v0.2.0
   ```

4. GitHub Actions checks that the tag matches the app version and that the commit is in the history of `main`. Three jobs then run side by side: `lint` checks the code, `test` runs the tests, and `windows` builds and inspects the installer. If a check or a test fails, the run can still hold the installer as a build artifact. It is unsigned and is not published.
5. Only after all three jobs have passed, a job used only for signing signs that installer, includes the version number in the signature, and verifies the signature with the built-in public key. Only a separate job has permission to publish. That job attaches the installer and `latest.json` to a draft, compares the hashes of both, and then publishes the draft as a stable release. After publication, check that you can download the [latest update information](https://github.com/adhi-jp/tavluk/releases/latest/download/latest.json) and the file it names without signing in.

The workflow stops if a draft or a published release already exists for the same tag. If a failed upload leaves an unpublished draft, check its content, discard it, and then retry the original run. If a run fails for a passing reason, such as a download, run it again. If the code is at fault, publish the repair under a new version, because the tag cannot be moved. You cannot withdraw a published version from PCs that have already downloaded it. Fix the problem and publish a new version.

### Build the update files on your PC

Use [release.ps1](../tools/windows/release.ps1) to create `tavluk-<version>-windows-x64.exe` and `latest.json` in `src-tauri\target\release\bundle\update\`. Run the commands below in the Windows copy. If the script asks for the password of the key, enter it.

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = "<path of the private key file>"
powershell -ExecutionPolicy Bypass -File tools\windows\release.ps1 -BaseUrl https://github.com/adhi-jp/tavluk/releases/download/v0.2.0 -Notes "直した内容"
```

The text in `-Notes` is in Japanese because the Japanese interface shows it.

The script accepts only `https` addresses. Before it builds, it empties `bundle\update` and deletes the installer and signature of the same version in `bundle\nsis`. Copy files that you want to keep to another folder first. After the build, it stops if the key does not match the public key in [tauri.conf.json](../src-tauri/tauri.conf.json).
