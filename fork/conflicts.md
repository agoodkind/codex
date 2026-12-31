Git found conflicts against the previous stable release. {file_count} files need a decision. Another {generated_count} files require regeneration.

The bot recorded the upstream parents and kept the current files until resolution.

1. Create a worktree from this PR branch.
2. Run `uv run --project fork --locked python fork/resolve.py start {snapshot}`. The resolver stages independent Rust changes and exact matches for reviewed resolutions. It lists the remaining conflicts.
3. Resolve and stage the files that the command lists.
4. Run `uv run --project fork --locked python fork/resolve.py finish` to regenerate files and record new conflict resolutions. Review the staged replacements before signing.
5. Sign one resolution commit as the repository owner and push it to this branch.

{file_list}
