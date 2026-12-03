"""Allocate and check Cargo output directories for parallel local proofs."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile


def allocate(parent: Path) -> None:
    parent.mkdir(exist_ok=True)
    if parent.resolve(strict=True) != parent:
        sys.exit(f"Expected a physical worktree target directory at {parent}")
    print(tempfile.mkdtemp(prefix="proof-", dir=parent))


def check(workspace: Path, owner: Path) -> None:
    owner = owner.resolve(strict=True)
    if not owner.is_dir() or owner.parent != workspace / "target":
        sys.exit(f"Expected a private directory directly under {workspace / 'target'}")
    raw = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"]
    )
    metadata = json.loads(raw)
    expected = {
        "workspace_root": workspace,
        "target_directory": owner,
        "build_directory": owner,
    }
    for field in expected:
        print(f"{field} = {metadata[field]}", flush=True)
    for field, directory in expected.items():
        if not directory.samefile(metadata[field]):
            sys.exit(f"{field} must identify {directory}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("allocate", help="create a fresh directory under this worktree's target/")
    verify = commands.add_parser("check", help="check this shell's effective Cargo paths")
    verify.add_argument("owner", type=Path, help="directory printed by allocate")
    args = parser.parse_args()
    try:
        workspace = Path.cwd().resolve()
        if args.command == "allocate":
            allocate(workspace / "target")
        else:
            check(workspace, args.owner)
    except (OSError, subprocess.CalledProcessError, ValueError, TypeError, KeyError) as error:
        sys.exit(f"Local Cargo proof {args.command} failed: {error}")


if __name__ == "__main__":
    main()
