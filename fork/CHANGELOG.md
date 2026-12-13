# Codex fork changelog

The version before `+ag.` identifies the OpenAI release. The number after it identifies the fork revision. Dates use UTC.

## Unreleased

- Startup shows update progress below the running version. The version in the update message links to the integration PR when one exists.
- Starting a tool server no longer cancels a pending prompt suggestion when a conversation reopens.
- Forks and side chats can suggest a prompt from inherited context before the first local message. A new conversation without history waits for its first reply.
- [PR #14](https://github.com/agoodkind/codex/pull/14) checks for visible suggestions when chats open and blocks upstream integrations that skip passing Rust fork tests.

## [0.177.4+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.177.4%2Bag.1) · December 13, 2026

- Codex requests a follow-up when a conversation reopens with an idle composer. Temporary side chats use their live conversation history.
- Sync checks for the next stable OpenAI release even while GitHub builds an earlier version.

## [0.177.3+ag.4](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.4) · December 12, 2026

- The **Updates** tab in `/status` compares the background server with the CLI’s upstream version. It also shows release links, integration progress, and the last update check.
- The package now reports the full CLI version, fixing an error that prevented the background server from installing fork builds.
- On Macs with Apple silicon, the managed background server can install fork updates automatically and waits until it is idle to restart.
- GitHub cancels an older release build when a newer merge starts another build.

## [0.177.3+ag.3](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.3) · December 12, 2026

- Typing hides a suggestion. Clearing the draft restores the same suggestion.
- Tapping a suggestion accepts it for editing. Space also accepts it when a Rex mobile client owns the pane. The `tui.prompt_suggestion_key` setting selects the acceptance key.
- The startup title shows the update status and links to the pull request.
- The updater removes older packages once processes stop using them.

## [0.177.3+ag.2](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.2) · December 12, 2026

- GitHub Actions runs the fork tests in one job and caches Cargo dependencies and build outputs.

## [0.177.3+ag.1](https://github.com/agoodkind/codex/releases/tag/v0.177.3%2Bag.1) · December 12, 2026

- The CLI suggests a follow-up after a successful reply. Tab accepts it as an editable draft. Escape dismisses it.
- The startup title and `codex --version` show the fork revision.
- The CLI checks for updates at startup and verifies each fork package before installing it for the next launch.
- The fork automatically imports stable OpenAI releases and publishes signed, notarized builds for Macs with Apple silicon.
