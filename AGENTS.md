# Fork Changes

When adding, modifying, or removing fork behavior, audit all fork-specific code, `[ag]` comment markers, `ag_` Rust tests, and upstream integration test contracts, then update [README.md](fork/README.md) and [CHANGELOG.md](fork/CHANGELOG.md) to document new features, settings, test coverage, and contract changes.

Put every CHANGELOG entry under the heading of the pull request that introduces it. Open the pull request first to get its number. Do not add an `Unreleased` section.
