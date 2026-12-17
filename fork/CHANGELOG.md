# Codex fork changelog

Each fork version combines the upstream OpenAI release number with a `+ag.` fork revision, such as `0.177.4+ag.1`. Release dates use UTC.

## Unreleased

- Codex checks saved tool results when it resumes interrupted work. Tests check which chats qualify for recovery and exclude credentials from command details.

- The updater hashes both executables before the server starts its confirmation timer. Tests check file replacement and path changes before confirmation.

- Managed servers can transfer a local command awaiting its first approval before launch. Tests check the original command and count launches after approval and denial across two daemon exits.
- The macOS package tests check command identity, stream continuity, unfinished answers and side chats across two manual updates.
- Managed servers can resume a foreground HTTP summary during a turn. Tests verify that only one owner records usage and installs the original summary.

- Managed servers can transfer a pending local permission request. A regression test checks the grant after two daemon exits.

- Compatible managed servers can transfer a single blocking question after the model finishes its response. Tests cover repeated updates, competing answers, disconnects and compatibility with older servers.
- A managed server can resume an open HTTP response during an update. The worker test checks two reconnects and a final response on the original stream.
- Managed servers that support `responses/v2` can resume the first response on a new model WebSocket. A local WebSocket test checks a single request and the displayed text across two changes of owner.

- During an update, a running terminal can report its current output before the poll deadline. Tests verify that Codex waits for input acknowledgment, preserves later output, and keeps the original deadline for commands without a transferable worker.

- Managed servers can reconnect to a default WebSocket executor through a terminal worker. A regression test checks the final output and exit status across two changes of owner.
- On macOS, terminal workers keep proxy connections open for native commands with a fixed network policy. Tests check bidirectional traffic on one connection across two changes of owner, denial after the second change, and exclusion of interactive approvals.

- Terminal workers reject earlier reconnect tickets after each successful transfer. Tests cover two replacements and rollback before activation.

- Compatible managed servers reconnect to running local commands during an update. The same terminal accepts input after the transfer. Tests cover unread output, receipt order, and exit status across two changes of owner.
- Codex accepts side conversations and ordinary forks during a rolling daemon update. Tests cover requests during transfer, rollback, and the first turn in a fork while the parent waits for a reply.
- The replacement server now preserves the chat’s reasoning effort during a managed update. The daemon handoff tests can run different Codex releases and verify settings after the new server takes over.
- Codex replaces the terminal launcher after a successful CLI update. It reopens side chats and reserves temporary chats in memory. Tests cover parent selection, the side draft, and the local daemon’s confirmation.
- During CLI updates, Codex preserves partial answers to tool forms and questions. Tests verify that Codex restores the matching draft without submitting an answer.
- Compatible CLI updates reconnect to the original WebRTC helper. Compatible daemon updates preserve the provider WebSocket for an idle saved chat with a client-managed V3 call. Tests cover a simulated audio helper, one local WebSocket across two daemon exits, stale credentials, caption recovery, a failed CLI replacement and an update during negotiation. The terminal keeps the original audio controls through two daemon reconnects and stops local audio if the call changes.
- The CLI explains fork and settings failures and logs the server’s response with the request and chat IDs. The update notice shows why the server refused a turn. Tests cover draft recovery, invalid settings, connection failures, unexpected server errors, and secret redaction.

- On Macs with Apple silicon, the CLI waits five quiet seconds to restart in a focused terminal and skips that wait in the background. F6 postpones either restart for 15 minutes. Tests cover consecutive updates during an active turn, focus changes, drafts, pasted input, the external editor, and transcript search.

- Open terminals check GitHub every minute and share manifest requests with the daemon. The CLI prioritizes published releases over outdated build notices and reports failed refreshes. Tests cover concurrent checks, interrupted requests, conditional responses, retry delays, and version ordering.

- The Updates tab separates session and installed versions and shows both servers during a handoff. Tests cover server selection, rollback, stale release links, and distinct publication times for OpenAI and the fork.

- Codex starts generating a suggestion as soon as a background chat finishes a reply. Tests check that main chats, forks, and saved or temporary side chats request suggestions before anyone selects them. They also check that each chat displays its own suggestion when requests finish out of order.
- Codex finishes prompt suggestions in the background during draft edits and chat switches. Saved chats restore the result after a restart. Escape dismisses the suggestion for that turn. Tests count requests while the model response is pending and check that Codex preserves drafts and displays each result in the correct chat.

- Codex 0.178.0 uses the MCP client’s native skill types for discovery and file verification. Tests cover paginated results and altered supporting files.

- On Apple silicon, the managed daemon checks for fork releases every five minutes by default. It retries temporary manifest failures and respects GitHub’s retry delay. The daemon version command reports the latest check and next attempt. Tests cover timeouts, rate limits, manual updates during retries, and log growth across 1,000 failures.
- The empty composer shows **Generating suggestion…** while Codex prepares a follow-up. Saved chats use `thread/sample` to reuse the conversation’s prompt cache and request low reasoning effort. Tests cover saved side chat replies, cancellation, timeouts, and draft protection.

- Codex keeps chats available when a daemon update fails after the replacement accepts a turn. Tests cover fresh connections, pending approvals, writer conflicts, and unsent drafts with attachments.

