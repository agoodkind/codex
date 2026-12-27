# Codex fork changelog

Each entry links to the pull request that introduced the change. Entries follow merge order, newest first. Release links identify tags that point directly to that merge commit. Dates use UTC.

## [PR #170](https://github.com/agoodkind/codex/pull/170)

- Each local CLI remembers the active turn when a connection breaks or the CLI restarts. The replacement checks saved history and can continue unfinished work even if the original daemon cannot respond.
- The updater uses existing writer locks to identify chats without an open terminal. Codex records ownership in the normal history entry without creating another file or adding a write per turn.
- Tests cover duplicate requests, cancellation, stale history and the five-second shutdown deadline. Two live chats continued automatically with the original daemon suspended, both with open terminals and with both terminals closed.

## [PR #168](https://github.com/agoodkind/codex/pull/168)

- On macOS, the login agent installer sets `ProcessType` to `Interactive`. Managed daemons request User Interactive priority for the runtime thread and workers, including after updates. Tests verify worker priority and check that other commands retain their existing priority.

## [PR #166](https://github.com/agoodkind/codex/pull/166)

- Add text after `/suggest` to guide one editable draft. Codex can rephrase the guidance and waits for Enter to send the draft. Running `/suggest` alone still generates a fresh draft from the conversation.
- Tests cover live and queued commands, guidance in empty and active chats, cancellation, and recovery of the previous automatic suggestion.

## [PR #165](https://github.com/agoodkind/codex/pull/165)

- With the composer empty, Esc restores the last queued follow-up for editing. Enter sends waiting messages immediately in local chats. Tests cover transcript navigation, resumed turns, repeated Enter presses, images, and messages awaiting delivery confirmation.

## [PR #164](https://github.com/agoodkind/codex/pull/164)

- Compatible daemons record unfinished turns separately so saved chats can resume automatically when the full update snapshot times out. The replacement checks for cancellations, completed work and newer instructions before continuing.
- The terminal shows how long the update interrupted each chat. Reopening the chat preserves the duration.
- The local update test suspends one Code Mode worker and verifies that two other chats each resume once after three snapshot timeouts. It checks that neither chat repeats its command or displays the private recovery instruction.

## [PR #163](https://github.com/agoodkind/codex/pull/163)

- Choose **Fork → Model preferences** to set or clear the model and reasoning effort that `/model` highlights for each account. Tests cover saving and clearing preferences, unavailable choices, account isolation, and existing chat selections.
- The picker shows `Gemini (loading...)` while it waits for models. Tests distinguish pending providers from providers that fail to load.

## [PR #159](https://github.com/agoodkind/codex/pull/159)

- Codex collapses blocked hook reports into one red row per hook. Expand the row to see the original shell command and the full report. The app server includes the command in the optional `blockedCommand` field when a hook prevents shell execution.
- Tests cover repeated output, row color, expansion, transcript access, and notifications with and without the original command.

## [PR #158](https://github.com/agoodkind/codex/pull/158)

- The managed CLI reports saved chats started in the account's home directory to terminals that support OSC 7577. Tests cover the conversation ID, working directory, and executable checks for Git repositories, other workspace roots, and symlinks to project copies.

## [PR #157](https://github.com/agoodkind/codex/pull/157)

- Up moves waiting messages into the composer without stopping the turn. The new `turn/steer/withdraw` request returns a message sent with Enter if the model has not read it. Cloud and older servers do not support the request.
- Ctrl+Enter or Ctrl+X Ctrl+S stops the current response and sends the waiting messages and the draft as one new turn. `tui.keymap.chat.send_queued_now` changes the shortcut. Cloud chats do not support it.
- Outside Cloud chats, Esc sends waiting Tab messages in order and keeps the draft. Before, Esc moved them into the composer without sending them.
- New `ag_` tests cover each shortcut and the server request. Existing tests that press Up with a message queued expect the message to return.

## [PR #156](https://github.com/agoodkind/codex/pull/156)

- The `codex-release-stamp` crate compiles the release version and commit into `codex`. A Linux release that changes only those values can reuse the optimized `codex-cli` modules.

## [PR #155](https://github.com/agoodkind/codex/pull/155)

- On macOS, the background updater installs the package that terminals and the daemon share. A terminal that finds a release asks the updater to install it and restarts after the update finishes. Terminals no longer show a false installation failure.
- `codex update` asks the background updater to install the release and waits for the result. A terminal installs the release itself if neither the daemon nor its updater is running, or if only the CLI is behind.
- Tests check which process installs a release and the updater's delay after a failed check.

## [PR #154](https://github.com/agoodkind/codex/pull/154)

- Linux releases install the musl cross-compiler from the immutable `musl-cross-2652` release in this repository. The release for PR #153 failed because the upstream project replaced the compiler file and its checksum changed.

## [PR #153](https://github.com/agoodkind/codex/pull/153)

- The macOS release link sets `--slop_scale=65536`. LLD reserves more room for the small jumps that it adds to calls longer than 128 MB. With the default, the link for PR #151 failed with `thunk range overrun`.

## [PR #151](https://github.com/agoodkind/codex/pull/151)

- On Apple silicon Macs, the CLI and managed daemon launch the same executable. Updates replace the package at a fixed path and save the previous version for recovery.
- Open terminals detect a replacement at the same path. Disabling automatic daemon updates also blocks automatic updates to the shared installation from a terminal.
- Tests check migration, rollback, and the executable path that macOS reports across two updates.

## [PR #152](https://github.com/agoodkind/codex/pull/152)

- Values that a chat saves with `store()` in Code Mode survive background server updates. Codex transfers them with OpenAI’s unmodified `codex-code-mode-host`. The first update from an older release still loses the values.
- `code-mode-host`, `code-mode-runtime`, and the Code Mode gRPC protocol match the upstream source files again.
- The managed update tests reject packages that contain links or unexpected executables.
- New `ag_` tests cover two consecutive updates, an empty store, and concurrent cells.

## [PR #150](https://github.com/agoodkind/codex/pull/150)

- The live update tests recognize the current side chat label and the current prompt for chat titles.

## [PR #149](https://github.com/agoodkind/codex/pull/149)

- Fork edits in `core`, `app-server`, `codex-mcp`, and `tui` are farther from lines that OpenAI changes. Three upstream functions match OpenAI’s versions again.
- Five terminal interface structs store fork state in one `fork` field.
- When Codex restores an unfinished answer to a question longer than 512 bytes, the shortened question ends with `…`.

## [PR #148](https://github.com/agoodkind/codex/pull/148)

