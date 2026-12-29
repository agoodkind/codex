"""[ag] Import GitHub's latest stable Codex release and monitor integration."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import TypedDict

from releases import (
    git,
    import_release,
    is_generated,
    newer_release,
    records_snapshot,
    release_tree,
    version_of,
)

UPSTREAM_REPOSITORY = "https://github.com/openai/codex.git"
INTEGRATION_TEMPLATE = Path(__file__).with_name("integration.md")
CONFLICT_TEMPLATE = Path(__file__).with_name("conflicts.md")
MAIN = "origin/main"
FORK_IMPORT = "269e7772d6c87af8ddba5938b2bd9e2513266c5c"
STABLE = "cc8ab2ea5654c15673ca3095fee461c88429a0c3"
ROUNDUP = "8eb11e410dab255ba2cb9ab4545b73e4805a3e1a"
COPY = "cfbdbdcc4a6308425c91e70d30fca332f1bdd530"
REPAIR = "integrate/restore-history"
KEYBOARD = "integrate/command-copy"
SYNC_BOT = "agoodkind-codex-sync[bot]"
PULL_REQUEST_FIELDS = (
    "mergeable,mergeStateStatus,headRefOid,headRefName,"
    "baseRefName,isCrossRepository,state"
)
NO_CHECKS_MESSAGE = re.compile(r"no (required )?checks reported on ")


class PullRequest(TypedDict):
    mergeable: str
    mergeStateStatus: str
    headRefOid: str
    headRefName: str
    baseRefName: str
    isCrossRepository: bool
    state: str


class Check(TypedDict):
    bucket: str


class CommandError(RuntimeError):
    """A GitHub CLI command failed."""


def gh(token_name: str, *args: str) -> str:
    result = subprocess.run(
        ["gh", *args],
        env={**os.environ, "GH_TOKEN": os.environ[token_name]},
        capture_output=True,
        encoding="utf-8",
        check=False,
    )
    if result.returncode != 0:
        raise CommandError(result.stderr)
    return result.stdout


def output(key: str, value: str) -> None:
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as file:
        file.write(f"{key}={value}\n")


def tree(ref: str) -> str:
    return git("rev-parse", f"{ref}^{{tree}}")


def includes(ref: str, commit: str) -> bool:
    return git("merge-base", ref, commit) == commit


def fetch_source(ref: str) -> str:
    git("fetch", "--no-tags", UPSTREAM_REPOSITORY, ref)
    return git("rev-parse", "FETCH_HEAD^{commit}")


def verify_resolution(head: str, snapshot: str, base: str) -> None:
    if not records_snapshot(head, snapshot):
        raise RuntimeError("Record the release snapshot in the resolution commit.")
    if tree_at_workflows(head) != tree_at_workflows(base):
        raise RuntimeError("Restore the fork workflows before resolving the import.")
    repository = os.environ["GITHUB_REPOSITORY"]
    signer = gh(
        "GITHUB_TOKEN",
        "api",
        f"repos/{repository}/commits/{head}",
        "--jq",
        "select(.commit.verification.verified) | .committer.login",
    ).strip()
    if signer != os.environ["GITHUB_REPOSITORY_OWNER"]:
        raise RuntimeError("The repository owner must sign the resolution commit.")


def tree_at_workflows(ref: str) -> str:
    return git("rev-parse", f"{ref}:.github/workflows")


def verify_parents(branch: str, head: str, sources: list[str]) -> tuple[str, str, str]:
    candidate = head
    # GitHub can merge newer main commits into a pending integration.
    while True:
        parents = git("show", "-s", "--format=%P", candidate).split()
        if len(parents) != 2 or parents[1] in sources:
            break
        original, update = parents
        if not includes(MAIN, update) or tree(candidate) != git(
            "merge-tree", "--write-tree", original, update
        ):
            raise RuntimeError(f"Check the branch update on {branch}.")
        candidate = original
    resolved = candidate
    # A manual resolution adds one signed commit to the blocked import.
    if len(parents) == 1:
        candidate = parents[0]
    base = git("rev-parse", f"{candidate}^1")
    parents = git("show", "-s", "--format=%P", candidate).split()
    if parents != [base, *sources] or not includes(MAIN, base):
        raise RuntimeError(f"Check the unexpected parents on {branch}.")
    return candidate, resolved, base


def integration_body(changes: str) -> str:
    return INTEGRATION_TEMPLATE.read_text(encoding="utf-8").format(changes=changes)


def prepare_branch(
    branch: str, snapshot: str, title: str, sources: list[str], version: str
) -> None:
    remote = f"refs/heads/{branch}"
    base = git("rev-parse", MAIN)
    head = ""
    candidate = ""
    resolved = ""
    if git("ls-remote", "origin", remote):
        git("fetch", "origin", remote)
        head = git("rev-parse", "FETCH_HEAD")
        candidate, resolved, base = verify_parents(branch, head, sources)

    pending: list[str] = []
    expected: str | None
    if branch == REPAIR:
        expected = tree(base)
        changes = (
            "This PR records the original 0.180.0 release and the OpenAI revision "
            "from #177 without changing any files."
        )
    elif branch == KEYBOARD:
        expected = git("merge-tree", "--write-tree", base, COPY)
        changes = (
            "This PR imports the OpenAI keyboard fix so Command+C copies selected "
            "text on non-Latin keyboard layouts."
        )
    else:
        if not records_snapshot(base, git("rev-parse", f"{snapshot}^")):
            raise RuntimeError("Start the import from the previous stable release.")
        expected, pending = release_tree(snapshot, base, version)
        changes = f"This PR integrates Codex {version} and keeps the fork workflows."

    blocked = expected is None
    if expected is None:
        expected = tree(base)
    if not head:
        parents_args = ["-p", base]
        for source in sources:
            parents_args.extend(["-p", source])
        head = git("commit-tree", expected, *parents_args, "-m", title)
        refs = [f"{head}:{remote}"]
        if branch not in {REPAIR, KEYBOARD}:
            refs.append(f"{snapshot}:refs/heads/upstream")
        git("push", "--atomic", "origin", *refs)
    else:
        if tree(candidate) != expected:
            raise RuntimeError(f"Check the unexpected files on {branch}.")
        if resolved != candidate:
            if not blocked:
                raise RuntimeError(f"Remove the unexpected commit on {branch}.")
            verify_resolution(resolved, snapshot, base)
            blocked = False

    if branch == REPAIR and git("merge-tree", "--write-tree", MAIN, head) != tree(MAIN):
        raise RuntimeError("The history repair must leave all files unchanged.")

    output("pending", json.dumps(pending))
    output("blocked", str(blocked).lower())
    output("head", head)
    output("title", title)
    output("body", json.dumps(integration_body(changes)))
    output("snapshot", snapshot)
    output("branch", branch)


def required_checks(url: str) -> str:
    try:
        result = gh("CHECKS_TOKEN", "pr", "checks", url, "--required", "--json", "bucket")
    except CommandError as error:
        # GitHub CLI exits before writing JSON when checks have yet to start.
        if NO_CHECKS_MESSAGE.match(str(error)):
            return "pending"
        raise
    checks: list[Check] = json.loads(result)
    if any(check["bucket"] in {"fail", "cancel"} for check in checks):
        return "failed"
    if checks and all(check["bucket"] == "pass" for check in checks):
        return "passed"
    return "pending"


def report_import_conflicts(url: str, snapshot: str) -> str:
    conflicts: list[str] = json.loads(os.environ["PENDING"])
    files = [file for file in conflicts if not is_generated(file)]
    generated_count = len(conflicts) - len(files)
    file_list = "\n".join(f"- `{file}`" for file in files)
    instructions = CONFLICT_TEMPLATE.read_text(encoding="utf-8").format(
        file_count=len(files),
        generated_count=generated_count,
        snapshot=snapshot,
        file_list=file_list,
    )
    gh("GH_TOKEN", "pr", "edit", url, "--body", integration_body(instructions.strip()))
    return f"{len(files)} files conflict with the fork"


def monitor(version: str) -> None:
    pull = int(os.environ["PULL_NUMBER"])
    snapshot = os.environ["SNAPSHOT"]
    url = f"https://github.com/{os.environ['GITHUB_REPOSITORY']}/pull/{pull}"
    pull_request: PullRequest = json.loads(
        gh("CHECKS_TOKEN", "pr", "view", url, "--json", PULL_REQUEST_FIELDS)
    )
    if pull_request["state"] == "MERGED":
        return
    if pull_request["state"] == "CLOSED":
        raise RuntimeError(f"Check closed integration request {url}")

    def report(state: str, detail: str, *, skip_unchanged: bool = True) -> None:
        update = {
            "upstream": version,
            "url": url,
            "pull": pull,
            "state": state,
            "detail": detail,
            "skipUnchanged": skip_unchanged,
        }
        output("update", json.dumps(update))

    head = pull_request["headRefOid"]
    mergeable = pull_request["mergeable"]
    if (
        os.environ["PR_AUTHOR"] != SYNC_BOT
        or pull_request["isCrossRepository"]
        or pull_request["baseRefName"] != "main"
        or pull_request["headRefName"] != os.environ["BRANCH"]
        or head != os.environ["EXPECTED_HEAD"]
    ):
        raise RuntimeError(f"Check the integration branch and bot identity on {url}.")
    if os.environ["BLOCKED"] == "true":
        report("blocked", report_import_conflicts(url, snapshot))
        return

    if mergeable == "CONFLICTING":
        report("blocked", "Git found a merge conflict")
        return

    checks = required_checks(url)
    if checks == "failed":
        report("blocked", "A required check failed")
        return
    if pull_request["mergeStateStatus"] == "BEHIND":
        gh("GH_TOKEN", "pr", "update-branch", url)
        report("integrating", "Checking the updated branch", skip_unchanged=False)
        return
    if mergeable == "MERGEABLE" and checks == "passed":
        repository = os.environ["GITHUB_REPOSITORY"]
        merged = gh(
            "GH_TOKEN",
            "api",
            "--method",
            "PUT",
            f"repos/{repository}/pulls/{pull}/merge",
            "-f",
            "merge_method=merge",
            "-f",
            f"sha={head}",
            "--jq",
            ".merged",
        )
        if merged.strip() != "true":
            raise RuntimeError(f"GitHub did not merge {url}.")
        return
    report("integrating", "Checking the update")


def prepare() -> None:
    previous = git("rev-parse", "origin/upstream")
    current = version_of(previous)
    revisions = git("cat-file", "--batch-check", stdin=f"{STABLE}\n{COPY}\n")
    if " missing" in revisions:
        git("fetch", "--no-tags", UPSTREAM_REPOSITORY, STABLE, COPY)
    if not includes(MAIN, STABLE) or not includes(MAIN, ROUNDUP):
        if not records_snapshot(MAIN, previous) or tree(previous) != tree(STABLE):
            raise RuntimeError("Verify the 0.180.0 snapshot before restoring history.")
        git("merge-base", "--is-ancestor", FORK_IMPORT, MAIN)
        output("version", current)
        title = "Restore OpenAI history for Codex 0.180.0 and the main import"
        prepare_branch(REPAIR, previous, title, [STABLE, ROUNDUP], current)
        return
    if not includes(MAIN, COPY):
        output("version", current)
        title = "Support Command+C on non-Latin keyboard layouts in the Codex terminal"
        prepare_branch(KEYBOARD, previous, title, [COPY], current)
        return

    pending = not records_snapshot(MAIN, previous)
    version: str | None
    if pending:
        version = current
    else:
        version = newer_release(os.environ["UPSTREAM_TAG"], current)
        if version is None:
            return
    output("version", version)
    source = fetch_source(f"refs/tags/rust-v{version}")
    if pending:
        snapshot = previous
        if tree(snapshot) != tree(source):
            raise RuntimeError("Check the snapshot against the OpenAI release tag.")
    else:
        snapshot = import_release(previous, version, source)

    title = f"Import OpenAI Codex {version}"
    prepare_branch(f"integrate/{version}", snapshot, title, [source], version)


if __name__ == "__main__":
    if sys.argv[1:] == ["monitor"]:
        monitor(os.environ["UPSTREAM"])
    else:
        prepare()
