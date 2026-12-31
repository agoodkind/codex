"""[ag] Import GitHub's latest stable Codex release and monitor integration."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from enum import StrEnum
from pathlib import Path

from pydantic import BaseModel, ConfigDict, Field, TypeAdapter

from releases import (
    GIT_ENCODING,
    MERGE_OPTIONS,
    RELEASE_PREFIX,
    WORKFLOWS,
    git,
    import_release,
    is_generated,
    newer_release,
    records_snapshot,
    release_tree,
    version_of,
)
from status import INTEGRATION_PREFIX, StatusUpdate, output

UPSTREAM_REPOSITORY = "https://github.com/openai/codex.git"
INTEGRATION_TEMPLATE = Path(__file__).with_name("integration.md")
CONFLICT_TEMPLATE = Path(__file__).with_name("conflicts.md")
REMOTE = "origin"
TRUNK = "main"
MAIN = f"{REMOTE}/{TRUNK}"
UPSTREAM_BRANCH = "upstream"
UPSTREAM_REF = f"{REMOTE}/{UPSTREAM_BRANCH}"
HEADS = "refs/heads/"
FORK_IMPORT = "269e7772d6c87af8ddba5938b2bd9e2513266c5c"
STABLE = "cc8ab2ea5654c15673ca3095fee461c88429a0c3"
ROUNDUP = "8eb11e410dab255ba2cb9ab4545b73e4805a3e1a"
COPY = "cfbdbdcc4a6308425c91e70d30fca332f1bdd530"
REPAIR = f"{INTEGRATION_PREFIX}restore-history"
KEYBOARD = f"{INTEGRATION_PREFIX}command-copy"
SYNC_BOT = "agoodkind-codex-sync[bot]"
NO_CHECKS_MESSAGE = re.compile(r"no (required )?checks reported on ")
PARENTS = ("show", "-s", "--format=%P")
FETCH_SOURCE = ("fetch", "--no-tags")
FORK_TOKEN = "GH_TOKEN"
CHECKS_TOKEN = "CHECKS_TOKEN"
WORKFLOW_TOKEN = "GITHUB_TOKEN"
REPOSITORY = "GITHUB_REPOSITORY"
REPOSITORY_OWNER = "GITHUB_REPOSITORY_OWNER"
UPSTREAM = "UPSTREAM"
UPSTREAM_TAG = "UPSTREAM_TAG"
PENDING = "PENDING"
PULL_NUMBER = "PULL_NUMBER"
SNAPSHOT = "SNAPSHOT"
PR_AUTHOR = "PR_AUTHOR"
BRANCH = "BRANCH"
EXPECTED_HEAD = "EXPECTED_HEAD"
BLOCKED_INPUT = "BLOCKED"
TRUE = "true"
GITHUB = "https://github.com"
MERGED = "MERGED"
CLOSED = "CLOSED"
CONFLICTING = "CONFLICTING"
BEHIND = "BEHIND"
MERGEABLE = "MERGEABLE"
VERSION_OUTPUT = "version"
BLOCKED = "blocked"
INTEGRATING = "integrating"
FAILED_BUCKETS = frozenset({"fail", "cancel"})
PASS_BUCKET = "pass"
MONITOR = "monitor"
MERGE_RESULT = TypeAdapter(bool)
PENDING_FILES = TypeAdapter(list[str])


class CheckStatus(StrEnum):
    PENDING = "pending"
    FAILED = "failed"
    PASSED = "passed"


class PullRequest(BaseModel):
    model_config = ConfigDict(strict=True, populate_by_name=True)

    mergeable: str
    merge_state_status: str = Field(alias="mergeStateStatus")
    head_ref_oid: str = Field(alias="headRefOid")
    head_ref_name: str = Field(alias="headRefName")
    base_ref_name: str = Field(alias="baseRefName")
    is_cross_repository: bool = Field(alias="isCrossRepository")
    state: str


class Check(BaseModel):
    model_config = ConfigDict(strict=True)

    bucket: str


class Verification(BaseModel):
    model_config = ConfigDict(strict=True)

    verified: bool


class Commit(BaseModel):
    verification: Verification


class Committer(BaseModel):
    model_config = ConfigDict(strict=True)

    login: str


class ResolutionCommit(BaseModel):
    commit: Commit
    committer: Committer | None

    def verified_owner(self, owner: str) -> bool:
        return (
            self.commit.verification.verified
            and self.committer is not None
            and self.committer.login == owner
        )


class IntegrationHistory(BaseModel):
    head: str
    candidate: str
    resolved: str
    base: str


PULL_REQUEST_FIELDS = ",".join(
    field.alias or name for name, field in PullRequest.model_fields.items()
)
CHECKS = TypeAdapter(list[Check])


class CommandError(RuntimeError):
    """GitHub CLI returned an error."""


def gh(token_name: str, *args: str) -> str:
    result = subprocess.run(
        ["gh", *args],
        env={**os.environ, FORK_TOKEN: os.environ[token_name]},
        capture_output=True,
        encoding=GIT_ENCODING,
        check=False,
    )
    if result.returncode != 0:
        raise CommandError(result.stderr)
    return result.stdout


def revision(ref: str) -> str:
    return git("rev-parse", ref)


def tree(ref: str) -> str:
    return revision(f"{ref}^{{tree}}")


def includes(ref: str, commit: str) -> bool:
    return git("merge-base", ref, commit) == commit


def fetch_source(ref: str) -> str:
    git(*FETCH_SOURCE, UPSTREAM_REPOSITORY, ref)
    return revision("FETCH_HEAD^{commit}")


def verify_resolution(head: str, snapshot: str, base: str) -> None:
    if not records_snapshot(head, snapshot):
        raise RuntimeError("Record the release snapshot in the resolution commit.")
    if revision(f"{head}:{WORKFLOWS}") != revision(f"{base}:{WORKFLOWS}"):
        raise RuntimeError("Restore the fork workflows before resolving the import.")
    repository = os.environ[REPOSITORY]
    response = gh(WORKFLOW_TOKEN, "api", f"repos/{repository}/commits/{head}")
    commit = ResolutionCommit.model_validate_json(response, strict=True)
    if not commit.verified_owner(os.environ[REPOSITORY_OWNER]):
        raise RuntimeError("The repository owner must sign the resolution commit.")


def verify_parents(branch: str, head: str, sources: list[str]) -> IntegrationHistory:
    candidate = head
    # GitHub can merge newer main commits into a pending integration.
    while True:
        parents = git(*PARENTS, candidate).split()
        if len(parents) != 2 or parents[1] in sources:
            break
        original, update = parents
        if not includes(MAIN, update) or tree(candidate) != git(
            *MERGE_OPTIONS, original, update
        ):
            raise RuntimeError(f"Check the branch update on {branch}.")
        candidate = original
    resolved = candidate
    # A manual resolution adds one signed commit to the blocked import.
    if len(parents) == 1:
        candidate = parents[0]
    base = revision(f"{candidate}^1")
    if git(*PARENTS, candidate).split() != [base, *sources] or not includes(MAIN, base):
        raise RuntimeError(f"Check the unexpected parents on {branch}.")
    return IntegrationHistory(
        head=head, candidate=candidate, resolved=resolved, base=base
    )


def integration_body(changes: str) -> str:
    return INTEGRATION_TEMPLATE.read_text(encoding=GIT_ENCODING).format(changes=changes)


def prepare_branch(
    branch: str, snapshot: str, title: str, sources: list[str], version: str
) -> None:
    remote = f"{HEADS}{branch}"
    history: IntegrationHistory | None = None
    if git("ls-remote", REMOTE, remote):
        git("fetch", REMOTE, remote)
        history = verify_parents(branch, revision("FETCH_HEAD"), sources)
        base = history.base
    else:
        base = revision(MAIN)

    pending: list[str] = []
    expected: str | None
    if branch == REPAIR:
        expected = tree(base)
        changes = (
            "This PR records the original 0.180.0 release and the OpenAI revision "
            "from #177 without changing any files."
        )
    elif branch == KEYBOARD:
        expected = git(*MERGE_OPTIONS, base, COPY)
        changes = (
            "This PR imports the OpenAI keyboard fix for copying selected "
            "text with Command+C on non-Latin keyboard layouts."
        )
    else:
        if not records_snapshot(base, revision(f"{snapshot}^")):
            raise RuntimeError("Start the import from the previous stable release.")
        expected, pending = release_tree(snapshot, base, version)
        changes = f"This PR integrates Codex {version} and keeps the fork workflows."

    blocked = expected is None
    if expected is None:
        expected = tree(base)
    if history is None:
        parents_args = ["-p", base]
        for source in sources:
            parents_args.extend(["-p", source])
        head = git("commit-tree", expected, *parents_args, "-m", title)
        refs = [f"{head}:{remote}"]
        if branch not in {REPAIR, KEYBOARD}:
            refs.append(f"{snapshot}:{HEADS}{UPSTREAM_BRANCH}")
        git("push", "--atomic", REMOTE, *refs)
    else:
        head = history.head
        if tree(history.candidate) != expected:
            raise RuntimeError(f"Check the unexpected files on {branch}.")
        if history.resolved != history.candidate:
            if not blocked:
                raise RuntimeError(f"Remove the unexpected commit on {branch}.")
            verify_resolution(history.resolved, snapshot, base)
            blocked = False

    if branch == REPAIR and git(*MERGE_OPTIONS, MAIN, head) != tree(MAIN):
        raise RuntimeError("The history repair must leave all files unchanged.")

    output("pending", json.dumps(pending))
    output(BLOCKED, str(blocked).lower())
    output("head", head)
    output("title", title)
    output("body", json.dumps(integration_body(changes)))
    output("snapshot", snapshot)
    output("branch", branch)


def required_checks(url: str) -> CheckStatus:
    try:
        result = gh(CHECKS_TOKEN, "pr", "checks", url, "--required", "--json", "bucket")
    except CommandError as error:
        # GitHub CLI exits before writing JSON when checks have yet to start.
        if NO_CHECKS_MESSAGE.match(str(error)):
            return CheckStatus.PENDING
        raise
    checks = CHECKS.validate_json(result, strict=True)
    if any(check.bucket in FAILED_BUCKETS for check in checks):
        return CheckStatus.FAILED
    if checks and all(check.bucket == PASS_BUCKET for check in checks):
        return CheckStatus.PASSED
    return CheckStatus.PENDING


def report_import_conflicts(url: str, snapshot: str) -> str:
    conflicts = PENDING_FILES.validate_json(os.environ[PENDING], strict=True)
    files: list[str] = []
    for file in conflicts:
        if not is_generated(file):
            files.append(file)
    generated_count = len(conflicts) - len(files)
    file_list = "\n".join(f"- `{file}`" for file in files)
    instructions = CONFLICT_TEMPLATE.read_text(encoding=GIT_ENCODING).format(
        file_count=len(files),
        generated_count=generated_count,
        snapshot=snapshot,
        file_list=file_list,
    )
    gh(FORK_TOKEN, "pr", "edit", url, "--body", integration_body(instructions.strip()))
    return f"{len(files)} files conflict with the fork"


def monitor(version: str) -> None:
    pull = int(os.environ[PULL_NUMBER])
    snapshot = os.environ[SNAPSHOT]
    repository = os.environ[REPOSITORY]
    url = f"{GITHUB}/{repository}/pull/{pull}"
    response = gh(CHECKS_TOKEN, "pr", "view", url, "--json", PULL_REQUEST_FIELDS)
    pull_request = PullRequest.model_validate_json(response)
    if pull_request.state == MERGED:
        return
    if pull_request.state == CLOSED:
        raise RuntimeError(f"Check closed integration request {url}")

    def report(state: str, detail: str, *, skip_unchanged: bool = True) -> None:
        update = StatusUpdate(
            upstream=version,
            url=url,
            pull=pull,
            state=state,
            detail=detail,
            skip_unchanged=skip_unchanged,
        )
        output("update", update.model_dump_json(by_alias=True, exclude_none=True))

    head = pull_request.head_ref_oid
    if (
        os.environ[PR_AUTHOR] != SYNC_BOT
        or pull_request.is_cross_repository
        or pull_request.base_ref_name != TRUNK
        or pull_request.head_ref_name != os.environ[BRANCH]
        or head != os.environ[EXPECTED_HEAD]
    ):
        raise RuntimeError(f"Check the integration branch and bot identity on {url}.")
    if os.environ[BLOCKED_INPUT] == TRUE:
        report(BLOCKED, report_import_conflicts(url, snapshot))
        return
    if pull_request.mergeable == CONFLICTING:
        report(BLOCKED, "Git found a merge conflict")
        return

    checks = required_checks(url)
    if checks == CheckStatus.FAILED:
        report(BLOCKED, "A required check failed")
        return
    if pull_request.merge_state_status == BEHIND:
        gh(FORK_TOKEN, "pr", "update-branch", url)
        report(INTEGRATING, "Checking the updated branch", skip_unchanged=False)
        return
    if pull_request.mergeable == MERGEABLE and checks == CheckStatus.PASSED:
        merged = gh(
            FORK_TOKEN,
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
        if not MERGE_RESULT.validate_json(merged, strict=True):
            raise RuntimeError(f"GitHub did not merge {url}.")
        return
    report(INTEGRATING, "Checking the update")


def prepare() -> None:
    previous = revision(UPSTREAM_REF)
    current = version_of(previous)
    revisions = git("cat-file", "--batch-check", stdin=f"{STABLE}\n{COPY}\n")
    if " missing" in revisions:
        git(*FETCH_SOURCE, UPSTREAM_REPOSITORY, STABLE, COPY)
    if not includes(MAIN, STABLE) or not includes(MAIN, ROUNDUP):
        if not records_snapshot(MAIN, previous) or tree(previous) != tree(STABLE):
            raise RuntimeError("Verify the 0.180.0 snapshot before restoring history.")
        git("merge-base", "--is-ancestor", FORK_IMPORT, MAIN)
        output(VERSION_OUTPUT, current)
        title = "Restore OpenAI history for Codex 0.180.0 and the main import"
        prepare_branch(REPAIR, previous, title, [STABLE, ROUNDUP], current)
        return
    if not includes(MAIN, COPY):
        output(VERSION_OUTPUT, current)
        title = "Support Command+C on non-Latin keyboard layouts in the Codex terminal"
        prepare_branch(KEYBOARD, previous, title, [COPY], current)
        return

    pending = not records_snapshot(MAIN, previous)
    version: str | None
    if pending:
        version = current
    else:
        version = newer_release(os.environ[UPSTREAM_TAG], current)
        if version is None:
            return
    output(VERSION_OUTPUT, version)
    source = fetch_source(f"refs/tags/{RELEASE_PREFIX}{version}")
    if pending:
        snapshot = previous
        if tree(snapshot) != tree(source):
            raise RuntimeError("Check the snapshot against the OpenAI release tag.")
    else:
        snapshot = import_release(previous, version, source)

    title = f"Import OpenAI Codex {version}"
    prepare_branch(f"{INTEGRATION_PREFIX}{version}", snapshot, title, [source], version)


if __name__ == "__main__":
    if sys.argv[1:] == [MONITOR]:
        monitor(os.environ[UPSTREAM])
    else:
        prepare()