- macOS and Linux releases run ThinLTO in LLD and save each optimized module. The next release optimizes only the modules that changed.
- The `codex-allocator` crate selects the Linux memory allocator. The allocator stays unchanged.

## [PR #147](https://github.com/agoodkind/codex/pull/147)

- `python3 fork/resolve.py start` applies an upstream release in a local worktree and lists the files that need a decision. `finish` writes `Cargo.lock` and the schemas again.
- Import pull requests list generated files separately from other conflicts.
- The hook input schema for model requests is current, and `generated_hook_schemas_match_fixtures` passes.

## [PR #146](https://github.com/agoodkind/codex/pull/146)

- Fork code for CLI restarts, voice, suggestions, and image drops in the main event loop is in `app/startup/fork.rs`. The upstream `app/startup.rs` contains fewer fork edits. Codex behavior stays the same.

## [PR #145](https://github.com/agoodkind/codex/pull/145)

- Fork functions and types for CLI updates, provider usage, startup modes, and transcript restore are in fork modules in `tui`. Nineteen upstream files contain fewer fork edits. Codex behavior stays the same.

## [PR #143](https://github.com/agoodkind/codex/pull/143)

- Fork code for custom providers, configured models, and named API keys is in fork modules in `config`, `model-provider`, and `model-provider-info`. Five upstream files contain fewer fork edits. Codex behavior stays the same.
- The configuration schema uses OpenAI’s descriptions for `model_provider` and `model_providers`.

## [PR #144](https://github.com/agoodkind/codex/pull/144)

- Fork functions and types in `core`, the app server crates, `rmcp-client`, `codex-mcp`, `aws-auth`, and `codex-api` are in fork modules.
- Background questions use OpenAI’s asynchronous question handler, and `request_user_input_async.rs` matches the upstream file. Codex creates the same question message.

## [PR #138](https://github.com/agoodkind/codex/pull/138)

- Run `/fork` or `/fork Release notes` in a saved or temporary side chat to open a new main chat in the same terminal. Codex saves the parent conversation up to the point where the side chat started, followed by the side chat messages.
- Once the new chat opens, Codex closes the original side tab without asking. It stops any running side reply and discards unsent input. Saved side chats remain available under **Side chats**. The original main chat continues working.
- Tests cover both side chat types, messages and images across compaction, automatic closure, independent replies, reopening the fork, and preserving queued input when a fork fails.

## [PR #140](https://github.com/agoodkind/codex/pull/140)

- Codex preserves plugin references when it restores an oversized `/plan` prompt or a second prompt during a pending mode switch.
- Fork checks cover oversized prompts with plugin links. Startup layout tests exclude the live update banner.

## [PR #129](https://github.com/agoodkind/codex/pull/129)

- Drop an image over the main chat or a side chat to attach it there and focus that chat. This works in local macOS and Linux terminals that report the drop position with OSC 72.
- Tests cover both directions in saved and temporary side chats, draft preservation, divider rejection, interrupted transfers, and ordinary paste.

## [PR #142](https://github.com/agoodkind/codex/pull/142)

- Fork code for suggestions, stashed drafts, MCP mentions, CLI restart forms, and server update notices is in fork modules. Four upstream files in `tui` contain fewer fork edits. Codex behavior stays the same.

## [PR #141](https://github.com/agoodkind/codex/pull/141)

- The code that suspends turns, delays recovered turns, and copies completed command results for a background server update is in fork modules. Four upstream files in `core` contain fewer fork edits. Codex behavior stays the same.
- An update copies command results again when the set of open terminals changes or when Codex polls a terminal.
- `AGENTS.md` explains where to put fork code.

## [PR #135](https://github.com/agoodkind/codex/pull/135)

- When an upstream import conflicts, the pull request description lists the files that conflict with the last imported release. Codex status shows the number of files. The description includes a `git cherry-pick` command that reproduces only those conflicts.
- Pull request checks print the number of upstream Rust files and locations that the fork edits. They also list the files that conflict when Git merges the last upstream release in reverse. This job does not block merges.
- Python scripts replace the JavaScript scripts that import releases, monitor integration pull requests, and record Codex status. They use only the Python standard library.

## [PR #133](https://github.com/agoodkind/codex/pull/133)

- Codex 0.180.0 replaces 0.179.0 as the upstream base. Schemas for the app server protocol include the new upstream fields and the fork fields.
- When a question title contains `$` or `@`, a recovered answer draft quotes the title with `> Re:`. The title can no longer attach a skill or plugin when the user sends the draft.
- Command output that a server update has copied stays valid only until a terminal closes. The update then copies the remaining results again.
- After a provider change, prewarmed requests and the first request use the instructions for the selected model.

## [PR #134](https://github.com/agoodkind/codex/pull/134) · [0.179.0+ag.44](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.44) · 2026-12-23

- Shift+Tab during startup toggles the saved mode before Codex sends the first prompt. If the mode is unavailable, Codex keeps the draft.
- Shift+Tab and `/plan` can change the mode during a turn. The new `turn/mode/switch` operation applies the selection to the next model request and later turns. Running tools finish, and Codex skips pending tool calls from the previous mode.
- An agent can call `enter_plan_mode` directly. After the operator selects Default or approves implementation, Codex asks before the agent can return to Plan in that turn.
- Tests cover startup input, resumed conversations, live switches, queued tools, follow-up requests, and both answers to the confirmation prompt.

## [PR #131](https://github.com/agoodkind/codex/pull/131)

- Codex continues working without announcing daemon or CLI restarts in chat. It reports update problems that block the task. The terminal keeps the F6 option to postpone an update.
- Tests check the instructions that Codex sends to the model after an update. They also check that chat history shows cancellations and omits update notices when reopening a chat or loading older messages.

## [PR #137](https://github.com/agoodkind/codex/pull/137)

- The CLI and the daemon load the current configuration with a new release before they select it. If the release rejects a setting, Codex keeps the installed version and shows **Update waiting** with the reason. Automatic checks try again after `config.toml` changes, or after an hour.
- Each open terminal repeats the check in its own folder before it restarts. If the replacement and the previous CLI both fail, Codex tries the replacement once more. If that attempt fails, the terminal prints each reason and the `codex resume` command.
- Codex reads and writes `[model_providers.<id>]` tables, which OpenAI's CLI and the ChatGPT app require. It still accepts the `[[model_providers]]` list from PR #127 and keeps that format in an existing file. The `-c` option accepts both formats.
- Tests cover rejected configurations, crashes, retries after a file change, repeated downloads, the order of restart attempts, and both provider formats.

