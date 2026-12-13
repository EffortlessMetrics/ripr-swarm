"""Check the composition a history-sync landing will actually create.

The hosted run qualifies G = [B0, H]. A landing merges H onto live main M,
which may be any number of commits past B0. A commit on main after B0 can merge
textually clean against H and still break it (a renamed symbol, a golden shift,
an architecture rule). This helper builds [M, H] in a scratch worktree, without
moving any ref or touching the caller's checkout, and runs the compile, golden
and architecture gates there. Any conflict, unread identity or failed gate
refuses.

It is a local pre-landing check for the operator, not hosted proof, a merge or
a lease on main: the receipt names the exact M it judged, and the landing step
must confirm main is still that commit immediately before it merges.
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Callable, Sequence

OID = re.compile(r'[0-9a-f]{40}')
GATES: tuple[tuple[str, ...], ...] = (
    ('cargo', 'check', '--workspace', '--all-targets'),
    ('cargo', 'xtask', 'goldens', 'check'),
    ('cargo', 'xtask', 'check-architecture'),
)
IDENTITY = ('-c', 'user.name=history-sync-landing', '-c', 'user.email=landing@invalid')

Runner = Callable[[Sequence[str], Path], int]


class Refused(ValueError):
    pass


def require(condition: bool, message: str) -> None:
    if not condition:
        raise Refused(message)


def git(repo: Path, *args: str) -> tuple[int, str]:
    done = subprocess.run(('git', '-C', str(repo), *args), capture_output=True,
                          text=True, check=False)
    return done.returncode, done.stdout.strip()


def run_gate(command: Sequence[str], cwd: Path) -> int:
    return subprocess.run(tuple(command), cwd=cwd, check=False).returncode


def check(repo: Path, main: str, head: str, runner: Runner = run_gate,
          gates: Sequence[Sequence[str]] = GATES) -> dict[str, str]:
    """Run every gate on [main, head]; return the receipt or raise Refused."""
    require(all(isinstance(s, str) and OID.fullmatch(s) for s in (main, head)),
            'main and head must be exact 40-hex commits')
    require(bool(gates), 'no gate was selected')
    for name, sha in (('main', main), ('head', head)):
        code, kind = git(repo, 'cat-file', '-t', sha)
        require(code == 0 and kind == 'commit', f'{name} {sha} is not a commit in this clone')
    code, _ = git(repo, 'merge-base', '--is-ancestor', head, main)
    require(code == 1, 'head is already in main (or ancestry is unreadable); nothing to land')
    code, tree = git(repo, 'merge-tree', '--write-tree', '--no-messages', main, head)
    require(code != 1, f'main {main} conflicts with head {head}')
    require(code == 0 and bool(OID.fullmatch(tree)), 'the composition could not be built')
    code, commit = git(repo, *IDENTITY, 'commit-tree', tree, '-p', main, '-p', head,
                       '-m', 'history-sync landing composition')
    require(code == 0 and bool(OID.fullmatch(commit)), 'the composition commit could not be written')
    with tempfile.TemporaryDirectory(prefix='history-sync-landing-') as scratch:
        tree_dir = Path(scratch) / 'composition'
        code, _ = git(repo, 'worktree', 'add', '--quiet', '--detach', str(tree_dir), commit)
        require(code == 0, 'the composition worktree could not be created')
        try:
            for gate in gates:
                status = runner(gate, tree_dir)
                require(type(status) is int and status == 0,
                        f"`{' '.join(gate)}` failed on main {main} merged with head {head}")
        finally:
            git(repo, 'worktree', 'remove', '--force', str(tree_dir))
            git(repo, 'worktree', 'prune')
    return dict(main=main, head=head, tree=tree, gates=str(len(gates)))


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--main', required=True, help='exact live main commit, already fetched')
    p.add_argument('--head', required=True, help='exact qualified PR head, already fetched')
    p.add_argument('--repo', default='.')
    args = p.parse_args(argv)
    try:
        receipt = check(Path(args.repo), args.main, args.head)
    except (Refused, OSError) as error:
        print(f'history-sync landing composition refused: {error}', file=sys.stderr)
        return 1
    print('history-sync landing composition: pass '
          + ' '.join(f'{key}={value}' for key, value in receipt.items()))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
