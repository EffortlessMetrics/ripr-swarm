"""Check an ad hoc proof's effective Cargo paths against its freshly allocated owner."""

import argparse
import json
from pathlib import Path
import subprocess
import sys


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("owner", type=Path, help="directory allocated for this worktree and revision")
    args = parser.parse_args()
    try:
        workspace = Path.cwd().resolve()
        owner = args.owner.resolve(strict=True)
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
    except (OSError, subprocess.CalledProcessError, ValueError, TypeError, KeyError) as error:
        sys.exit(f"Could not verify the local Cargo proof directories: {error}")


if __name__ == "__main__":
    main()