## [PR #136](https://github.com/agoodkind/codex/pull/136)

- Linux releases cache the finished OpenSSL and libcap libraries for each target. A change to the setup scripts or the pinned cross-compiler compiles both libraries again.

## [PR #132](https://github.com/agoodkind/codex/pull/132)

- Codex accepts generated chat titles with three to five words and up to 36 characters, including hyphens. The first title, bare `/rename`, and automatic reviews use the same output schema.
- The experimental `thread/sample` method accepts an optional `outputSchema` for one response. Prompt suggestions omit it.
- Tests check word counts and separators. A terminal test verifies the first title, a rename with one press of Enter, and the automatic review after five turns.

## [PR #130](https://github.com/agoodkind/codex/pull/130)

- Bare `/rename` and automatic title reviews use recent conversation text and omit tool results. Paginated chats avoid a second read of the full history. The title model setting stays the same.
- A regression test checks message order, recent requests and replies, and both ends of long messages with Unicode text.

## [PR #127](https://github.com/agoodkind/codex/pull/127)

- The Fork tab in `/config` groups questions, suggestions, background models, chat titles, compaction, prompt hooks, provider models, draft shortcuts, and Mac Keychain access.
- Set `tools.experimental_request_user_input.mode` to `wait`, `open`, or `shortcut`. Codex waits by default. Both background modes keep unanswered questions and drafts available after the turn ends and when a chat reopens. Skipping a question tells the model about the decision without starting another turn.
- The new settings use `tui.background`, `tui.suggestions`, `tui.chat_titles`, `tui.prompt_hooks.share_env`, and `compaction.keep_recent_percent`. Codex rejects the old keys.
- Each `[[model_providers]]` entry uses an explicit ID and an optional display name. The model picker groups accounts by provider and supports search across providers. Model entries can override reasoning settings. Set `discover_models = false` to use only local entries.
- Tests cover saving preferences, reopening questions, answering after a turn, skipping without a new turn, validating provider entries, and selecting a model for a specific account.

## [PR #128](https://github.com/agoodkind/codex/pull/128)

- Linux ARM64 releases link with LLD and pass `--no-dynamic-linker`. This option prevents the startup crash that led PR #121 to revert LLD. ThinLTO, compiler optimization settings, and the Cortex-A53 workaround stay the same.

## [PR #126](https://github.com/agoodkind/codex/pull/126)

- Linux x86-64 releases compile on ARM64 runners with a pinned musl cross-compiler. QEMU emulation runs the x86-64 startup check. ThinLTO and compiler optimization settings stay the same.
- Compiler caches are separate for each release target.

## [PR #125](https://github.com/agoodkind/codex/pull/125)

- Set `group` and `account` together on a model provider to group accounts in the Providers tab of `/status`. Each account shows its own usage and limits. Overview and the model picker still show the full provider name.
- Tests check label validation, duplicate labels, narrow terminals, and copying a selected field after accounts change order. They also cover account removal and independent refresh failures.

## [PR #124](https://github.com/agoodkind/codex/pull/124)

- Running `/clear` or `/clear <name>` copies the stash to the new chat. Ctrl+S restores the draft independently in either chat.
- A regression test checks the stash hint, the restored cursor position, and the original draft after an edit in the new chat.

## [PR #123](https://github.com/agoodkind/codex/pull/123)

- Bare `/rename` shows **Generating title…** in the empty composer. It asks for different wording and reports when the model repeats the current title.
- Codex uses the newest turn in a reopened chat even if an older turn still appears unfinished. Tests cover turn selection, repeated titles, and typing or accepting suggestions during title generation.

## [PR #122](https://github.com/agoodkind/codex/pull/122)

- Linux x86-64 and ARM64 release jobs run `codex --version` on the built executable before packaging. If the command fails, the workflow does not publish a release for any target.

## [PR #120](https://github.com/agoodkind/codex/pull/120)

- Codex generates titles with three lowercase words separated by hyphens. It reviews the title after each proposed plan and every fifth completed turn, even when prompt suggestions are off.
- Codex keeps titles that people enter directly and existing titles of unknown origin. Running `/rename` without arguments generates a new title and resumes automatic updates.
- Tests cover title format, plan completion, periodic reviews, and ownership after a restart. A terminal test checks that one press of Enter runs `/rename` and that the fifth completed turn updates the status line.

## [PR #121](https://github.com/agoodkind/codex/pull/121)

- Linux ARM64 releases link with the default GNU linker again. This reverts the LLD setting from PR #118 because `codex` crashed with a segmentation fault at startup when LLD linked it for ARM64.

## [PR #119](https://github.com/agoodkind/codex/pull/119)

- The Providers tab in `/status` shows remaining percentages and reset times for configured accounts that report rolling limits through `usage_url`. The endpoint can return the quota windows from `account/rateLimits/read` or monthly spending in dollars.
- Tests cover account selection, independent refresh failures, missing reset times, invalid windows, and the limits shown after switching or removing a provider.

## [PR #118](https://github.com/agoodkind/codex/pull/118)

- Linux ARM64 releases now link `codex` and its sandbox helper with LLD, as x86-64 releases already do. The release workflow selects LLD through a Cargo environment variable for the ARM64 target. ThinLTO and compiler optimization settings stay the same.

## [PR #117](https://github.com/agoodkind/codex/pull/117)

- **Up**, **Down**, and **Ctrl+R** in the composer show only prompts from the current chat, including prompts sent before the chat resumed or the CLI restarted. In a new chat, **Up** does nothing until the first prompt.
- Tests check that recall and search exclude other chats. They also check that **Up** stops at the oldest prompt and retries after a failed read. Fork CI now runs the `codex-message-history` tests with the `ag_` prefix.

## [PR #116](https://github.com/agoodkind/codex/pull/116)

- New turns and requests use the latest terminal exports for provider login commands, Amazon Bedrock, Vertex AI, Codex Apps, remote message boards, HTTP clients, and Git. Active turns keep their original values.
- Codex reuses model lists when login commands return the same credentials. HTTP and WebSocket clients check proxy and certificate settings before reusing connections.
- Tests check changes and removals, active turns, command overrides, and cache reuse.

## [PR #115](https://github.com/agoodkind/codex/pull/115)

- The model picker now uses provider keys and HTTP headers from the latest local launch. Active turns keep their original values. Codex selects each key’s model cache separately and reports a missing variable when a launch removes the key.
- A provider integration test checks model discovery, request authentication, and cache selection across key changes and removal.

