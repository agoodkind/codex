# Test managed Codex updates

Use an Apple silicon Mac with Xcode Command Line Tools, Node.js 24.22.1 or later, and npm. Unpack each package from a fork release archive. The tests reject the copies in `~/.codex/packages/app-server-daemon` because they contain an extra `codex` link, and the CLI does not restart into a package with links.

1. Run `npm ci --prefix fork/tests` from the repository root.
2. Set `CODEX_BUILD_A`, `CODEX_BUILD_B`, and `CODEX_BUILD_C` to three complete package directories in ascending version order.
3. To choose the parent directory for the isolated home, set `CODEX_TEST_TMPDIR` to an existing directory with a short path. The macOS control socket path must fit in 103 bytes.

Each test runs a local model fixture. It starts the managed daemon from package A and runs `app-server daemon update --from-cli --yes` from each replacement package. The test measures the time from replacement readiness to the original process exit. It fails if the original server takes more than five seconds to exit.

## Check the executable path

From the Rust workspace, run `cargo test -p codex-app-server-daemon --lib -- --ignored ag_signed_packages_keep_the_running_daemon_path --nocapture`. The test uses the three packages in a temporary home. It checks the version that each daemon reports, the executable path that macOS reports, and whether the CLI and daemon use the same file. This test does not grant or check Full Disk Access.

## Test open requests and terminals

1. Run `docker pull alpine:latest` on a local Docker context.
2. To save the terminal recordings, set `CODEX_TEST_CAPTURE_DIR` to an absolute path outside the checkout.
3. Run `node fork/tests/live-updates.mjs --decisions`. Save standard output to capture the JSON event log.

Before each update, the model writes a unique value to a shell and a Docker container. The test leaves the response open until the original server exits. It checks that the replacement starts a new turn in the original chat, reads the shell output, and finishes without repeating either command or input.

A separate chat saves a structured Code Mode value on package A. The test reads that value from the same chat before the first update and after each replacement.

The focused terminal opens side chats and restores its draft after each restart. The unfocused terminal keeps an unfinished answer across both updates. The `--decisions` option also keeps a command approval and a permission request open. The test approves the command once and checks that the permission grant excludes an extra write path.

- Use `--foreground` or `--background` to run one terminal.
- Add `--daemon-only` to keep the original CLI running.
- Use `--smoke` to run the commands and finish the operations on package A without an update.
- Use `--legacy --daemon-only --foreground` with packages A and B to test a source that cannot provide recovery context. This test verifies interruption and checks for duplicate operations. It does not require automatic continuation.

## Test messaging from a side chat

Run `node fork/tests/live-updates.mjs --messaging`. The first update interrupts a side chat during a model response. The second update runs while that chat is idle. Omit `CODEX_BUILD_C` to test only the first update. Add `--daemon-only` to keep the original CLI or `--smoke` to check messaging on package A without an update.

Before the first update and after each daemon or CLI restart, the test selects a new conversation with the `@` picker. The original side chat reads the conversation and asks for approval to send a message. The test approves the request and checks that the destination received exactly one message from the side chat.

## Test a remote command between turns

Run `node fork/tests/remote-command.mjs` to start the exec-server from package A on a local WebSocket. Before each update the model starts a new command and sends one input. The test checks that the command exits, the exec-server keeps running, and the replacement does not repeat the input. Use `--smoke` to check a single exchange on package A.
