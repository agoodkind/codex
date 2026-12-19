# Fork Changes

When adding, modifying, or removing fork behavior, audit all fork-specific code, `[ag]` comment markers, `ag_` Rust tests, and upstream integration test contracts, then update [README.md](fork/README.md) and [CHANGELOG.md](fork/CHANGELOG.md) to document new features, settings, test coverage, and contract changes.

## Format the changelog

Follow these rules for every changelog edit:

- Put every entry under the heading of the pull request that introduces it. Open the pull request first to get its number.
- Write each heading as `## [PR #<number>](https://github.com/agoodkind/codex/pull/<number>)`.
- Do not add an `Unreleased` section or any other heading without a pull request.
- Order the sections by merge time, newest first. Put the section of an open pull request first.
- Write each entry as one top-level `- ` bullet with complete sentences. Describe the changed behavior, settings, and test coverage.
- Do not nest bullets, and do not leave a blank line between two bullets in one section.
- Add a release to a heading only when a release tag points directly to the merge commit of that pull request. Append ` · [<version>](https://github.com/agoodkind/codex/releases/tag/v<version>) · <date>`. Write `+` as `%2B` in the URL. Use the UTC publication date in the form `YYYY-MM-DD`.

A heading with a release looks like this:

```markdown
## [PR #87](https://github.com/agoodkind/codex/pull/87) · [0.179.0+ag.5](https://github.com/agoodkind/codex/releases/tag/v0.179.0%2Bag.5) · 2026-12-19
```