## [PR #114](https://github.com/agoodkind/codex/pull/114)

- Codex discovers custom models even when the catalog omits priority, verbosity support, experimental tools, or model instructions. It preserves the reasoning levels and context window that each provider advertises.
- Fork CI now runs the model provider tests. They check that Codex accepts missing metadata, preserves supplied values, and rejects invalid field types.

## [PR #113](https://github.com/agoodkind/codex/pull/113)

- When a saved provider no longer exists, Codex opens the chat history and asks for a replacement. Press **Esc** to read the chat or **M** to reopen the picker.
- Codex pauses replies, recaps, suggestions, and generated titles until the selection succeeds. Codex remembers the replacement for this chat even if the app closes before the next message.
- Tests cover startup, reconnection, draft recovery, and model selection. An integration test verifies that the next reply uses the chosen credentials and original history after a restart.

## [PR #112](https://github.com/agoodkind/codex/pull/112)

- GitHub Actions runs the jobs that update `status.json` one at a time. Release preparation, release reporting, and upstream imports share the `fork-status` group with `queue: max`.

## [PR #111](https://github.com/agoodkind/codex/pull/111)

- Press **Ctrl+S** to stash one unsent draft per chat. Press it again in an empty composer to restore the draft. Codex keeps both messages if the composer contains another draft.
- Change the shortcut with `tui.keymap.composer.stash`. During history search, **Ctrl+S** still selects the next match by default.
- The empty composer shows **1 message stashed** in gray in place of automatic suggestions.
- Tests cover the stash notice, hidden suggestions, the restore hint, shortcut conflicts, message history, attachments, mentions, cursor position, pasted text, chat switches, and automatic updates.

## [PR #110](https://github.com/agoodkind/codex/pull/110)

- Codex skips automatic suggestions after an interruption, including when a chat reconnects or reopens. Completed and failed turns can still trigger suggestions.
- Run `/suggest` without arguments to insert a fresh draft, even during a reply or with automatic suggestions off. Deleting the draft reveals any previous automatic suggestion. Typing, pasting, or pressing Escape cancels a pending draft.
- Tests cover automatic suggestions after failures, interrupted chats, manual drafts in empty and active chats, and late results and dismissals.

## [PR #109](https://github.com/agoodkind/codex/pull/109)

- macOS ARM64 and both Linux targets share one **Build CLI** step. Each target uses one Cargo command with four jobs to compile dependencies and link `codex`. macOS now reports build time, CPU use, and peak memory for both operations together.

## [PR #108](https://github.com/agoodkind/codex/pull/108)

- Saved and temporary side chats accept `/model` with or without arguments. The selection applies only to that chat. The picker excludes Persistent mode and models that require Daybreak.
- Tests check the picker before and after provider discovery, the next request from each chat, and the model and reasoning effort after reopening a saved side chat.

## [PR #104](https://github.com/agoodkind/codex/pull/104)

- Linux x86-64 and ARM64 release builds use four Cargo jobs for `bwrap` and for CLI compilation. A single CLI build compiles dependencies and links `codex`. GitHub Actions reports elapsed time, CPU use, and peak memory for both operations together.

## [PR #102](https://github.com/agoodkind/codex/pull/102)

- Apple silicon and Linux releases share separate Cargo steps for dependency compilation and final linking. Each target uploads Cargo timing reports.
- GitHub Actions reports elapsed time, CPU use, peak memory including the compiler cache server, and peak memory for a single process during each step.

## [PR #100](https://github.com/agoodkind/codex/pull/100)

- Linux x86-64 and ARM64 releases build `bwrap`, CLI dependencies, and `codex` in separate steps. Cargo uses two jobs for `bwrap` and dependencies, then all available CPUs to optimize and link `codex`.
- Linux builds stop before CLI compilation if `bwrap` lacks a checksum.

## [PR #99](https://github.com/agoodkind/codex/pull/99)

- Keep chat tools available when a daemon update interrupts a turn or transfers an idle conversation. After the CLI restarts, the original terminal can reconnect its main and side chats.
- Show chat mentions in the local picker when the current conversation can read other chats.
- Test that the original side chat can read a new main chat and send one approved message after each update. Verify that the destination identifies the side chat as the sender.

## [PR #98](https://github.com/agoodkind/codex/pull/98)

- The **Session** tab in `/status` labels the ID of a saved or temporary side chat **Side chat ID**. A regression test checks the label and copied ID in both types of side chat and after returning to a main chat.

## Unreleased

- Use Low for prompt suggestions when a third-party model lists it as a supported effort. Tests check saved and temporary chats and verify that the next reply retains the original effort.
- Ask models to answer clarification questions and repeat the unchanged plan in one final message. Keep the answer visible when a provider omits the phase. Tests cover live and reopened transcripts with and without explicit phases.
- Display third-party reasoning summaries that arrive only in the completion event. Integration tests check that repeated events and older items do not duplicate text.
- Start suggestions for attached chats even during typing or when a terminal lacks focus. Tests cover drafts, resumed turns and plan-only replies.
- Click tabs, fields and links in full-screen `/status`. Tests cover field copying, text selection and scrolling.

- Show request and text limits for the active provider in the status line and notices. The **Providers** tab in `/status` groups usage, reset times, and spending by provider. ChatGPT keeps its subscription labels.
- The app server reports limits from response headers through the experimental `thread/providerRateLimits/updated` notification. Pass `providerId` to `account/rateLimits/read` to check a configured provider without changing the chat. A request can select a provider or a thread, but cannot specify both.
- Tests check partial and invalid headers, reset times, background requests, usage credentials, and copying a provider’s limit after a refresh. The fork’s status tests now check that ChatGPT warnings cannot replace the active provider’s spending notice.
- Restore saved goals for new chats even when another model supports Persistent mode. `/goal` manages the objective and `/persistent` controls Persistent mode.
- Test goal creation from presets, queued pastes, and typed commands. Verify that `/goal edit` opens the editor during a running turn on Sol when the model picker also offers Astra.

- Set `compact_keep_percent` to preserve recent conversation history during manual and automatic compaction. Use `/compact --keep 30%` to override the setting once.
- App server clients can pass `keepPercent` to `thread/compact/start`. Tests cover invalid percentages, parallel tool calls, oversized summaries, background compaction, repeated compaction, forks, and resume.

## [PR #94](https://github.com/agoodkind/codex/pull/94)

