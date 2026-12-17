# Codex fork features and tests

This fork adds MCP prompts and skills to the Codex CLI picker, suggests prompts, updates the CLI automatically, and integrates upstream releases. See [CHANGELOG.md](CHANGELOG.md) for release history.

## MCP prompts and skills

Typing `$` lists prompts and skills from connected MCP servers alongside local skills. Each MCP entry includes the server name and an `[MCP Prompt]` or `[MCP Skill]` label. Enter inserts the selection into the draft. For example, selecting Tack’s orientation prompt inserts `$tack:tack_getting_started`.

Submitting the message loads the instructions from the selected server. Prompts accept arguments in the order the server specifies. Quotes group words into a single argument. If a required argument is missing or the server cannot load the instructions, Codex displays the error and restores the draft.

Codex discovers prompts with `prompts/list`. For servers that advertise the [MCP Skills extension](https://modelcontextprotocol.io/extensions/skills/overview), Codex lists skills with `skills/list` and retrieves the selected skill with `skills/get`. Codex checks skill metadata and verifies files against the server’s manifest when the server supplies one.

## ChatGPT for Chrome on macOS

The fork uses OpenAI’s standalone Codex installation to run ChatGPT’s local `node_repl` tools when `BROWSER_USE_AVAILABLE_BACKENDS` includes `chrome`. These tools share browser state, including the Chrome connection and the tabs that Codex controls. The fork still runs the conversation and handles permission requests.

On the first tool call, the fork verifies OpenAI’s signature on the standalone CLI under `CODEX_HOME` and starts a private [Codex app server](https://learn.chatgpt.com/docs/app-server). The experimental `process/spawn` API starts the ChatGPT tool outside the shell command sandbox. Only ChatGPT’s bundled executable qualifies. Each chat uses its own tool process and retains its original session and turn identifiers.

The fork closes the tool host when the conversation releases its connection. If the host disconnects during a call, Codex reports the failure without repeating the action.

## Blocking questions

With these settings, Codex opens the question picker immediately in Plan and Default modes. Select an option or enter a custom answer to resume the turn. Esc interrupts the turn. The picker does not submit an answer after a timeout.

```toml
[tools.experimental_request_user_input]
enabled = true
blocking_only = true

[features]
default_mode_request_user_input = true
```

The `blocking_only` setting defaults to `false`. Enabling it removes both asynchronous questions and freeform asynchronous messages from the available tools. Agents can still post progress updates in commentary. Shift+Left still edits queued messages.

## Prompt suggestions

When a reply finishes successfully, Codex immediately requests a follow-up suggestion if the chat accepts input, the composer is empty, and the chat does not have a queued follow-up. Main chats, forks, and saved or temporary side chats can generate suggestions at the same time, even when another chat or window has focus.

Typing, pasting, or switching chats during generation hides the suggestion. Returning to an empty composer shows the original request’s progress or its result. Codex never replaces a draft with a suggestion.

Codex stores the latest suggestion or dismissal for each saved conversation under `CODEX_HOME`. When a conversation reopens with an empty composer, Codex requests a suggestion only if it lacks a result for that turn. Temporary chats keep suggestions in memory.

When a new side chat opens with an empty composer, Codex immediately requests a suggestion from the parent conversation’s history. Forked conversations also use inherited history before their first local message. A new conversation with an empty history waits until the first reply finishes.

The empty composer shows **Generating suggestion…** during generation, even while tool servers start. A new turn cancels the previous turn’s pending request. A timeout or failure restores the usual placeholder.

For a saved conversation with a latest turn ID, Codex uses `thread/sample` to request a suggestion with the conversation’s model and history. Codex requests low reasoning effort for the suggestion when the provider and model support the change. The server preserves tool definitions for prompt cache reuse and prevents tool execution. Temporary side chats and conversations that inherit history without a turn ID use an isolated read-only fork.

Composer controls determine how a user accepts, hides, or dismisses a prompt suggestion.

Prompt suggestion controls:

| Input | Result |
| --- | --- |
| Tab or tap | Copies the prompt suggestion into the composer for editing. |
| Space | Copies the prompt suggestion into the composer when `tui.prompt_suggestion_key` is `space`, or when it is `auto` and a connected Rex mobile client owns the pane. |
| Typing or pasting | Hides progress and suggestion text until the draft is empty, including after editing an accepted suggestion. |
| Escape | Cancels a pending request or dismisses a completed suggestion for the rest of the turn. |
| Enter | Submits the edited draft. |

Two configuration settings control prompt suggestion behavior.

Prompt suggestion settings:

| Setting | Default | Description |
| --- | --- | --- |
| `tui.prompt_suggestions` | `true` | Enables or disables prompt suggestions. |
| `tui.prompt_suggestion_key` | `auto` | Sets the acceptance key to `auto`, `tab`, `space`, or `right`. |

## OSC 7577 resume records

Codex uses the [Program Resume Protocol (OSC 7577)](https://www.superlogical.com/rex/docs/build/program-resume) to report `codex resume <thread-id>` for saved local conversations. A direct local terminal signals support with `OSC7577_TOKEN`. Each pane reports its own full thread ID even when several panes share a background server. Switching conversations clears the previous record, and quitting Codex clears the current record.

Under `danger-full-access`, Codex requires the client and server to agree on full access. Codex skips the report if the running executable is inside the project or any workspace root.

[Rex’s built-in resume rule](https://www.superlogical.com/rex/docs/customize/resume-rules) matches the program name `codex`. On restart, the shell resolves `codex` through `PATH`. If the shell selects a different installation, that installation opens the saved thread.

## Shared environment

On macOS and Linux, Codex starts each managed background server with exports from its user’s login shell. If policy disables login shells, Codex uses its startup environment. On macOS, [install-login-agent.sh](install-login-agent.sh) registers a login job that starts Codex with its saved Remote Control setting.

Each new interactive launch captures terminal exports before Codex reads its private environment file or modifies `PATH`. Codex replaces shared variables in memory only after verifying a local socket connection under one user account. Older servers trigger an update warning. Reconnecting a client does not restore earlier values.

Every conversation on that server uses updated variables on its next turn, including conversations in Remote Control. For example, if a terminal removes an export before launching Codex, new turns omit that variable. Active turns finish with their original values. Each conversation retains its own working directory.

Explicit `shell_environment_policy.set` values override terminal exports for shell commands. Hooks and Model Context Protocol (MCP) servers apply their own access rules. Codex refreshes local MCP connections when variables they use change.

## Updates

At startup, Codex displays the running CLI version and update progress in the header. The header, `codex --version`, and the updater use the fork revision from the executable. During a build, **update** links to the release runs for pushes to `main`. If GitHub reports a failure or a delay of six hours, **update** links to the specific workflow run when Codex knows its ID. A linked version opens the integration pull request. Codex hides the build message while the conversation changes servers.

The **Updates** tab in `/status` shows the CLI’s upstream base. **This session** shows the server handling this conversation and the running CLI. **Installed** shows the packages that the daemon and CLI select for launch. During a server handoff it lists both versions as **current** and **taking over**. **Latest releases** links to each release and shows when OpenAI and the fork published it in local time. **Integration** links to the pull request and workflow run when available.

On Macs with Apple silicon, open terminals that use the managed server check GitHub every minute. Terminals and the daemon share a file lock and the last attempt time for each source. Startup, opening **Updates**, and changes to local versions respect the same one-minute limit. Manual update commands can check sooner. All processes honor GitHub’s `Retry-After` response.

The release manifest determines which version Codex can install. The header and **Updates** ignore build notices for versions that GitHub already published. If a local version exceeds the published version, Codex hides the older release link. A failed check shows the reason and retains the last successful check time. Codex reuses unchanged responses when GitHub confirms their `ETag` and looks up publication times when the release changes.

Codex can install a published revision while GitHub builds the next one. It verifies each package before selecting it and removes older packages after processes stop using them. Set `check_for_update_on_startup = false` to disable automatic CLI checks.

When the managed local daemon has an update, focused terminals show **Update ready · Restarting in 5s · F6 to postpone**. Typing or pasting resets the countdown. Terminals that do not report focus use the same countdown. With `--no-daemon`, the new CLI starts on the next launch.

When a terminal loses focus, the CLI skips the countdown for this update and later updates until focus returns. If focus returns before the restart, the countdown starts again. **F6** postpones the restart for 15 minutes even if the terminal loses focus. **Esc** still interrupts a running turn.

The daemon continues the active turn while the replacement CLI reopens the parent and side chats. The terminal restores drafts, cursor positions, pasted images, queued messages, pending approvals, and partial answers. It reserves temporary chats on the local daemon and copies their visible history in memory. The CLI restores form edits only when the daemon reopens the matching request. Codex waits for outstanding submissions. The CLI waits for an external editor or paste to finish. It restores the side chat chooser and the active transcript’s reading position and Find query when it can match the entries after replay.

A private process keeps the WebRTC helper and audio devices open during a CLI restart. Both CLI versions must support voice restoration. The daemon’s timeline must identify the same open call. The replacement restores microphone mute, speaker suppression and unfinished captions in the original chat. The CLI waits during call setup, shutdown and pending speech requests. If the call lacks a private media process or a matching timeline, the CLI waits for the call to end.

After the replacement confirms startup, the terminal launcher loads the same executable as the new client. Each update replaces both executables without adding another launcher.

If the replacement fails to reopen the chat, Codex tries the previous CLI and skips the failed package during automatic checks. Run `codex update` to retry the release.

Switching the managed background server from OpenAI releases to the fork requires a manual update.

After the manual switch, the background server checks for fork releases every five minutes by default. The updater respects an explicit `updater.updateIntervalMinutes` value and skips scheduled checks when `updater.autoUpdateEnabled` is false.

After a temporary manifest failure, the daemon waits at least one minute before its next automatic request. Repeated failures increase the delay to two minutes and then five minutes, subject to the configured interval. A successful check resets the delay.

After the first release check, `codex app-server daemon version` reports the latest result in `updateCheck`. It includes the last successful check, next scheduled check, elapsed time, and consecutive failure count. When a request fails, it identifies the operation, error category, timeout, and HTTP status when available. Timestamps use milliseconds since the Unix epoch. The updater restores the next check time after a restart. A failed manual check cannot postpone an earlier retry unless GitHub requests a longer wait. Codex limits repeated error logs and records recovery once.

The updater checks the contents of both executables before requesting a handoff. Before confirming the replacement, it checks both running processes again and verifies that neither file nor its resolved path changed.

Scheduled updates, `codex app-server daemon update`, and `codex app-server daemon update --from-cli` use live migration between compatible managed fork releases. Codex verifies an identical CLI package without restarting the daemon. Only one installer can change the selected release at a time.

When Codex recovers a saved turn after an interruption, it asks the model to check which operations finished before it tries again. If repeating an uncertain action could cause harm or duplicate an external action, the model must ask first. An unanswered request does not grant permission.

When a server has open chats, Codex starts its replacement alongside it. The new server immediately accepts new chats and queued follow-ups for saved chats. Each chat can transfer independently. The current server still accepts answers, approvals and steering messages.

When both servers support `responses/v2`, a private worker can keep an HTTP stream or the first response on a new model WebSocket open during an update. The new server replays the response prefix to rebuild the parser and skips text the terminal already displayed. A WebSocket transfer keeps the same connection and sends the original model request once.

Codex waits for a safe pause after a tool starts or an output item finishes. It also waits for prewarmed and reused WebSockets, ChatGPT cookie routing, private connector results and requests with routing policies the worker cannot reproduce.

During a turn, compatible servers can resume a foreground V2 compaction request after the HTTP response starts. The replacement checks the model, account and conversation prefix before applying the summary. Other compaction modes still wait for completion.

When the model finishes its response and only one blocking `request_user_input` call remains, compatible servers can transfer the unanswered question. The terminal keeps the draft. The new server accepts one answer for the original request ID. Older servers wait for the answer before transferring the chat.

Compatible servers can also transfer one pending local `request_permissions` call. The new server checks the original workspace, permission profile and review settings before accepting the reply. It limits the grant to the requested permissions.

For a local `exec_command` that requests `require_escalated` in the original working directory, compatible servers can transfer the first approval request before launch. The replacement checks the command, shell environment and execution policy again before running it. The terminal keeps the same approval request ID. Login shells, interactive terminals, shell snapshots, tool hooks, prior grants, managed proxies, additional permissions and sandbox retries still require the original server.

When the CLI starts a V3 voice conversation in a saved chat, a separate worker keeps the provider WebSocket open. The current server authenticates each connection and confirms each transcript event after it updates the chat. A replacement server registers network permission and restores unfinished captions before it takes control.

Both servers must support voice transfer. The chat must have an available timeline, the same account and provider endpoint, and a single agent in its tree. The server waits during negotiation, active turns, pending voice requests and hangup. Calls without a compatible worker or network policy delay the update until the call ends.

The terminal keeps the microphone and speaker open while it reconnects to the managed daemon. It checks the original chat and call ID before it restores voice controls, including for a background chat. An unexpected disconnect, a failed reconnect or a different call ID stops local audio.

During a managed handoff, the server that owns the parent chat accepts `/side` and `/fork` while the parent is working. If the parent changes servers during the request, Codex buffers the request until the new server takes over. Saved and temporary side chats can receive their initial context and start their own turns before the parent finishes.

When the replacement server resumes a chat, it restores the model, reasoning effort, and collaboration mode that the original server last accepted.

Codex pauses the parent and its subagents between model requests. A finished subagent can report a result after its parent stops. Codex saves those results before it closes the original writers. The new server checks the workspace, model and permissions, then resumes unfinished turns with their original IDs and shell environments.

For local commands on a managed server, a separate worker owns the terminal. During an update, the replacement reconnects to that worker with the same Codex session ID. A running command keeps its operating system process ID. The new server can read unread output, send input, and stop the command. Only one server can acknowledge output at a time. The worker replaces the reconnect ticket when the new owner activates the terminal. If the replacement disconnects before activation, the previous owner can still reconnect.

When an update requests a pause, `exec_command` and `write_stdin` can return the output collected so far and the running terminal’s session ID before the requested wait expires. Codex first finishes registering the command and waits for the worker to acknowledge any input. The process continues running, and the next poll can read later output. Commands without a transferable worker keep their normal wait.

For a default remote environment with a direct WebSocket connection, a worker starts the command and maintains its connection to the executor. Both servers check the executor address and routing policy before transferring control. The worker retains unread output until the new server confirms receipt.

For native macOS commands with a fixed network policy, the terminal worker starts a dedicated proxy before Codex prepares the sandbox. The worker keeps the listener and open connections across daemon updates. It stops the command if the proxy denies a request.

Both servers must support terminal transfer. Codex waits for commands that depend on the daemon for network approvals, credential masking, TLS interception, or environment-specific network policy. Older commands, custom executor authentication and other pending approvals can also delay the handoff. Codex waits for these operations without repeating them.

Temporary chats and their subagents transfer their model context through a private local socket. The terminal retains their transcript and queued messages in memory. Codex does not create a saved conversation for them.

During migration the editor remains available. **Enter** starts a turn in an idle chat or steers the current turn. If the turn ends before Codex accepts the steer, Codex restores the draft and attachments. **Tab** queues a follow-up. The terminal reconnects automatically after the last chat transfers. Reconnection does not submit a draft. Run `/status` to see which server runs the current chat.

If the updater disconnects, compatible servers continue serving each chat from its current owner. The next updater checks both processes and resumes the update. If Codex must cancel the update, the original server accepts each chat back before the replacement exits. With an older replacement server, Codex keeps forwarding requests until the replacement finishes its work and exits.

If the server rejects a fork, a side conversation, or a settings change, Codex displays the reason and the server’s error details. When the server reports `serverUpdating`, Codex explains when to retry. For a refused turn, the **Updating Codex** notice shows the details until the update ends. The CLI shows the version of the server handling the chat when it knows that version. Otherwise, it labels the connection version separately. The diagnostic log includes the request ID, chat ID, and available update state.

The terminal displays **Updating Codex** during a transfer. After two minutes of unsuccessful retries, **Reconnecting to Codex** displays the chat ID. Codex keeps retrying automatically. Press **Ctrl+R** to retry immediately. A separate process that owns the chat outside an update still triggers the read-only notice. Press **Esc** for the command center, **Ctrl+T** for the transcript, or **Q** or **Ctrl+C** to exit that view.

During a managed update, `codex app-server daemon version` includes a `handoff` object. It reports both versions, process IDs, elapsed time, update phase, and the first and latest failures. When both servers support recovery, `ownership` reports the conversation counts and pending transfers. The update ID matches the records in the daemon logs. The `ownership.waiting` entries show the chat ID, current activity, and any terminal IDs still waiting for transfer.

During a transfer, the daemon buffers up to 128 requests and 16 MiB across all chats. When a client disconnects, the daemon keeps submitted question answers and releases other pending requests. Each connection tracks up to 128 outstanding handoff receipts within 256 KiB. Codex rejects excess requests before forwarding them. If a reply times out, Codex reports the uncertain outcome and does not repeat the operation.

Codex stops an ownership check after four unsuccessful attempts. The updater increases the delay between failed recovery attempts and counts repeated failures in the journal. It reuses an executable digest within one update attempt only while the file and process identities still match.

Both updaters check each executable and library against its signing requirement. If macOS rejects the requirement, the updater asks `codesign` to check for Apple's notarization ticket online. After a successful lookup, macOS must still verify the original signing requirement before the updater can select the release.

## Upstream integration

The [sync workflow](../.github/workflows/fork-sync.yml) imports stable OpenAI release tags in order, updates the `upstream` branch with the unmodified source tree, and opens an integration pull request (`integrate/*`) against `main`. Comments starting with `[ag]` mark fork-specific code sections to assist with conflict resolution.

GitHub squashes each integration into one commit on `main`. The importer records the upstream snapshot ID in [upstream.txt](upstream.txt) in the integration tree. It compares the next release against that exact snapshot. This preserves changes that the fork made after an earlier import.

When Git reports a conflict, the importer leaves the candidate open for manual resolution. The resolved branch must preserve the fork workflows and record the new snapshot ID. The sync job requests automatic squash merging only after GitHub confirms that the branch can merge.

The [Fork tests workflow](../.github/workflows/fork-check.yml) runs the release tests and all `ag_` Rust unit tests on Linux. Each pull request has its own test queue. Pushes to `main` share a separate test queue.

On `integrate/*` branches, the **Fork tests** job compares the passing Rust test list against the successful Linux run for the pull request base commit on `main`. A missing test or an unavailable base run fails the check and blocks automatic merging.

The [Apple Silicon release workflow](../.github/workflows/fork-release.yml) queues pushes to `main` independently of the tests. GitHub Actions runs one build at a time in the order each run starts waiting. Each successful build publishes the next fork revision for its upstream version and tags the commit that triggered the build.

When a pull request changes the release build, the workflow cross-compiles the CLI without signing or publishing it. Each pull request has its own build queue, and the build is not a required check.

Cargo builds each release with the upstream optimization settings and skips debug line tables to reduce memory use. Fork packages do not include those tables. Cargo compiles the dependencies two at a time, then links the `codex` binary with every runner core. The job summary lists the wall time of each phase and the peak memory and CPU use of the `codex` binary build.

The [release tests](release/release_test.rb) verify revision numbers and tag targets across consecutive pushes. They also check failure reports and verify that an older rerun cannot replace a newer release or its status.

## Rust test index

Each row maps a fork behavior to the `ag_` Rust unit tests that verify it.

Fork Rust tests:

| Behavior | Tests |
| --- | --- |
| [Question tool selection](../codex-rs/core/src/tools/spec_plan_tests.rs) | `ag_blocking_questions_only_register_the_direct_picker` |
| [Question timeout](../codex-rs/tui/src/bottom_pane/request_user_input/mod.rs) | `ag_blocking_picker_waits_past_the_answer_timeout`, `ag_restart_restores_only_the_pending_answer_without_submitting` |
| [Asynchronous answers](../codex-rs/tui/src/bottom_pane/questions_tests.rs) | `ag_cli_restart_keeps_the_open_async_answer` |
| [Tool form drafts](../codex-rs/tui/src/bottom_pane/mcp_server_elicitation.rs) | `ag_cli_restart_restores_the_matching_mcp_form` |
| [Request diagnostics](../codex-rs/tui/src/app/tests/request_failure_tests.rs) | `ag_request_failure_shows_and_logs_side_chat_owner_and_server_details`, `ag_request_failure_reports_settings_cause_without_guessing_from_update_state` |
| [Chrome tool host](../codex-rs/codex-mcp/src/connection_manager/browser_host_tests.rs) | `ag_only_chatgpt_local_chrome_registration_uses_host`, `ag_browser_host_reuses_chat_and_routes_approvals`, `ag_browser_host_streams_bytes_and_reports_disconnects` |
| [MCP discovery and file verification](../codex-rs/codex-mcp/src/resource_client/commands/tests.rs) | `ag_prompt_pages_preserve_parameters_and_assistant_messages`, `ag_mcp_skill_rejects_modified_supporting_files` |
| [MCP request identity](../codex-rs/app-server-protocol/src/protocol/common.rs) | `ag_mcp_command_requests_keep_thread_and_skill_identity` |
| [MCP picker and history](../codex-rs/tui/src/bottom_pane/chat_composer/mcp_picker.rs) | `ag_mcp_mentions_preserve_server_and_history`, `ag_mcp_entries_only_appear_in_the_dollar_picker`, `ag_mcp_refresh_keeps_the_selected_server` |
| [MCP invocation](../codex-rs/tui/src/chatwidget/tests/mcp_commands.rs) | `ag_mcp_prompt_arguments_and_bound_skill_select_the_correct_target`, `ag_mcp_missing_argument_restores_the_draft` |
| [MCP prompt submission](../codex-rs/tui/src/app/tests/mcp_commands.rs) | `ag_mcp_picker_submits_prompt_instructions` |
| [Opening, switching, and background replies](../codex-rs/tui/src/app/tests/idle_prompt_suggestions.rs) | `ag_resume_shows_a_suggestion_after_mcp_startup`, `ag_fork_shows_a_suggestion_from_inherited_history`, `ag_saved_side_chat_shows_a_suggestion_before_its_first_turn`, `ag_temporary_side_chat_shows_a_suggestion_before_its_first_turn`, `ag_reuse_suggestions_across_side_chats_until_the_next_turn`, `ag_fresh_side_chat_shows_progress_during_mcp_startup`, `ag_background_main_and_saved_side_request_suggestions_before_selection`, `ag_background_fork_and_temporary_side_request_suggestions_before_selection` |
| [Suggestion generation and isolation](../codex-rs/tui/src/app/prompt_suggestions_tests.rs) | `ag_idle_prompt_suggests_once_for_the_latest_turn`, `ag_prompt_suggestion_fork_preserves_request_prefix_and_stays_hidden`, `ag_temporary_side_chat_suggests_from_its_model_context`, `ag_prompt_suggestion_timeout_detaches_the_pending_fork`, `ag_saved_side_chat_samples_after_a_reply`, `ag_prompt_sample_cancels_only_the_pending_request` |
| [Live turn eligibility](../codex-rs/tui/src/chatwidget/prompt_suggestions_tests.rs) | `ag_prompt_suggestion_only_follows_enabled_successful_live_turns` |
| [Composer input](../codex-rs/tui/src/bottom_pane/chat_composer/prompt_suggestions_tests.rs) | `ag_tab_accepts_an_editable_draft_and_enter_submits_it`, `ag_backspace_restores_the_same_suggestion_for_keys_and_taps`, `ag_escape_and_typing_discard_late_suggestions`, `ag_progress_never_becomes_a_draft`, `ag_pending_suggestion_finishes_behind_typed_and_pasted_text` |
| [Rex mobile detection](../codex-rs/tui/src/prompt_suggestions.rs) | `ag_auto_accepts_space_only_for_the_connected_mobile_owner` |
| [OSC 7577 resume records](../codex-rs/tui/src/app/terminal_resume_tests.rs) | `ag_osc_7577_reports_saved_threads_per_full_access_pane`, `ag_full_access_excludes_project_and_workspace_installations` |
| [Suggestion defaults](../codex-rs/config/src/tui_config_tests.rs) | `ag_prompt_suggestions_default_to_enabled_and_respect_explicit_settings` |
| [Launch overrides](../codex-rs/utils/cli/src/config_override.rs) | `ag_prompt_suggestions_accepts_a_launch_override`, `ag_blocking_questions_accept_a_launch_override` |
| [Release checks and rollback](../codex-rs/tui/src/fork_update/monitor_tests.rs) | `ag_clients_share_one_minute_even_after_a_failure`, `ag_restart_uses_attempt_time_instead_of_server_version`, `ag_failed_check_does_not_republish_the_previous_build`, `ag_client_discovers_another_installer_without_another_check`, `ag_cli_rollback_preserves_a_newer_selection_and_skips_the_failed_release`, `ag_restart_rejects_downgrades_unmanaged_packages_and_failed_verification` |
| [Terminal countdown](../codex-rs/tui/src/app/cli_update.rs) | `ag_background_restart_preserves_focus_and_input_twice`, `ag_background_restart_respects_focus_return_and_postponement`, `ag_restart_waits_for_quiet_and_f6_postpones_without_consuming_escape`, `ag_cli_restart_keeps_drafts_with_their_daemon`, `ag_restart_prepares_a_parked_blank_chat_before_disconnecting`, `ag_restart_reopens_temporary_side_chat_through_its_parent`, `ag_restart_preserves_completed_captions_after_voice_closes`, `ag_live_voice_completes_both_replayed_partials_once` |
| [Voice ownership](../codex-rs/tui/src/app/voice_owner.rs) | `ag_live_voice_rejects_the_previous_call_after_replacement` |
| [WebRTC controls](../codex-rs/realtime-webrtc/src/session_tests.rs) | `ag_live_voice_two_transfers_and_failed_candidate` |
| [Input during restart](../codex-rs/tui/src/tui/event_stream.rs) | `ag_background_restart_defers_for_pending_paste_and_focus` |
| [Find during restart](../codex-rs/tui/src/transcript_view/search_tests.rs) | `ag_background_restart_restores_find_after_history_changes` |
| [Replacement startup](../codex-rs/tui/src/cli_restart/launcher.rs) | `ag_background_restart_retries_failed_start_only_on_socket_change` |
| [Voice connection to the provider](../codex-rs/core/src/realtime_conversation/worker.rs) | `ag_live_voice_replays_only_unacknowledged_output` |
| [Drafts and queues](../codex-rs/tui/src/chatwidget/cli_restart.rs) | `ag_cli_restart_preserves_draft_and_recreates_pasted_images`, `ag_cli_restart_keeps_command_order_and_unconfirmed_receipts`, `ag_cli_restart_restores_a_parked_threads_draft_and_queue`, `ag_cli_restart_defers_in_flight_work_and_oversized_pastes` |
| [Pending approvals](../codex-rs/tui/src/bottom_pane/mod.rs) | `ag_cli_restart_allows_replayed_approval_choices` |
| [New chat persistence](../codex-rs/app-server/src/request_processors/thread_listener_shutdown_tests.rs) | `ag_cli_restart_saves_a_chat_before_its_first_prompt` |
| [Client restart confirmation](../codex-rs/app-server-transport/src/transport/unix_socket_tests.rs) | `ag_cli_restart_requires_confirmation_for_the_selected_chat` |
| [Startup status and CLI updates](../codex-rs/tui/src/fork_update/tests.rs) | `ag_published_forks_override_older_build_reports`, `ag_session_header_refreshes_the_status_and_links_the_pull_request`, `ag_reports_integration_and_blocked_stages_without_downloading`, `ag_excludes_parallel_installs_and_reports_waiting_before_integration`, `ag_installs_a_numeric_revision_once_and_preserves_previous_packages`, `ag_rejects_tampering_unsafe_paths_and_unsigned_helpers_before_selection`, `ag_prunes_only_idle_older_fork_packages_after_selection`, `ag_releases_the_update_lock_with_an_inherited_file_open`, `ag_fork_publication_tracks_the_exact_tag_independently_of_openai`, `ag_running_cli_installs_the_published_revision_during_the_next_build` |
| [Updates tab](../codex-rs/tui/src/status/updates.rs) | `ag_updates_compares_upstream_versions_and_links_release_and_integration_fields`, `ag_updates_distinguishes_running_and_installed_versions` |
| [Login shell](../codex-rs/app-server-daemon/src/login_environment.rs) | `ag_login_environment_ignores_banners_and_preserves_exports`, `ag_login_environment_rejects_partial_output_without_logging_values` |
| [Local socket](../codex-rs/app-server-transport/src/daemon_environment.rs) | `ag_only_managed_sockets_accept_terminal_exports`, `ag_unverified_socket_cannot_receive_terminal_exports`, `ag_legacy_daemon_receives_only_the_capability_request`, `ag_handoff_mirrors_launches_only_until_the_guard_drops`, `ag_resume_keeps_the_turn_environment_until_adoption`, `ag_handoff_rejects_an_unverified_successor`, `ag_live_snapshot_is_private_and_single_use` |
| [Turn isolation](../codex-rs/protocol/src/launch_environment.rs) | `ag_new_launch_replaces_exports_only_for_future_turns` |
| [Local commands](../codex-rs/core/src/unified_exec/process_manager_tests.rs) | `ag_live_launch_keeps_poll_deadline_without_a_worker`, `ag_local_executor_uses_complete_turn_exports`, `ag_live_update_collects_completed_output_once` |
| [Terminal ownership](../codex-rs/core/src/unified_exec/host/tests.rs) | `ag_live_launch_yields_pending_output_after_one_write`, `ag_terminal_transfer_defers_receipts_until_commit`, `ag_live_owner_changes_twice`, `ag_live_remote_command_keeps_output_until_receipt` |
| [Managed proxy connections](../codex-rs/core/src/unified_exec/host/proxy.rs) | `ag_live_proxy_preserves_one_connection_and_denies_after_two_changes`, `ag_live_proxy_keeps_dynamic_decisions_with_the_daemon` |
| [Mid-turn compaction](../codex-rs/core/src/session/async_compaction_tests.rs) | `ag_live_compaction_installs_the_original_http_response_once`, `ag_live_compaction_only_the_current_owner_settles_usage` |
| [HTTP response workers](../codex-rs/core/src/unified_exec/host/response.rs) | `ag_live_response_survives_two_server_exits` |
| [WebSocket response replay](../codex-rs/core/src/session/turn_tests.rs) | `ag_live_websocket_replays_deltas_after_two_handoffs` |
| [Hooks](../codex-rs/hooks/src/engine/mod_tests.rs) | `ag_hook_uses_its_turn_environment` |
| [MCP refresh](../codex-rs/codex-mcp/src/runtime.rs) | `ag_refresh_mcp_only_for_effective_launch_changes` |
| [MCP connections](../codex-rs/codex-mcp/src/server_tests.rs) | `ag_mcp_cache_follows_credential_changes_and_ignores_unrelated_exports` |
| [MCP authentication](../codex-rs/codex-mcp/src/rmcp_client_credential_policy_tests.rs) | `ag_local_mcp_uses_the_turn_bearer_token` |
| [MCP processes and headers](../codex-rs/rmcp-client/src/utils.rs) | `ag_local_mcp_uses_snapshot_for_stdio_and_headers` |
| [Notarization](../codex-rs/app-server-daemon/src/fork_release.rs) | `ag_verifies_uncached_notarization_once`, `ag_rejects_failed_notarization_and_invalid_signatures`, `ag_release_verification_preserves_failure_kinds` |
| [Shared GitHub requests](../codex-rs/app-server-daemon/src/fork_release/shared/tests.rs) | `ag_terminals_and_daemon_share_one_manifest_per_minute`, `ag_failed_checks_share_retry_after_and_recover`, `ag_interrupted_check_releases_lock_but_preserves_attempt` |
| [Release requests](../codex-rs/app-server-daemon/src/fork_release/request_failure.rs) | `ag_release_check_classifies_transport_errors`, `ag_release_check_honors_retry_after`, `ag_release_check_rejects_invalid_retry_after` |
| [Release checks](../codex-rs/app-server-daemon/src/update_loop/check_tests.rs) | `ag_fork_schedule_respects_custom_intervals_and_disabled_updates`, `ag_manifest_timeout_backs_off_and_recovers_once`, `ag_only_transient_manifest_failures_schedule_early_checks`, `ag_release_rate_limit_survives_restart`, `ag_thousand_failed_checks_bound_state_and_log_volume`, `ag_release_retry_survives_restart_and_manual_failure` |
| [Background server release selection and rollback](../codex-rs/app-server-daemon/src/update_loop/fork.rs) | `ag_selects_fork_revisions_numerically_and_checks_the_tag`, `ag_reverts_daemon_selection_if_marker_publication_fails`, `ag_restores_previous_daemon_and_threads_after_failed_update`, `ag_manual_updates_use_handoff_without_enabling_scheduled_updates`, `ag_daemon_updates_exclude_a_second_installer_until_release` |
| [Interrupted daemon updates](../codex-rs/app-server-daemon/src/update_loop/rolling.rs) | `ag_failed_promotion_keeps_the_successor_available_after_retries`, `ag_partial_handoff_retries_before_reversing_without_restart_loops`, `ag_handoff_rechecks_a_replaced_executable_before_reusing_its_digest`, `ag_handoff_rejects_a_retargeted_previous_path_before_confirmation` |
| [Updater scheduling](../codex-rs/app-server-daemon/src/update_loop_tests.rs) | `ag_recovery_backs_off_after_repeated_failures`, `ag_manual_update_can_run_during_manifest_backoff` |
| [Update diagnostics](../codex-rs/app-server-daemon/src/update_loop/handoff_journal.rs) | `ag_handoff_diagnostics_preserve_first_failure_and_recovery`, `ag_restart_rejects_corrupt_handoff_instead_of_starting_an_update` |
| [CLI installation confirmation](../codex-rs/cli/src/daemon_install_tests.rs) | `ag_cli_update_distinguishes_handoff_from_package_verification` |
| [Restart confirmation](../codex-rs/app-server-daemon/src/client.rs) | `ag_idle_restart_requires_server_and_updater_agreement`, `ag_update_requires_confirmation_after_active_turns_finish`, `ag_prepares_idle_restart_and_leaves_busy_server_running`, `ag_handoff_requires_release_and_confirmation_before_promotion`, `ag_reverse_handoff_requires_explicit_release` |
| [Scheduled updates](../codex-rs/app-server/src/daemon_update_tests.rs) | `ag_update_waits_for_turns_and_replies_before_restart`, `ag_update_cancellation_restores_admission_and_clears_the_notice`, `ag_rollback_accepts_input_until_the_private_daemon_is_idle` |
| [Client notifications](../codex-rs/tui/src/app/tests/backend_event_tests.rs) | `ag_update_notice_tracks_daemon_events`, `ag_thread_update_locks_only_the_affected_chat_and_preserves_its_draft`, `ag_update_keeps_read_only_exit_keys_available`, `ag_handoff_keeps_the_live_editor_and_ignores_the_source_close`, `ag_handoff_shows_the_update_notice_only_for_the_affected_writer` |
| [Resume during an update](../codex-rs/tui/src/app/tests/disconnect_tests.rs) | `ag_resume_during_update_replays_history_and_restores_the_draft`, `ag_only_resume_update_refusals_extend_reconnect`, `ag_handoff_retries_the_previous_writer_and_preserves_an_unsent_image`, `ag_resume_retries_server_updating_without_a_prior_notice`, `ag_daemon_update_does_not_hide_an_independent_writer`, `ag_handoff_timeout_keeps_retrying_and_preserves_the_draft`, `ag_live_voice_reconnect_keeps_the_original_handle_twice` |
| [Drafts and approvals during updates](../codex-rs/tui/src/chatwidget/rendering_tests.rs) | `ag_update_notice_preserves_draft_attachments_and_queued_prompts`, `ag_update_notice_allows_approval_for_running_turn` |
| [New turns during a restart](../codex-rs/app-server/src/turn_admission_tests.rs) | `ag_update_reserves_idle_server_until_restart_or_cancellation` |
| [Private server startup](../codex-rs/app-server-daemon/src/backend/pid_tests.rs) | `ag_successor_listens_on_a_private_socket_with_saved_remote_control_settings` |
| [Conversation routing](../codex-rs/app-server/src/handoff/tests.rs) | `ag_handoff_buffers_only_the_chat_changing_servers`, `ag_handoff_accepts_idle_input_before_release`, `ag_rollback_keeps_the_private_writer_until_exit`, `ag_rollback_checks_ownership_after_losing_a_receipt`, `ag_cold_resume_reports_a_managed_transfer_without_replaying_the_request`, `ag_reverse_handoff_commits_only_the_acknowledged_tree`, `ag_pending_requests_share_capacity_and_release_it_on_disconnect`, `ag_unconfirmed_ownership_stops_without_replaying_the_turn`, `ag_handoff_keeps_fork_and_side_context_on_one_writer`, `ag_handoff_keeps_one_question_answer_after_disconnect` |
| [Independent chat transfers](../codex-rs/app-server/src/handoff/successor.rs) | `ag_live_transfer_reconciles_slow_writers_independently`, `ag_delayed_transfer_cannot_reclaim_a_released_writer` |
| [Forwarded approvals and writer conflicts](../codex-rs/app-server/src/handoff/bridge.rs) | `ag_successor_hides_resume_and_routes_approval_replies_to_the_correct_server`, `ag_writer_conflicts_require_evidence_for_the_specific_chat`, `ag_handoff_limits_outstanding_receipts_and_reuses_capacity`, `ag_bridge_expires_receipts_without_replaying_or_forwarding_late_results` |
| [Interrupted operations](../codex-rs/app-server/src/request_processors/daemon_continuation.rs) | `ag_recovery_distinguishes_pending_and_recorded_operations` |
| [Recovery evidence](../codex-rs/app-server/src/request_processors/daemon_evidence.rs) | `ag_command_evidence_limits_output_and_excludes_credentials` |
| [Recovery candidates](../codex-rs/app-server-transport/src/daemon_recovery.rs) | `ag_cutover_keeps_only_untransferred_threads` |
| [Turn recovery](../codex-rs/app-server/src/handoff/transfer.rs) | `ag_update_recovers_only_the_latest_unfinished_turn`, `ag_handoff_restores_workspace_write_and_named_permissions` |
| [Active tools and agents](../codex-rs/core/src/agent/control/runtime_tests.rs) | `ag_update_declines_incomplete_history_without_closing_admission`, `ag_update_refuses_live_children_and_fences_new_starts`, `ag_idle_update_waits_for_the_result_receipt` |
| [Pending agent messages](../codex-rs/core/src/session/input_queue.rs) | `ag_idle_update_keeps_mixed_mail_for_the_next_turn` |
| [Server notifications](../codex-rs/app-server/src/outgoing_message.rs) | `ag_managed_server_announces_thread_owner_and_suppresses_retirement_close` |
| [Queued follow-ups and steering](../codex-rs/tui/src/app/tests/turn_submission.rs) | `ag_handoff_transfers_tab_once_and_restores_a_late_steer`, `ag_turn_start_update_refusal_locks_the_right_editor_and_restores_the_draft`, `ag_handoff_idle_enter_starts_once` |
| [Temporary follow-ups](../codex-rs/tui/src/chatwidget/tests/composer_submission.rs) | `ag_live_temporary_follow_up_waits_in_the_terminal` |
| [Steering with attachments](../codex-rs/tui/src/chatwidget/image_submission.rs) | `ag_handoff_preserves_a_late_image_steer`, `ag_handoff_preserves_image_steer_after_server_replacement` |
| [Conversation server version](../codex-rs/tui/src/chatwidget/tests/status_command_tests.rs) | `ag_status_shows_the_server_running_this_conversation` |
| [Embedded executable version (Apple silicon only)](../codex-rs/tui/src/version.rs) | `ag_updater_reads_the_cli_version_from_the_executable` |

The [CLI integration tests](../codex-rs/cli/tests/daemon_startup.rs) `terminal_resume_reports_codex_by_name_and_clears_on_quit` and `terminal_resume_reports_full_access_without_a_known_terminal_brand` verify the authenticated command and its removal on quit.

The [model instruction test](../codex-rs/core/tests/suite/base_instructions.rs) `ag_blocking_questions_replace_only_model_guidance` checks that Codex replaces asynchronous question instructions and preserves unrelated guidance.

The [app server integration test](../codex-rs/app-server/tests/suite/v2/request_user_input.rs) `ag_blocking_questions_wait_in_both_modes` checks that both modes request a blocking answer and resolve the request before completing the turn.

[Run the package tests](tests/README.md) on an Apple silicon Mac to check two consecutive daemon exits, remote commands, side chats, an unfinished answer and an open model response.

The [daemon handoff tests](../codex-rs/app-server/tests/suite/v2/daemon_handoff.rs) disconnect the updater during a running turn. Two fresh clients resume that turn through the public socket. The tests verify promotion, rollback, and rollback after a previous promotion. Each case checks the original turn IDs, a follow-up, and the exact number of model requests. In `ag_fork_works_during_a_running_parent_handoff`, the server creates an ordinary fork, a saved side chat, or a temporary side chat while the parent waits for a model response. Each case checks that the fork inherits the conversation, uses the side context once, and completes its own turn before the parent receives its reply. In `ag_blocking_question_survives_two_daemon_exits`, the client reconnects after each promotion and answers the original question once. In `ag_permission_approval_survives_two_daemon_exits`, the third server excludes an unrequested write path from the grant. In `ag_command_review_survives_two_daemon_exits`, the third server launches the command once on approval and skips it on denial.

The fork cases also reconnect a client during the transfer, change the parent’s model, reasoning effort, and collaboration mode, and verify the settings after the new server takes over. On Apple silicon, `CODEX_TEST_HANDOFF_SOURCE_CLI` and `CODEX_TEST_HANDOFF_SUCCESSOR_CLI` each accept an absolute path to a release’s `codex` executable. For each variable that the test runner omits, the test uses the workspace build of `codex-app-server`.

`ag_live_voice_survives_two_daemon_exits` checks that one local WebSocket peer receives speech commands and sends transcript updates across two daemon replacements. The test checks that the timeline records the complete caption once and that an explicit stop closes the connection. The local peer simulates the provider. The test does not open audio devices.

The [WebRTC session tests](../codex-rs/realtime-webrtc/tests/session_actor.rs) use a separate helper that simulates audio. `ag_live_voice_keeps_the_same_helper_and_controls` checks the helper process ID and the order of mute and speaker changes across two transfers. `ag_live_voice_aborts_worker_startup` checks that cancellation stops the helper during startup.

The [voice negotiation test](../codex-rs/core/tests/suite/realtime_conversation.rs) `ag_live_voice_waits_for_existing_call_negotiation` starts a call after the updater’s first idle check. The local peer withholds its WebSocket handshake. The test checks that the server postpones the update, completes the original connection and closes it on request.

The [Core integration tests](../codex-rs/core/tests/suite/abort_tasks.rs) cover turn recovery and unread subagent results.

- `ag_update_waits_for_question_and_recovers_its_result_once` checks that a legacy server waits for the answer before transferring the turn.
- `ag_live_decision_after_two_updates` checks that the third server continues the original tool call with one answer.
- `ag_idle_update_preserves_late_child_error` checks that the next turn reads the error once and that a failed write prevents transfer.
- `ag_idle_update_saves_grandchild_result` checks that Codex saves the result whether the parent remains in memory or Codex has already unloaded it.
- `ag_live_update_retries_the_same_tree` checks the original turn IDs, nested agents, unread reports and retries in saved and temporary chats.
- `ag_live_update_resumes_original_environment` checks cancellation, retry and restoration of the turn’s shell environment.
- `ag_live_update_restores_legacy_child` checks that a legacy subagent resumes under its original parent.
