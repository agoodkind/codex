# Test two managed Codex updates

Use an Apple silicon Mac with Xcode Command Line Tools, Node.js 24.22.1 or later, npm and a local Docker context. Prepare three complete Codex fork packages in ascending version order. Each directory must contain the package manifest and executables.

1. Run `npm ci --prefix fork/tests` from the repository root.
2. Run `docker pull alpine:latest` to prepare the local container image.
3. Set `CODEX_BUILD_A`, `CODEX_BUILD_B` and `CODEX_BUILD_C` to the package directories.
4. Run `node fork/tests/live-updates.mjs`. Save standard output to capture the JSON event log.

The test copies the packages into a temporary home. It runs `app-server daemon update --from-cli --yes` and selects each CLI package locally. It skips scheduled release discovery and uses a local HTTP server as the model. The test keeps a model response, two Docker commands and an unfinished question open until both updates finish.

Use `--foreground` to run the focused terminal without the question. Use `--background` to run the unfocused terminal and start the model turn through the app-server socket. Use `--smoke` to check both terminals and finish the operations on package A without starting an update.