- Configure supported reasoning levels per provider and model. The picker distinguishes the provider default from explicit `none`. Codex omits private request metadata on standard API key requests and replaces obsolete model instructions when switching providers.
- `/status` separates chat, suggestion, and title usage. The app server reports optional per-model totals and sample usage. Tests cover reasoning selection, missing counts, and cache hit percentages.
- `/model` lists ChatGPT and API key providers together. Changing providers preserves the current chat and its history. Set `models` on a provider to override discovery or `tui.background_provider` to select one provider for suggestions and titles.
- App servers advertise `supportsProviderSwitch`. Thread settings and sampling accept `modelProvider`. A resume can replace a missing provider after an explicit selection. Integration tests check credential isolation, history, and resume. Gateway discovery reports rejected keys and lists the gateway’s models instead of substituting bundled models.
- Both test commands select the same packages. Cargo then uses one feature set and no longer compiles 262 shared crates a second time.

## [PR #95](https://github.com/agoodkind/codex/pull/95) · [0.179.0+ag.9](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.9) · 2026-12-19

- Linux release builds install Zig at the same path in every run. This lets `sccache` reuse C, C++, and assembly results between release runs.
- Tests and releases limit each `sccache` folder to 2 GiB. GitHub deleted a saved cache on `main` after the repository’s caches passed 10 GB.

## [PR #90](https://github.com/agoodkind/codex/pull/90) · [0.179.0+ag.8](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.8) · 2026-12-19

- Only pushes to `main` start release builds. All pull requests run `ag_` Rust tests. Integration pull requests no longer compare results with `main`. CI no longer runs tests for import or release tools.
- A new push to a pull request cancels earlier test runs for that pull request. A separate workflow queues tests for pushes to `main`. Both workflows share one action.
- GitHub shows both test workflows as **Checks** and the test job as **Fork Tests (x86-64)**. Release build jobs show the architecture in parentheses, such as **Build Linux (x86-64)**.
- Queued builds calculate a version once from GitHub’s latest published tag. GitHub Actions publishes a draft after all uploads succeed.
- GitHub Actions creates the notarization ZIP and release archives. Each build calculates a checksum directly from its compressed archive.
- GitHub Actions downloads upstream packages for Mac and Linux builds and verifies `rcodesign` before installation.
- Release scripts no longer check OpenAI’s package layout, voice file checksums, or Apple signatures. They also no longer recheck values that the fork’s own workflow produces: the signed Mac CLI’s signature and architecture, the Linux CLI version, the sandbox helper checksum, and the checksums of downloaded build archives.
- Upstream sync imports GitHub’s latest stable Codex release and skips intermediate versions. Idle runs leave previous failures visible.
- One action finds or opens an integration pull request and monitors it. Octokit also reads failed release jobs and updates Codex status.
- Maintainers can run upstream sync manually from any branch. GitHub handles draft eligibility for automatic merges. Release status reports failures even when GitHub omits job details.
- GitHub enforces merge requirements for upstream imports. Codex reports failures and cancellations from `gh pr checks --required`.

## [PR #91](https://github.com/agoodkind/codex/pull/91) · [0.179.0+ag.7](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.7) · 2026-12-19

- `tui.prompt_suggestion_model` selects the model for next-message suggestions. `tui.thread_title_model` selects the model for automatic titles and `/rename` without arguments. Tests check model selection in saved and temporary chats and failure handling when a model is unavailable.

## [PR #89](https://github.com/agoodkind/codex/pull/89)

- Codex reports the full fork version in CLI flags, terminal displays, shell environments, diagnostics, and server reports. Doctor reads the fork release manifest. Tests compare executable and startup response versions and check ordering across fork revisions.

## [PR #88](https://github.com/agoodkind/codex/pull/88) · [0.179.0+ag.6](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.6) · 2026-12-19

- Fork tests and Linux releases now keep compiler cache statistics during long builds, as macOS releases already do.
- The changelog groups changes by pull request and links release tags to matching merge commits.

## [PR #87](https://github.com/agoodkind/codex/pull/87) · [0.179.0+ag.5](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.5) · 2026-12-19

- `/rename` now generates and saves a title from the current conversation without opening a dialog. `/rename <title>` still saves the supplied title. Tests cover repeated requests, saving the generated title, and resuming queued input.

## [PR #86](https://github.com/agoodkind/codex/pull/86) · [0.179.0+ag.4](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.4) · 2026-12-19

- Queued releases use the sync GitHub App to tag the commit that started each build.

## [PR #85](https://github.com/agoodkind/codex/pull/85)

- Pull requests require **Fork-only Linux x86-64**. Pushes to `main` run the same job for upstream import comparisons.
- GitHub Actions stopped running the full Linux and macOS test suites after merges. This change restored the upstream daemon fixtures and terminal snapshots from before PRs #82 and #83.

## [PR #83](https://github.com/agoodkind/codex/pull/83)

- Terminal snapshot tests used a source build fixture to isolate the display from fork versions and cached update status.

## [PR #84](https://github.com/agoodkind/codex/pull/84)

- Local terminals can select environment variables with `tui.hook_context_env`. The first prompt and later turn starts supply those values to `UserPromptSubmit` hooks. Tests check local selection, queue storage, and isolation between prompts.

## [PR #82](https://github.com/agoodkind/codex/pull/82)

- Daemon installation tests read the version from each packaged executable and checked whether the platform supported automatic updates.

## [PR #80](https://github.com/agoodkind/codex/pull/80) · [0.179.0+ag.3](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.3) · 2026-12-18

- Tests and releases use OpenAI’s V8 source helper to verify the locked crate without fetching Chromium submodules.
- Release builds use OpenAI’s package builder and layout checks. CLI and daemon updates reuse the standalone installer’s file checks.
- GitHub Actions skips compiler cache statistics after a failed step.
- Linux builds use OpenAI’s Cargo action. Archive tests check both architectures and reject a mismatched sandbox helper.
- Linux x86-64 and ARM64 packages support CLI and managed daemon updates. The updater checks the archive checksum for the selected architecture before installation.
- Linux cleanup continues looking for the running executable after a permission error. Restart tests check version failures on both platforms and signature failures on macOS.
- GitHub Actions added full Linux and macOS test suites after merges. Tests, Release, and Upstream group the CI jobs. Fork workflows use major version tags for external actions.

## [PR #81](https://github.com/agoodkind/codex/pull/81) · [0.179.0+ag.2](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.2) · 2026-12-18

- In full-screen mode, opening `/status` lets the terminal handle mouse selection and link clicks on every tab.

