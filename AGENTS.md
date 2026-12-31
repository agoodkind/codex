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

## Write pull request titles for release notes

GitHub generates release notes from merged pull request titles. Write a title that states what changed and which feature it affects. Do not add entries to the [archived changelog](fork/CHANGELOG.md).
