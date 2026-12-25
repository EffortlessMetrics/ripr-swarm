"""Check the composition a history-sync landing will actually create.

The hosted run qualifies G = [B0, H]. A landing merges H onto live main M,
which may be any number of commits past B0. A commit on main after B0 can merge
textually clean against H and still break it (a renamed symbol, a golden shift,
an architecture rule). This helper builds [M, H] in a scratch worktree, without
moving any ref or touching the caller's checkout, and runs the compile, golden
and architecture gates there. Any conflict, unread identity or failed gate
refuses.

It is a local pre-landing check for the operator, not hosted proof, a merge or
a lease on main: the receipt names the exact M it judged.
It runs on Linux or WSL only: each gate gets its own process group, which
native Windows does not provide, and the check refuses there.

The check outlasts the interval between landings on a busy main, so `guard`
is the read made immediately before the merge. It passes when live main is
still M, or when M is an ancestor of live main, live main is at most
MAX_AHEAD commits past M and still merges with H without conflict. Those
later commits were not compiled with H: the bound limits that exposure, it
does not remove it.
"""
from __future__ import annotations

import argparse
import os
import re
import signal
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
MAX_AHEAD = 10
# One gate may run this long. A cold single-job workspace check took about 25
# minutes; a hung gate must refuse instead of holding the landing open.
GATE_TIMEOUT_SECONDS = 3600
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


def stop_group(child: subprocess.Popen) -> None:
    try:
        os.killpg(child.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    child.wait()


def run_gate(command: Sequence[str], cwd: Path,
             timeout: float = GATE_TIMEOUT_SECONDS) -> int:
    """Run one gate in its own process group (POSIX only).

    The group is outside the terminal's foreground group, so Ctrl-C reaches
    only this process. Every exit from the wait other than the gate's own
    status therefore kills the group first: a timeout fails with 124, and an
    interrupt or any other exception is re-raised once the gate is gone, so
    the caller never removes the worktree under a running gate.
    """
    require(os.name == 'posix', 'the landing check runs on Linux or WSL only')
    child = subprocess.Popen(tuple(command), cwd=cwd, start_new_session=True)
    try:
        return child.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        stop_group(child)
        print(f"`{' '.join(command)}` exceeded {timeout:g}s and was stopped", file=sys.stderr)
        return 124
    except BaseException:
        stop_group(child)
        raise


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
            removed, _ = git(repo, 'worktree', 'remove', '--force', str(tree_dir))
            pruned, _ = git(repo, 'worktree', 'prune')
        # Reached only when every gate passed: a gate refusal above is the
        # reason that is reported. A scratch tree left registered is not a pass.
        require(removed == 0 and pruned == 0 and not tree_dir.exists(),
                'the composition worktree could not be removed; '
                'run `git worktree prune` and repeat the check')
    return dict(main=main, head=head, tree=tree, gates=str(len(gates)))


def guard(repo: Path, main: str, head: str, tip: str,
          max_ahead: int = MAX_AHEAD) -> dict[str, str]:
    """Whether a check that judged [main, head] still covers live main `tip`."""
    require(all(isinstance(s, str) and OID.fullmatch(s) for s in (main, head, tip)),
            'main, head and the live tip must be exact 40-hex commits')
    require(type(max_ahead) is int and 0 <= max_ahead <= MAX_AHEAD,
            f'the allowed distance must be 0 to {MAX_AHEAD} commits')
    for name, sha in (('main', main), ('head', head), ('live tip', tip)):
        code, kind = git(repo, 'cat-file', '-t', sha)
        require(code == 0 and kind == 'commit', f'{name} {sha} is not a commit in this clone')
    ahead = 0
    if tip != main:
        code, _ = git(repo, 'merge-base', '--is-ancestor', main, tip)
        require(code == 0, f'judged main {main} is not an ancestor of live main {tip}; '
                           'run the composition check again on the live tip')
        code, count = git(repo, 'rev-list', '--count', f'{main}..{tip}')
        require(code == 0 and count.isdigit(), 'the distance to live main could not be read')
        ahead = int(count)
        require(1 <= ahead <= max_ahead,
                f'live main {tip} is {ahead} commits past judged main {main} '
                f'(limit {max_ahead}); run the composition check again on the live tip')
    code, _ = git(repo, 'merge-base', '--is-ancestor', head, tip)
    require(code == 1, 'head is already in live main (or ancestry is unreadable); nothing to land')
    code, tree = git(repo, 'merge-tree', '--write-tree', '--no-messages', tip, head)
    require(code != 1, f'live main {tip} conflicts with head {head}')
    require(code == 0 and bool(OID.fullmatch(tree)), 'the live composition could not be built')
    return dict(judged=main, live=tip, ahead=str(ahead), head=head)


def live_tip(repo: Path, remote: str) -> str:
    code, _ = git(repo, 'fetch', '--quiet', '--no-tags', remote, 'refs/heads/main')
    require(code == 0, f'live main could not be fetched from {remote}')
    code, tip = git(repo, 'rev-parse', '--verify', '--quiet', 'FETCH_HEAD^{commit}')
    require(code == 0 and bool(OID.fullmatch(tip)), 'the fetched live main could not be read')
    return tip


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('mode', nargs='?', choices=('check', 'guard'), default='check',
                   help='check: run the gates on [main, head]. guard: confirm, right '
                        'before the merge, that a passed check still covers live main')
    p.add_argument('--main', required=True, help='exact main commit the check judges or judged')
    p.add_argument('--head', required=True, help='exact qualified PR head, already fetched')
    p.add_argument('--repo', default='.')
    p.add_argument('--remote', default='origin', help='guard: where live main is fetched from')
    args = p.parse_args(argv)
    label = 'composition' if args.mode == 'check' else 'guard'
    try:
        repo = Path(args.repo)
        if args.mode == 'check':
            receipt = check(repo, args.main, args.head)
        else:
            receipt = guard(repo, args.main, args.head, live_tip(repo, args.remote))
    except (Refused, OSError) as error:
        print(f'history-sync landing {label} refused: {error}', file=sys.stderr)
        return 1
    print(f'history-sync landing {label}: pass '
          + ' '.join(f'{key}={value}' for key, value in receipt.items()))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