## [PR #77](https://github.com/agoodkind/codex/pull/77) · [0.179.0+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.1) · 2026-12-18

- Regression tests check that the integration job recognizes a pass before or after a daemon log record and rejects a missing result.
- The daemon startup test checks that repeated launches respect the configured update interval. On Apple silicon, the test uses a fork release manifest.
- Codex 0.179.0 keeps the Chrome session open when it retries a failed connection to another MCP server. The browser test checks that the same session handles the next call and requests approval.

## [PR #78](https://github.com/agoodkind/codex/pull/78) · [0.178.0+ag.13](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.13) · 2026-12-18

- On macOS, the fork saves separate MCP logins and can renew shared OpenAI logins with permission. The next interactive launch offers Keychain access when a background check needs permission. **Deny** stops further requests. **Configuration > Sessions > Keychain access** allows a retry.
- A failed Keychain save no longer writes plaintext credentials on macOS. File mode skips Keychain even for enterprise MCP servers. Tests cover simultaneous launches, permission choices, renewal, logout and file storage.

## [PR #74](https://github.com/agoodkind/codex/pull/74) · [0.178.0+ag.12](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.12) · 2026-12-17

- The macOS upgrade tests measure the time until the original daemon exits. They check two replacements and a separate upgrade from a release that cannot supply recovery context.

## [PR #73](https://github.com/agoodkind/codex/pull/73)

- Codex explains server updates in saved chat history and reports forced stops in **Updates**. Tests check the message after reconnecting and older records that omit conversation counts.

## [PR #72](https://github.com/agoodkind/codex/pull/72)

- The CLI preserves unconfirmed messages and parked answers during a restart. A voice call ends when the client restarts. Tests cover pending input and completed captions.

## [PR #71](https://github.com/agoodkind/codex/pull/71)

- Codex preserves committed Code Mode values in memory across upgrades and client configuration changes on reconnect. Tests check the next cell ID and the release of an observed child after its parent unloads.
- Managed updates limit the original daemon to five seconds after verification. Tests cover the deadline across updater restarts and exclude chats that already transferred from recovery.

## [PR #70](https://github.com/agoodkind/codex/pull/70)

- Codex stops launching separate workers for commands, network proxies, model responses, compaction and voice calls. The integration tests still check direct transfer of questions and approvals.

## [PR #69](https://github.com/agoodkind/codex/pull/69)

- Codex checks saved tool results when it resumes interrupted work. Tests check which chats qualify for recovery and exclude credentials from command details.

## [PR #68](https://github.com/agoodkind/codex/pull/68) · [0.178.0+ag.11](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.11) · 2026-12-16

- The updater hashes both executables before the server starts its confirmation timer. Tests check file replacement and path changes before confirmation.

## [PR #67](https://github.com/agoodkind/codex/pull/67)

- A worker keeps the first model response on a new WebSocket open across a server update when both servers support `responses/v2`.

## [PR #66](https://github.com/agoodkind/codex/pull/66)

- A worker keeps the live WebRTC connection open while the replacement server verifies the account and provider address.

## [PR #63](https://github.com/agoodkind/codex/pull/63)

- A macOS test exercises two consecutive managed updates while Codex processes live work.

## [PR #62](https://github.com/agoodkind/codex/pull/62)

- Codex can resume HTTP compaction during an update. Terminal commands can return available output and a session ID once the worker confirms launch and input.

## [PR #61](https://github.com/agoodkind/codex/pull/61)

- A worker keeps streaming HTTP responses open across managed server updates.

## [PR #60](https://github.com/agoodkind/codex/pull/60)

- A compatible replacement CLI can reconnect to the running WebRTC audio helper after it verifies the chat and call ID.

## [PR #59](https://github.com/agoodkind/codex/pull/59)

- Managed servers can transfer a local command awaiting its first approval before launch. Tests check the original command and count launches after approval and denial across two daemon exits.
- Managed servers can transfer a pending local permission request. A regression test checks the grant after two daemon exits.
- Compatible managed servers can transfer a single blocking question after the model finishes its response. Tests cover repeated updates, competing answers, disconnects and compatibility with older servers.

## [PR #58](https://github.com/agoodkind/codex/pull/58)

- Terminal workers keep remote commands and fixed local proxies running across server updates.

## [PR #57](https://github.com/agoodkind/codex/pull/57)

- Codex issues a new reconnect ticket when a replacement server takes control of a terminal.

## [PR #65](https://github.com/agoodkind/codex/pull/65) · [0.178.0+ag.10](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.10) · 2026-12-16

- The CLI explains fork and settings failures and logs the server’s response with the request and chat IDs. The update notice shows why the server refused a turn. Tests cover draft recovery, invalid settings, connection failures, unexpected server errors, and secret redaction.

## [PR #56](https://github.com/agoodkind/codex/pull/56) · [0.178.0+ag.9](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.9) · 2026-12-16

- Open terminals check GitHub every minute and share manifest requests with the daemon. The CLI prioritizes published releases over outdated build notices and reports failed refreshes. Tests cover concurrent checks, interrupted requests, conditional responses, retry delays, and version ordering.

## [PR #55](https://github.com/agoodkind/codex/pull/55) · [0.178.0+ag.8](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.8) · 2026-12-16

- The replacement server now preserves the chat’s reasoning effort during a managed update. The daemon handoff tests can run different Codex releases and verify settings after the new server takes over.

## [PR #53](https://github.com/agoodkind/codex/pull/53) · [0.178.0+ag.7](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.7) · 2026-12-16

- On Macs with Apple silicon, the CLI waits five quiet seconds to restart in a focused terminal and skips that wait in the background. F6 postpones either restart for 15 minutes. Tests cover consecutive updates during an active turn, focus changes, drafts, pasted input, the external editor, and transcript search.

## [PR #54](https://github.com/agoodkind/codex/pull/54) · [0.178.0+ag.6](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.6) · 2026-12-16

- Codex starts generating a suggestion as soon as a background chat finishes a reply. Tests check that main chats, forks, and saved or temporary side chats request suggestions before anyone selects them. They also check that each chat displays its own suggestion when requests finish out of order.

## [PR #51](https://github.com/agoodkind/codex/pull/51) · [0.178.0+ag.5](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.5) · 2026-12-16

- Codex replaces the terminal launcher after a successful CLI update. It reopens side chats and reserves temporary chats in memory. Tests cover parent selection, the side draft, and the local daemon’s confirmation.
- During CLI updates, Codex preserves partial answers to tool forms and questions. Tests verify that Codex restores the matching draft without submitting an answer.

