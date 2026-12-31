# Test managed Codex updates

Use an Apple silicon Mac with Xcode Command Line Tools, Node.js 24.22.1 or later, and npm. Unpack each package from a fork release archive. The tests reject the copies in `~/.codex/packages/app-server-daemon` because they contain an extra `codex` link, and the CLI does not restart into a package with links.

1. Run `npm ci --prefix fork/tests` from the repository root.
2. Set `CODEX_BUILD_A`, `CODEX_BUILD_B`, and `CODEX_BUILD_C` to three complete package directories in ascending version order.
3. To choose the parent directory for the isolated home, set `CODEX_TEST_TMPDIR` to an existing directory with a short path. The macOS control socket path must fit in 103 bytes.

Each test runs a local model fixture. The release tests start the managed daemon from package A and run `app-server daemon update --from-cli --yes` from each replacement package. They measure the time from replacement readiness to the original process exit. They fail if the original server takes more than five seconds to exit.

## Test recovery after three snapshot timeouts

The [recovery test](update-recovery.mjs) opens seven chats and eight subagents. Two chats wait for command output while a third stores a Code Mode value. The timeout test suspends only the Code Mode host in the isolated test home. It checks that all three snapshots time out and that the host exits.

1. Set `CODEX_BUILD_A` to the unpacked `0.180.0+ag.23` package and `CODEX_BUILD_B` to `0.180.0+ag.24`. This test does not use package C or Docker.
2. Run `node fork/tests/update-recovery.mjs --releases` to verify that both chats resume when the host responds.
3. Run `node fork/tests/update-recovery.mjs --releases --baseline --snapshot-timeouts 3` to reproduce the original failure. Expect `ORIGINAL FAILURE REPRODUCED` with three timeouts and zero continuations.
4. Run `cargo build -p codex-app-server --bin codex-app-server` from the Rust workspace. Set `CODEX_TEST_APP_SERVER` to the absolute path of the resulting executable.
5. From the repository root, run `node fork/tests/update-recovery.mjs` and then `node fork/tests/update-recovery.mjs --snapshot-timeouts 3`. Expect `PASS` with two continuations in each run.

Without `--releases`, the test starts two copies of the workspace server alongside package A's Code Mode host. It controls retirement and promotion through the daemon sockets. Both conversations must request a model response before a client reconnects. The test checks that each conversation completes once and that neither shell repeats a command or receives duplicate input.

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

## Test open editors during updates

Run `node fork/tests/live-updates.mjs --editors` with packages that support question recovery. The test keeps separate drafts and stashes in two visible chats, selects **No, stay in Plan mode**, and types a partial answer in another terminal. It checks the open editors after each update and submits the answer once. This test does not require Docker.

Add `--daemon-only` to keep the original CLI running. Omit `CODEX_BUILD_C` to test one replacement. Use `--smoke` to check the interactions on package A without updating.

## Test chat mentions and side chat messaging

The test checks that the first model request after recovery includes both chat tools. The interrupted side chat asks for approval to send a message to its parent during that turn. The test verifies that the parent receives exactly one message.

Run `node fork/tests/live-updates.mjs --messaging`. The first update interrupts a side chat during a model response. It also interrupts a command in a chat that received a message from the side chat. The test checks that the recipient continues once without another message or a second command launch. The second update runs while that chat is idle. Omit `CODEX_BUILD_C` to test only the first update. Add `--daemon-only` to keep the original CLI or `--smoke` to check messaging on package A without an update.

Use packages with the built-in `codex_threads` daemon MCP server. Each update also interrupts a separate main chat. While that chat resumes its turn, the test types `@resume-engi` and selects `resume-engine-ci-cutover` in **All Results**. Before the first update and after each CLI restart, it also opens **Chats** and finds the destination before typing a title. The test checks that the model reads the destination's reply each time.

Before the first update and after each daemon or CLI restart, the test selects a new conversation with the `@` picker. The original side chat reads the conversation and asks for approval to send a message. The test approves the request and checks that the destination received exactly one message from the side chat.

## Test a remote command between turns

Run `node fork/tests/remote-command.mjs` to start the exec-server from package A on a local WebSocket. Before each update the model starts a new command and sends one input. The test checks that the command exits, the exec-server keeps running, and the replacement does not repeat the input. Use `--smoke` to check a single exchange on package A.