- Cargo builds Apple Silicon releases without debug line tables to reduce memory use. Fork packages did not include those tables, and optimization settings still match upstream.
- Cargo links the Apple Silicon `codex` binary with every runner core after it compiles the dependencies two at a time. The release job summary reports the wall time of each phase and the peak memory and CPU use of the `codex` binary build.
- Pull requests that change the release build cross-compile the Apple Silicon CLI without signing or publishing it.
- GitHub Actions queues fork tests and Apple Silicon releases when another run is active. Each successful release build publishes its own revision. Tests cover consecutive pushes, failed builds, and older reruns.
- Codex reports `codex resume <thread-id>` by name to terminals that support OSC 7577, including under `danger-full-access`. Rex can match its built-in rule and run the CLI that the restart shell finds on `PATH`. Tests cover the command, independent panes, conversation switches, executable location checks, and an unknown terminal brand.
- The new `tools.experimental_request_user_input.blocking_only` setting makes Codex wait for an answer in the standard picker. Tests cover tool selection, question instructions, timeouts, and answers in Plan and Default modes.
- Compatible managed servers migrate running chats and nested subagents during scheduled and manual updates. Unfinished turns retain their IDs, environment, pending tool results and unread command output.
- On macOS, the fork can use the ChatGPT Chrome extension from a custom CLI or daemon session. It requires OpenAI’s standalone Codex installation. Tests cover registration selection, chat isolation, approval requests, and disconnects.
- Cargo can reuse the terminal interface library when only the fork revision changes.
- The CLI releases its update lock when the check finishes, even if a child process still has the file open.
- Temporary chats transfer in memory without saving a transcript. The terminal accepts edits during migration. It restores unsent drafts and attachments and retries a temporary writer conflict during a confirmed update.
- Compatible daemons keep chats accessible after the updater disconnects. A replacement updater can finish the update or return conversations to the original daemon. The daemon version command reports the update phase, ownership, and failures.
- Codex releases obsolete ownership records after promotion, limits pending requests and retries, and combines repeated handoff diagnostics. Tests cover a second rollback, disconnected clients, late replies, and executable replacement.
- Tests cover overlapping approvals, agent recovery, concurrent installers, cancellation, steering, queued messages, reconnecting during an active turn, and reversing a partial update.
- The `$` picker lists prompts and skills from connected MCP servers. Codex loads the selected instructions on submission and restores the draft if loading fails.
- Fork tests cover MCP discovery, picker selection, history recall, argument handling, and skill file verification.
- On macOS, the CLI and background server can install updates even when the Mac has not yet cached Apple's notarization ticket.
- On macOS and Linux, Codex reads login shell exports at startup. Each interactive launch updates shell variables for every session’s next turn, including Remote Control.
- A macOS installer registers a LaunchAgent to start Codex at login.
- Fork tests check local socket access, turn isolation, variable removal, hooks, and MCP authentication and connection reuse.
- In the header, **update** opens the release runs during a build and the specific workflow run for a failed or stalled update. Codex hides this message while the server updates the conversation.
- At startup, Codex shows update progress below the running version and links the version to an active integration pull request when one exists.
- Codex requests a suggestion as soon as a new side chat opens with an empty composer. A fullscreen test checks that the composer shows **Generating suggestion…** while tool servers start.
- Forked conversations and side chats request a prompt suggestion from inherited history before their first local message, while new conversations with an empty history wait for the first reply.
- Automated tests verify that reopened, forked, and side chats display a prompt suggestion before their first local message.
- On `integrate/*` branches, the **Fork tests** job blocks automatic merging if the pull request omits or ignores any `ag_` Rust test that passed on `main`.
- The importer requests squash merges and tracks the upstream snapshot across releases. Tests cover consecutive imports, workflow preservation, and conflicts that require manual resolution.

## [0.177.4+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.1) · December 13, 2026

- Codex requests a prompt suggestion when a conversation reopens with an empty composer, and temporary side chats use their live conversation history.
- Upstream sync checks for the next stable OpenAI release while GitHub Actions builds an earlier version.

## [0.177.3+ag.4](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.4) · December 12, 2026

- Opening the **Updates** tab in `/status` compares the background server version against the CLI upstream version and displays release links, integration progress, and the last update check.
- Fork release packages include the full CLI version in their metadata so the background server accepts fork builds during installation.
- On Macs with Apple silicon, managed background servers install verified fork updates automatically and wait until active work finishes before restarting.
- GitHub Actions cancels an in-progress release build when a newer merge starts another build.

## [0.177.3+ag.3](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.3) · December 12, 2026

- Typing hides the active prompt suggestion, and clearing the draft restores that suggestion.
- Tapping a prompt suggestion copies it into the composer for editing, Space also accepts it when a connected Rex mobile client owns the pane, and `tui.prompt_suggestion_key` configures the acceptance key.
- Startup headers show update status and link to the active integration pull request.
- Codex removes older fork packages once running processes stop using them.

## [0.177.3+ag.2](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.2) · December 12, 2026

- GitHub Actions runs all fork tests in a single job and caches Cargo dependencies and build outputs.

## [0.177.3+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.1) · December 12, 2026

- Codex displays a prompt suggestion after each successful reply. Pressing Tab copies the suggestion into the composer for editing, and pressing Escape dismisses it.
- Both the startup header and `codex --version` display the fork revision.
- At startup, Codex checks for fork updates and verifies each package before installing it for the next launch.
- Automated workflows import stable OpenAI releases and publish signed, notarized builds for Macs with Apple silicon.
