# Codex fork features and tests

This fork adds prompt suggestions and automatic updates to Codex CLI. The [changelog](CHANGELOG.md) groups changes by release.

## Prompt suggestions

Codex suggests a follow-up after a reply or when an idle conversation reopens. Forks and side chats use inherited context before the first local message. A new chat without history waits for the first reply. Starting a tool server can hide a suggestion temporarily.

Tab or a tap copies the suggestion into the composer for editing. Typing hides it. Clearing the draft restores it. Escape dismisses it. Enter submits the draft.

| Setting | Behavior |
| --- | --- |
| `tui.prompt_suggestions` | Suggestions default to `true`. Set this to `false` to disable them. |
| `tui.prompt_suggestion_key` | `auto` accepts Tab and also accepts Space when a connected Rex mobile client owns the pane. Explicit options are `tab`, `space`, and `right`. |

## Updates

The startup header shows the running CLI version and the next update's progress. The **Updates** tab in `/status` compares the background server with the CLI's upstream version. It also shows the latest OpenAI and fork releases, their integration status, and links to the relevant PR and workflow run.

On Macs with Apple silicon, the CLI verifies the fork package before selecting it for the next launch. It removes old packages after processes stop using them. The managed background server updates separately and waits for an idle session before restarting.

## Upstream integration

The [sync workflow](../.github/workflows/fork-sync.yml) imports stable OpenAI release tags in order. It preserves the upstream source tree on the `upstream` branch and opens an integration PR against `main`. The fork retains its own workflows. Comments starting with `[ag]` identify custom sections during conflict resolution.

The [Fork tests job](../.github/workflows/fork-check.yml) runs the fork's Rust tests on Linux for pull requests and pushes to `main`. For `integrate/*` branches, it compares the passing tests with the successful run for the PR's base commit. A missing test or an unavailable base log blocks automatic merging. CI reads the test results directly.

## Rust test index

**[Opening conversations](../codex-rs/tui/src/app/tests/idle_prompt_suggestions.rs)**

- `ag_resume_shows_a_suggestion_after_mcp_startup`
- `ag_fork_shows_a_suggestion_from_inherited_history`
- `ag_saved_side_chat_shows_a_suggestion_before_its_first_turn`
- `ag_temporary_side_chat_shows_a_suggestion_before_its_first_turn`

**[Suggestion generation and isolation](../codex-rs/tui/src/app/prompt_suggestions_tests.rs)**

- `ag_idle_prompt_suggests_once_for_the_latest_turn`
- `ag_prompt_suggestion_fork_preserves_request_prefix_and_stays_hidden`
- `ag_temporary_side_chat_suggests_from_its_model_context`
- `ag_prompt_suggestion_timeout_detaches_the_pending_fork`

**[Live turn eligibility](../codex-rs/tui/src/chatwidget/prompt_suggestions_tests.rs)**

- `ag_prompt_suggestion_only_follows_enabled_successful_live_turns`

**[Composer input](../codex-rs/tui/src/bottom_pane/chat_composer/prompt_suggestions_tests.rs)**

- `ag_tab_accepts_an_editable_draft_and_enter_submits_it`
- `ag_backspace_restores_the_same_suggestion_for_keys_and_taps`
- `ag_escape_and_typing_discard_late_suggestions`

**[Rex mobile detection](../codex-rs/tui/src/prompt_suggestions.rs)**

- `ag_auto_accepts_space_only_for_the_connected_mobile_owner`

**[Suggestion defaults](../codex-rs/config/src/tui_config_tests.rs)**

- `ag_prompt_suggestions_default_to_enabled_and_respect_explicit_settings`

**[Launch overrides](../codex-rs/utils/cli/src/config_override.rs)**

- `ag_prompt_suggestions_accepts_a_launch_override`

**[Startup status and CLI updates](../codex-rs/tui/src/fork_update/tests.rs)**

- `ag_session_header_refreshes_the_status_and_links_the_pull_request`
- `ag_reports_integration_and_blocked_stages_without_downloading`
- `ag_excludes_parallel_installs_and_reports_waiting_before_integration`
- `ag_installs_a_numeric_revision_once_and_preserves_previous_packages`
- `ag_rejects_tampering_unsafe_paths_and_unsigned_helpers_before_selection`
- `ag_prunes_only_idle_older_fork_packages_after_selection`

**[Updates tab](../codex-rs/tui/src/status/updates.rs)**

- `ag_updates_compares_upstream_versions_and_links_release_and_integration_fields`

**[Background server release selection](../codex-rs/app-server-daemon/src/update_loop/fork.rs)**

- `ag_selects_fork_revisions_numerically_and_checks_the_tag`

**[Idle restart confirmation](../codex-rs/app-server-daemon/src/client.rs)**

- `ag_idle_restart_requires_server_and_updater_agreement`

**[New turns during a restart](../codex-rs/app-server/src/turn_admission_tests.rs)**

- `ag_update_reserves_idle_server_until_restart_or_cancellation`

**[Embedded executable version (Apple silicon only)](../codex-rs/tui/src/version.rs)**

- `ag_updater_reads_the_cli_version_from_the_executable`
