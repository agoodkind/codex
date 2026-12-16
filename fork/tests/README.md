# Test two managed Codex updates

Use an Apple silicon Mac with Xcode Command Line Tools, Node.js 24.22.1 or later and npm. Prepare three complete Codex fork packages in ascending version order. Each directory must contain the package manifest and executables. To choose the parent directory for the isolated home, set `CODEX_TEST_TMPDIR` to an existing directory with a short path. The macOS control socket path must fit in 103 bytes.

1. Run `npm ci --prefix fork/tests` from the repository root.
2. Set `CODEX_BUILD_A`, `CODEX_BUILD_B` and `CODEX_BUILD_C` to the package directories.

## Test a remote command between turns

Run `node fork/tests/remote-command.mjs` to start the exec-server from package A on a local WebSocket. The model starts an echo command and sends a distinct input before and after each daemon update. Each turn finishes before the next update starts. The test checks the exec-server, command process, terminal ID and output after both updates. Use `--smoke` to check a single exchange on package A.

## Test open requests and terminals

1. Run `docker pull alpine:latest` on a local Docker context.
2. Run `node fork/tests/live-updates.mjs`. Save standard output to capture the JSON event log.

Add `--daemon-only` to exercise both server replacements without selecting a new CLI package. This mode cannot verify a CLI update.

Run `node fork/tests/live-updates.mjs --decisions` to keep a command approval and a permission request open in separate chats alongside the active model response, Docker jobs and unfinished question. After both earlier daemons exit, the test approves the command and checks that it launches once. The permission reply includes an extra write path that Codex must exclude from the grant. Add `--daemon-only` to run the same checks without restarting either terminal.

The test copies the packages into a temporary home. It runs `app-server daemon update --from-cli --yes` and selects each CLI package locally. It skips scheduled release discovery and uses a local HTTP server as the model. The test keeps a model response, two Docker commands and an unfinished question open until both updates finish.

Use `--foreground` to run the focused terminal without the question. Use `--background` to run the unfocused terminal and start the model turn through the app-server socket. Use `--smoke` to check both terminals and finish the operations on package A without starting an update.
