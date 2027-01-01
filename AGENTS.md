# Fork Changes

When adding, modifying, or removing fork behavior, audit all fork-specific code, `[ag]` comment markers, `ag_` Rust tests, and upstream integration test contracts. Update the [fork README](fork/README.md) to document new features, settings, test coverage, and contract changes.

## Separate fork code from upstream files

OpenAI changes its files in every release. A fork edit conflicts when OpenAI changes the same lines.

- Put independent fork code in its own module.
- Put code that needs private fields in a child file of the module that defines them, such as `core/src/session/turn_suspension/fork.rs`.
- In an upstream file, add a short call to the fork module. Mark the module declaration with `[ag]`.
- Group fork fields into one struct field instead of adding several fields.
- Do not move, rename, reindent, or rewrite upstream code.
- Put `ag_` tests in separate files.
- Record the resolution of every upstream merge conflict in [fork/resolutions](fork/resolutions).

## Keep configuration files compatible

Open terminals, the daemon, OpenAI’s CLI, and the ChatGPT app read the same `~/.codex/config.toml` file. They can run different versions during an update.

- Every release must load any configuration that the previous fork release accepts.
- Do not change the TOML type of a setting that OpenAI defines, such as `model_providers`.
- To rename a fork setting, accept both names in one release. Remove the old name in a later release.
- Do not edit the live configuration to a format that the installed release rejects.

## Verify every change before publishing a pull request

Before opening or updating a pull request, compare every change with the base revision. If the pull request only changes agent instructions, compare what Codex loads before and after and report the difference in text. For every behavior change, complete these steps.

1. Use a live agent such as GPT-6 Luna in the actual application. Follow each affected user workflow from start to finish on both revisions, including error and recovery cases. Keep the model, inputs, settings, and display size identical.
2. Capture full-color before-and-after screenshots for every change. Keep color enabled in the application and terminal. Unset `NO_COLOR` for the capture and never use `--no-color` or strip terminal colors. For changes without a visible interface, capture the observable result in the real client or terminal.
3. Record both runs for interactive changes. Tests, mocks, replays, and screenshots of code or diffs cannot replace live evidence.
4. Attach each pair directly to the pull request description, side by side under **Before** and **After**. Identify the change, model, inputs, and observed difference. Check every capture for secrets and private data before uploading.
5. Open the published description and verify that each screenshot displays in color and each recording plays. Repeat verification and replace affected captures whenever the change alters the result.

## Write pull request titles for release notes

GitHub generates release notes from merged pull request titles. Write a title that states what changed and which feature it affects. Do not add entries to the [archived changelog](fork/CHANGELOG.md).