## [PR #50](https://github.com/agoodkind/codex/pull/50)

- A private worker keeps each supported local command running across consecutive server updates.

## [PR #49](https://github.com/agoodkind/codex/pull/49)

- Codex accepts side conversations and ordinary forks during a rolling daemon update. Tests cover requests during transfer, rollback, and the first turn in a fork while the parent waits for a reply.

## [PR #47](https://github.com/agoodkind/codex/pull/47) · [0.178.0+ag.4](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.4) · 2026-12-16

- On Apple silicon, terminals that use the managed server can restart the CLI during an active turn. Sessions that use `--no-daemon` install the update on the next launch.

## [PR #46](https://github.com/agoodkind/codex/pull/46)

- Codex refreshes stale release information and shares CLI update checks across terminals.

## [PR #45](https://github.com/agoodkind/codex/pull/45)

- The Updates tab separates session and installed versions and shows both servers during a handoff. Tests cover server selection, rollback, stale release links, and distinct publication times for OpenAI and the fork.

## [PR #44](https://github.com/agoodkind/codex/pull/44) · [0.178.0+ag.3](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.3) · 2026-12-16

- Codex finishes prompt suggestions in the background during draft edits and chat switches. Saved chats restore the result after a restart. Escape dismisses the suggestion for that turn. Tests count requests while the model response is pending and check that Codex preserves drafts and displays each result in the correct chat.

## [PR #43](https://github.com/agoodkind/codex/pull/43) · [0.178.0+ag.2](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.2) · 2026-12-16

- Codex requests a suggestion as soon as a new side chat opens with an empty composer. A fullscreen test checks that the composer shows **Generating suggestion…** while tool servers start.

## [PR #41](https://github.com/agoodkind/codex/pull/41) · [0.178.0+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.178.0%2Bag.1) · 2026-12-16

- Codex 0.178.0 uses the MCP client’s native skill types for discovery and file verification. Tests cover paginated results and altered supporting files.

## [PR #42](https://github.com/agoodkind/codex/pull/42) · [0.177.4+ag.23](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.23) · 2026-12-15

- The importer requests squash merges and tracks the upstream snapshot across releases. Tests cover consecutive imports, workflow preservation, and conflicts that require manual resolution.

## [PR #39](https://github.com/agoodkind/codex/pull/39)

- On Apple silicon, the managed daemon checks for fork releases every five minutes by default. It retries temporary manifest failures and respects GitHub’s retry delay. The daemon version command reports the latest check and next attempt. Tests cover timeouts, rate limits, manual updates during retries, and log growth across 1,000 failures.

## [PR #40](https://github.com/agoodkind/codex/pull/40) · [0.177.4+ag.22](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.22) · 2026-12-15

- The empty composer shows **Generating suggestion…** while Codex prepares a follow-up. Saved chats use `thread/sample` to reuse the conversation’s prompt cache and request low reasoning effort. Tests cover saved side chat replies, cancellation, timeouts, and draft protection.

## [PR #38](https://github.com/agoodkind/codex/pull/38) · [0.177.4+ag.21](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.21) · 2026-12-15

- Cargo links the Apple Silicon `codex` binary with every runner core after it compiles the dependencies two at a time. The release job summary reports the wall time of each phase and the peak memory and CPU use of the `codex` binary build.
- Pull requests that change the release build cross-compile the Apple Silicon CLI without signing or publishing it.

## [PR #36](https://github.com/agoodkind/codex/pull/36) · [0.177.4+ag.20](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.20) · 2026-12-15

- Compatible daemons keep chats accessible after the updater disconnects. A replacement updater can finish the update or return conversations to the original daemon. The daemon version command reports the update phase, ownership, and failures.
- Codex releases obsolete ownership records after promotion, limits pending requests and retries, and combines repeated handoff diagnostics. Tests cover a second rollback, disconnected clients, late replies, and executable replacement.
- Tests cover overlapping approvals, agent recovery, concurrent installers, cancellation, steering, queued messages, reconnecting during an active turn, and reversing a partial update.

## [PR #37](https://github.com/agoodkind/codex/pull/37) · [0.177.4+ag.19](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.19) · 2026-12-15

- Cargo builds Apple Silicon releases without debug line tables to reduce memory use. Fork packages did not include those tables, and optimization settings still match upstream.

## [PR #34](https://github.com/agoodkind/codex/pull/34) · [0.177.4+ag.18](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.18) · 2026-12-15

- Codex keeps chats available when a daemon update fails after the replacement accepts a turn. Tests cover fresh connections, pending approvals, writer conflicts, and unsent drafts with attachments.

## [PR #33](https://github.com/agoodkind/codex/pull/33)

- Compatible managed servers migrate running chats and nested subagents during scheduled and manual updates. Unfinished turns retain their IDs, environment, pending tool results and unread command output.
- Temporary chats transfer in memory without saving a transcript. The terminal accepts edits during migration. It restores unsent drafts and attachments and retries a temporary writer conflict during a confirmed update.

## [PR #30](https://github.com/agoodkind/codex/pull/30) · [0.177.4+ag.17](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.17) · 2026-12-15

- Idle chats accept new messages until the server starts transferring the chat. Codex saves unread subagent results during the update.

## [PR #31](https://github.com/agoodkind/codex/pull/31) · [0.177.4+ag.16](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.16) · 2026-12-15

- GitHub Actions queues fork tests and Apple Silicon releases when another run is active. Each successful release build publishes its own revision. Tests cover consecutive pushes, failed builds, and older reruns.

## [PR #28](https://github.com/agoodkind/codex/pull/28) · [0.177.4+ag.15](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.15) · 2026-12-15

- Codex reports `codex resume <thread-id>` by name to terminals that support OSC 7577, including under `danger-full-access`. Rex can match its built-in rule and run the CLI that the restart shell finds on `PATH`. Tests cover the command, independent panes, conversation switches, executable location checks, and an unknown terminal brand.

## [PR #29](https://github.com/agoodkind/codex/pull/29)

- The new `tools.experimental_request_user_input.blocking_only` setting makes Codex wait for an answer in the standard picker. Tests cover tool selection, question instructions, timeouts, and answers in Plan and Default modes.

## [PR #27](https://github.com/agoodkind/codex/pull/27) · [0.177.4+ag.14](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.14) · 2026-12-14

- On macOS, the fork can use the ChatGPT Chrome extension from a custom CLI or daemon session. It requires OpenAI’s standalone Codex installation. Tests cover registration selection, chat isolation, approval requests, and disconnects.

