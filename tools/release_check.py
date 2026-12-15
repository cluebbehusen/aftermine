#!/usr/bin/env python3
"""Checks a release candidate before it is archived or released.

- The working tree holds no uncommitted change to anything the app is built
  from, so the commit a release is tagged at is the code that shipped.
- If the simulation's rules may have changed since the last release tag,
  `SIM_VERSION` went up, or a commit since the tag has a line reading exactly
  `sim-rules: unchanged`. Release builds pair over LAN by `SIM_VERSION`, and
  replays are refused by it, so a missed bump lets two releases with
  different rules play together.

The standard library alone: Xcode's archive step runs this with the system
Python.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# The shell's build-identity inputs (build-support/identity.rs) and the Apple
# project an archive is signed from.
SHIPPED = [
    "Cargo.toml",
    "Cargo.lock",
    ".cargo",
    "rust-toolchain.toml",
    "build-support",
    "scenarios",
    "fixtures",
    "assets",
    "chassis",
    "sim",
    "opponent",
    "protocol",
    "kit",
    "shell",
    "net",
    "apple-bridge",
    "apple",
]

# Where the simulation's rules live, minus their tests and documentation.
RULES = [
    "sim",
    "chassis",
    ":(exclude,glob)**/tests/**",
    ":(exclude,glob)**/*tests.rs",
    ":(exclude,glob)**/*.md",
]

CONFIRMATION = "sim-rules: unchanged"


def git(root: Path, *args: str) -> str | None:
    """Git's output, or `None` when the command fails."""
    result = subprocess.run(
        ["git", *args], cwd=root, capture_output=True, text=True, check=False
    )
    return result.stdout if result.returncode == 0 else None


def uncommitted(root: Path) -> list[str]:
    """Problems with changes to the shipped sources that are not committed."""
    status = git(root, "status", "--porcelain", "--untracked-files=all", "--", *SHIPPED)
    if status is None:
        return ["Cannot read the working tree with git status."]
    files = [line[3:] for line in status.splitlines() if line]
    if not files:
        return []
    return [
        "These changes are not committed; commit or stash them first:",
        *(f"  {name}" for name in files),
    ]


def sim_version(root: Path, rev: str) -> int | None:
    source = git(root, "show", f"{rev}:sim/src/lib.rs") or ""
    found = re.search(r"^pub const SIM_VERSION: u32 = (\d+);", source, re.MULTILINE)
    return int(found.group(1)) if found else None


def fixed_version(root: Path, rev: str) -> str | None:
    """The locked version of `fixed`, whose arithmetic the simulation uses."""
    lock = git(root, "show", f"{rev}:Cargo.lock") or ""
    found = re.search(r'^name = "fixed"\nversion = "([^"]+)"', lock, re.MULTILINE)
    return found.group(1) if found else None


def rule_changes(root: Path, tag: str, rev: str) -> list[str]:
    changed = (git(root, "diff", "--name-only", tag, rev, "--", *RULES) or "").split()
    before, after = fixed_version(root, tag), fixed_version(root, rev)
    if before != after:
        changed.append(f"Cargo.lock: fixed {before} -> {after}")
    return changed


def previous_release(root: Path, rev: str) -> tuple[str | None, str | None]:
    """The newest release tag `rev` contains, other than its own, and a problem
    when the history cannot say."""
    shallow = git(root, "rev-parse", "--is-shallow-repository")
    if shallow is None or shallow.strip() != "false":
        return None, (
            "The release check needs the full history and tags: "
            "run `git fetch --unshallow --tags`."
        )
    if git(root, "rev-parse", "--verify", "--quiet", f"{rev}^{{commit}}") is None:
        return None, f"{rev} is not a commit."
    own = set((git(root, "tag", "--points-at", rev, "--list", "v*") or "").split())
    tags = git(root, "tag", "--merged", rev, "--list", "v*", "--sort=-version:refname")
    earlier = [tag for tag in (tags or "").split() if tag not in own]
    return (earlier[0] if earlier else None), None


def confirmed(root: Path, tag: str, rev: str) -> bool:
    """Whether a commit since `tag` says the rules did not change, and no rule
    changed after it."""
    log = git(root, "log", "--topo-order", "--format=%H%x00%B%x01", f"{tag}..{rev}")
    for entry in (log or "").split("\x01"):
        commit, _, message = entry.strip().partition("\x00")
        if any(line.strip() == CONFIRMATION for line in message.splitlines()):
            return not rule_changes(root, commit, rev)
    return False


def unbumped_rules(root: Path, rev: str) -> list[str]:
    """Problems with a rule change since the last release that `SIM_VERSION`
    does not reflect and no commit vouches for."""
    tag, problem = previous_release(root, rev)
    if problem is not None:
        return [problem]
    if tag is None:
        return []
    changed = rule_changes(root, tag, rev)
    if not changed:
        return []
    before, after = sim_version(root, tag), sim_version(root, rev)
    if before is None or after is None:
        return [f"Cannot read SIM_VERSION from sim/src/lib.rs at {tag} or {rev}."]
    if after > before or confirmed(root, tag, rev):
        return []
    return [
        f"The simulation may have changed since {tag}, and SIM_VERSION is still {after}:",
        *(f"  {name}" for name in changed),
        "Raise SIM_VERSION in sim/src/lib.rs and record Home again with",
        "`aftermine-driver home-replays`. If the rules did not change, commit",
        f"a message with a line reading `{CONFIRMATION}` after the last rule change.",
    ]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--rev", default="HEAD", help="the candidate commit")
    parser.add_argument("--root", type=Path, default=ROOT, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    problems = uncommitted(args.root) + unbumped_rules(args.root, args.rev)
    for line in problems:
        print(line, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