## [PR #26](https://github.com/agoodkind/codex/pull/26) · [0.177.4+ag.13](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.13) · 2026-12-14

- The CLI releases its update lock when the check finishes, even if a child process still has the file open.
- In the header, **update** opens the release runs during a build and the specific workflow run for a failed or stalled update. Codex hides this message while the server updates the conversation.
- During an update, the replacement server accepts new chats and takes over idle chats while the original server finishes active work.

## [PR #25](https://github.com/agoodkind/codex/pull/25) · [0.177.4+ag.12](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.12) · 2026-12-14

- Cargo can reuse the terminal interface library when only the fork revision changes.

## [PR #24](https://github.com/agoodkind/codex/pull/24) · [0.177.4+ag.11](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.11) · 2026-12-14

- Test and release jobs upload Cargo timing reports and log CPU and memory use. Only builds on `main` save caches.

## [PR #23](https://github.com/agoodkind/codex/pull/23) · [0.177.4+ag.10](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.10) · 2026-12-14

- Codex opens saved chats in a locked view during server updates and retries the connection automatically.

## [PR #22](https://github.com/agoodkind/codex/pull/22) · [0.177.4+ag.9](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.9) · 2026-12-14

- Apple silicon release builds disable the `sccache` idle timeout to preserve compiler statistics during long builds.

## [PR #20](https://github.com/agoodkind/codex/pull/20) · [0.177.4+ag.8](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.8) · 2026-12-14

- Scheduled server updates let active turns finish and pause new turns during the update.

## [PR #21](https://github.com/agoodkind/codex/pull/21) · [0.177.4+ag.7](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.7) · 2026-12-14

- GitHub Actions archives the local `sccache` directory for fork tests and Apple silicon builds.

## [PR #19](https://github.com/agoodkind/codex/pull/19)

- Fork tests and Apple silicon releases use `sccache` to reuse compiler output.

## [PR #18](https://github.com/agoodkind/codex/pull/18) · [0.177.4+ag.6](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.6) · 2026-12-13

- On macOS, the CLI and background server can install updates even when the Mac has not yet cached Apple's notarization ticket.

## [PR #17](https://github.com/agoodkind/codex/pull/17) · [0.177.4+ag.5](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.5) · 2026-12-13

- The `$` picker lists prompts and skills from connected MCP servers. Codex loads the selected instructions on submission and restores the draft if loading fails.
- Fork tests cover MCP discovery, picker selection, history recall, argument handling, and skill file verification.

## [PR #16](https://github.com/agoodkind/codex/pull/16)

- On macOS and Linux, Codex reads login shell exports at startup. Each interactive launch updates shell variables for every session’s next turn, including Remote Control.
- A macOS installer registers a LaunchAgent to start Codex at login.
- Fork tests check local socket access, turn isolation, variable removal, hooks, and MCP authentication and connection reuse.

## [PR #15](https://github.com/agoodkind/codex/pull/15) · [0.177.4+ag.4](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.4) · 2026-12-13

- The **Run** link in the header opens the release workflow during a build.

## [PR #14](https://github.com/agoodkind/codex/pull/14) · [0.177.4+ag.3](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.3) · 2026-12-13

- Automated tests verify that reopened, forked, and side chats display a prompt suggestion before their first local message.
- On `integrate/*` branches, the **Fork tests** job blocks automatic merging if the pull request omits or ignores any `ag_` Rust test that passed on `main`.

## [PR #13](https://github.com/agoodkind/codex/pull/13) · [0.177.4+ag.2](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.2) · 2026-12-13

- Forked conversations and side chats request a prompt suggestion from inherited history before their first local message, while new conversations with an empty history wait for the first reply.
- The composer hides suggestions during tool startup without canceling the request. A new turn cancels the previous request.

## [PR #12](https://github.com/agoodkind/codex/pull/12)

- At startup, Codex shows update progress below the running version and links the version to an active integration pull request when one exists.

## [PR #11](https://github.com/agoodkind/codex/pull/11) · [0.177.4+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.1) · 2026-12-13

- The `[ag]` marker identifies fork changes during upstream imports.

## [PR #10](https://github.com/agoodkind/codex/pull/10)

- The fork imported OpenAI Codex 0.177.4.

## [PR #9](https://github.com/agoodkind/codex/pull/9)

- Upstream sync checks for the next stable OpenAI release while GitHub Actions builds an earlier version.

## [PR #8](https://github.com/agoodkind/codex/pull/8)

- Codex requests a prompt suggestion when a conversation reopens with an empty composer, and temporary side chats use their live conversation history.

## [PR #5](https://github.com/agoodkind/codex/pull/5) · [0.177.3+ag.4](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.4) · 2026-12-12

- GitHub Actions originally canceled an active release build when a newer merge started another build. PR #31 later introduced a queue.

## [PR #7](https://github.com/agoodkind/codex/pull/7)

- On Macs with Apple silicon, managed background servers install verified fork updates automatically and wait until active work finishes before restarting.

## [PR #6](https://github.com/agoodkind/codex/pull/6)

- Opening the **Updates** tab in `/status` compares the background server version against the CLI upstream version and displays release links, integration progress, and the last update check.

## [PR #4](https://github.com/agoodkind/codex/pull/4)

- Fork release packages include the full CLI version in their metadata. The background server checks that version during installation.

## [PR #3](https://github.com/agoodkind/codex/pull/3) · [0.177.3+ag.3](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.3) · 2026-12-12

- Typing hides the active prompt suggestion, and clearing the draft restores that suggestion.
- Tapping a prompt suggestion copies it into the composer for editing. Space also accepts it when a connected Rex mobile client owns the pane. The `tui.prompt_suggestion_key` setting controls the acceptance key.
- Startup headers show update status and link to the active integration pull request.
- Codex removes older fork packages once running processes stop using them.

## [PR #2](https://github.com/agoodkind/codex/pull/2) · [0.177.3+ag.2](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.2) · 2026-12-12

- GitHub Actions runs all fork tests in a single job and caches Cargo dependencies and build outputs.

## [PR #1](https://github.com/agoodkind/codex/pull/1) · [0.177.3+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.1) · 2026-12-12

- Codex displays a prompt suggestion after each successful reply. Pressing Tab copies the suggestion into the composer for editing, and pressing Escape dismisses it.
- Both the startup header and `codex --version` display the fork revision.
- At startup, Codex checks for fork updates and verifies each package before installing it for the next launch.
- Automated workflows import stable OpenAI releases and publish signed, notarized builds for Macs with Apple silicon.
