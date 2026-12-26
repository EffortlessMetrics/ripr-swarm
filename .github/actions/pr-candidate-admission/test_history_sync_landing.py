"""Real-Git controls for the history-sync landing composition check.

The gates are injected: these tests prove which tree is judged, that every
gate must pass and that conflicts and unread identities refuse. They do not
run cargo.
"""
from __future__ import annotations

import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock
from pathlib import Path

from history_sync_landing import (GATE_TIMEOUT_SECONDS, GATES, MAX_AHEAD, Refused, check, guard,
                                  live_tip, main, run_gate)

ENV = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull,
           GIT_AUTHOR_NAME='t', GIT_AUTHOR_EMAIL='t@invalid',
           GIT_COMMITTER_NAME='t', GIT_COMMITTER_EMAIL='t@invalid')


def git(repo, *args):
    return subprocess.run(('git', '-C', str(repo), *args), capture_output=True, text=True,
                          check=True, env=ENV).stdout.strip()


class Repo:
    """main: base -> B0; sync: B0 + an unrelated source history + a repair."""

    def __init__(self, root):
        self.path = Path(root) / 'repo'
        self.path.mkdir()
        git(self.path, 'init', '-q', '-b', 'main')
        self.commit('reveal.rs', 'fn reveal() -> u8 { 1 }\n')
        self.commit('other.txt', 'x\n')
        git(self.path, 'checkout', '-q', '--orphan', 'source')
        git(self.path, 'rm', '-q', '-rf', '.')
        self.commit('source.txt', 'public history\n')
        git(self.path, 'checkout', '-q', '-b', 'sync', 'main')
        git(self.path, 'merge', '-q', '--no-ff', '--allow-unrelated-histories', 'source', '-m', 'sync')
        self.commit('reveal.rs', 'fn reveal() -> u8 { 2 }\n')
        self.head = git(self.path, 'rev-parse', 'HEAD')
        git(self.path, 'checkout', '-q', 'main')

    def commit(self, name, text):
        (self.path / name).write_text(text)
        git(self.path, 'add', name)
        git(self.path, 'commit', '-q', '-m', name)

    def advance_main(self, name, text):
        self.commit(name, text)
        return git(self.path, 'rev-parse', 'main')


class LandingCompositionTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.repo = Repo(self.scratch.name)
        self.seen = []

    def runner(self, failing=None):
        def run(gate, cwd):
            self.seen.append((tuple(gate), {
                'parents': git(cwd, 'rev-list', '--parents', '-n', '1', 'HEAD').split()[1:],
                'renamed': (cwd / 'renamed.txt').exists(),
                'source': (cwd / 'source.txt').read_text(),
                'reveal': (cwd / 'reveal.rs').read_text(),
            }))
            return 1 if tuple(gate) == failing else 0
        return run

    def test_gates_are_compile_goldens_and_architecture(self):
        self.assertEqual(GATES, (('cargo', 'check', '--workspace', '--all-targets'),
                                 ('cargo', 'xtask', 'goldens', 'check'),
                                 ('cargo', 'xtask', 'check-architecture')))

    def test_every_gate_judges_live_main_merged_with_the_head(self):
        tip = self.repo.advance_main('renamed.txt', 'landed after B0\n')
        before = git(self.repo.path, 'for-each-ref') + git(self.repo.path, 'status', '--porcelain')
        receipt = check(self.repo.path, tip, self.repo.head, self.runner())
        self.assertEqual([gate for gate, _ in self.seen], list(GATES))
        for _, view in self.seen:
            # First parent is the live main that landed after B0, second is H;
            # the tree carries main's later file, the source history and H's edit.
            self.assertEqual(view['parents'], [tip, self.repo.head])
            self.assertTrue(view['renamed'])
            self.assertEqual(view['source'], 'public history\n')
            self.assertEqual(view['reveal'], 'fn reveal() -> u8 { 2 }\n')
        self.assertEqual((receipt['main'], receipt['head'], receipt['gates']),
                         (tip, self.repo.head, '3'))
        self.assertEqual(receipt['tree'], git(
            self.repo.path, 'merge-tree', '--write-tree', '--no-messages', tip, self.repo.head))
        # No ref moved, the caller's checkout is untouched, the scratch tree is gone.
        self.assertEqual(before, git(self.repo.path, 'for-each-ref')
                         + git(self.repo.path, 'status', '--porcelain'))
        self.assertEqual(len(git(self.repo.path, 'worktree', 'list').splitlines()), 1)

    def test_each_failing_gate_refuses_and_names_itself(self):
        tip = self.repo.advance_main('renamed.txt', 'landed after B0\n')
        for index, gate in enumerate(GATES):
            self.seen = []
            with self.subTest(gate=gate):
                with self.assertRaisesRegex(Refused, ' '.join(gate) + '` failed on main ' + tip):
                    check(self.repo.path, tip, self.repo.head, self.runner(failing=gate))
                # Later gates do not run, and the scratch tree is still removed.
                self.assertEqual(len(self.seen), index + 1)
                self.assertEqual(len(git(self.repo.path, 'worktree', 'list').splitlines()), 1)

    def test_non_integer_gate_status_refuses(self):
        tip = git(self.repo.path, 'rev-parse', 'main')
        for status in (None, True, '0'):
            with self.subTest(status=status), self.assertRaisesRegex(Refused, 'failed on main'):
                check(self.repo.path, tip, self.repo.head, lambda gate, cwd: status)

    def test_conflicting_main_refuses_before_any_gate(self):
        tip = self.repo.advance_main('reveal.rs', 'fn reveal() -> u8 { 3 }\n')
        with self.assertRaisesRegex(Refused, f'main {tip} conflicts with head'):
            check(self.repo.path, tip, self.repo.head, self.runner())
        self.assertEqual(self.seen, [])

    def test_unknown_or_inexact_identity_refuses(self):
        tip = git(self.repo.path, 'rev-parse', 'main')
        for main, head, reason in (('main', self.repo.head, 'exact 40-hex'),
                                   (tip[:12], self.repo.head, 'exact 40-hex'),
                                   (tip, 'f' * 40, 'head f+ is not a commit'),
                                   ('f' * 40, self.repo.head, 'main f+ is not a commit'),
                                   (tip, git(self.repo.path, 'rev-parse', 'main^{tree}'),
                                    'is not a commit')):
            with self.subTest(main=main, head=head), self.assertRaisesRegex(Refused, reason):
                check(self.repo.path, main, head, self.runner())
        self.assertEqual(self.seen, [])

    def test_head_already_in_main_refuses(self):
        git(self.repo.path, 'merge', '-q', '--no-ff', 'sync', '-m', 'landed')
        tip = git(self.repo.path, 'rev-parse', 'main')
        with self.assertRaisesRegex(Refused, 'already in main'):
            check(self.repo.path, tip, self.repo.head, self.runner())

    def test_a_worktree_that_cannot_be_removed_is_not_a_pass(self):
        tip = git(self.repo.path, 'rev-parse', 'main')

        def lock(gate, cwd):
            # A locked worktree refuses `worktree remove --force` (it needs two).
            git(self.repo.path, 'worktree', 'lock', str(cwd))
            self.locked = cwd
            return 0
        with self.assertRaisesRegex(Refused, 'worktree could not be removed'):
            check(self.repo.path, tip, self.repo.head, lock, gates=GATES[:1])
        git(self.repo.path, 'worktree', 'unlock', str(self.locked))
        git(self.repo.path, 'worktree', 'prune')

    def test_a_failed_gate_is_reported_even_when_removal_also_fails(self):
        tip = git(self.repo.path, 'rev-parse', 'main')

        def lock_and_fail(gate, cwd):
            git(self.repo.path, 'worktree', 'lock', str(cwd))
            self.locked = cwd
            return 1
        with self.assertRaisesRegex(Refused, 'failed on main'):
            check(self.repo.path, tip, self.repo.head, lock_and_fail, gates=GATES[:1])
        git(self.repo.path, 'worktree', 'unlock', str(self.locked))
        git(self.repo.path, 'worktree', 'prune')

    def test_empty_gate_list_refuses(self):
        tip = git(self.repo.path, 'rev-parse', 'main')
        with self.assertRaisesRegex(Refused, 'no gate was selected'):
            check(self.repo.path, tip, self.repo.head, self.runner(), gates=())


class GateRunnerTests(unittest.TestCase):
    def test_default_limit_is_one_hour(self):
        self.assertEqual(GATE_TIMEOUT_SECONDS, 3600)

    def test_exit_status_is_returned(self):
        with tempfile.TemporaryDirectory() as cwd:
            self.assertEqual(run_gate((sys.executable, '-c', 'raise SystemExit(0)'), Path(cwd)), 0)
            self.assertEqual(run_gate((sys.executable, '-c', 'raise SystemExit(7)'), Path(cwd)), 7)

    def test_a_hung_gate_and_its_child_are_stopped_and_fail(self):
        with tempfile.TemporaryDirectory() as cwd:
            marker = Path(cwd) / 'child-survived'
            # The gate starts a child that would write the marker after the limit.
            child = f"import time; time.sleep(1.5); open({str(marker)!r}, 'w').close()"
            hung = ('import subprocess, sys, time; '
                    f'subprocess.Popen([sys.executable, "-c", {child!r}]); time.sleep(60)')
            started = time.monotonic()
            status = run_gate((sys.executable, '-c', hung), Path(cwd), timeout=0.5)
            self.assertEqual(status, 124)
            self.assertLess(time.monotonic() - started, 10)
            time.sleep(2)
            self.assertFalse(marker.exists(), 'the gate child outlived the timeout')

    def test_an_interrupted_caller_stops_the_gate_before_returning(self):
        with tempfile.TemporaryDirectory() as cwd:
            started, marker = Path(cwd) / 'gate-started', Path(cwd) / 'gate-survived'
            gate = (f"import time; open({str(started)!r}, 'w').close(); "
                    f"time.sleep(1.5); open({str(marker)!r}, 'w').close()")
            caller = ('import sys; from pathlib import Path; '
                      'from history_sync_landing import run_gate; '
                      f'run_gate((sys.executable, "-c", {gate!r}), Path({cwd!r}))')
            parent = subprocess.Popen((sys.executable, '-c', caller),
                                      cwd=Path(__file__).resolve().parent,
                                      stderr=subprocess.DEVNULL)
            deadline = time.monotonic() + 20
            while not started.exists() and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertTrue(started.exists(), 'the gate never started')
            # Only the caller is signalled, as Ctrl-C does now that the gate
            # has left the terminal's process group.
            parent.send_signal(signal.SIGINT)
            self.assertNotEqual(parent.wait(timeout=20), 0)
            time.sleep(2)
            self.assertFalse(marker.exists(), 'the gate outlived its interrupted caller')

    def test_native_windows_is_refused(self):
        with tempfile.TemporaryDirectory() as scratch:
            cwd, command = Path(scratch), (sys.executable, '-c', 'pass')
            with unittest.mock.patch('history_sync_landing.os.name', 'nt'), \
                    self.assertRaisesRegex(Refused, 'Linux or WSL only'):
                run_gate(command, cwd)

    def test_a_timed_out_gate_refuses_the_check(self):
        with tempfile.TemporaryDirectory() as scratch:
            repo = Repo(scratch)
            tip = git(repo.path, 'rev-parse', 'main')
            with self.assertRaisesRegex(Refused, 'failed on main'):
                check(repo.path, tip, repo.head,
                      lambda gate, cwd: run_gate((sys.executable, '-c', 'import time; time.sleep(60)'),
                                                 cwd, timeout=0.3),
                      gates=GATES[:1])


class LandingGuardTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.repo = Repo(self.scratch.name)
        self.judged = git(self.repo.path, 'rev-parse', 'main')

    def advance(self, count, name='later.txt'):
        for index in range(count):
            tip = self.repo.advance_main(name, f'{index}\n')
        return tip

    def refuses(self, reason, tip, **kwargs):
        with self.assertRaisesRegex(Refused, reason):
            guard(self.repo.path, self.judged, self.repo.head, tip, **kwargs)

    def test_limit_is_ten_commits(self):
        self.assertEqual(MAX_AHEAD, 10)

    def test_unmoved_main_passes(self):
        self.assertEqual(guard(self.repo.path, self.judged, self.repo.head, self.judged),
                         dict(judged=self.judged, live=self.judged, ahead='0', head=self.repo.head))

    def test_clean_move_within_the_limit_passes_and_reports_the_distance(self):
        tip = self.advance(MAX_AHEAD)
        receipt = guard(self.repo.path, self.judged, self.repo.head, tip)
        self.assertEqual((receipt['live'], receipt['ahead']), (tip, '10'))

    def test_one_commit_past_the_limit_refuses(self):
        self.refuses('is 11 commits past judged main .* \\(limit 10\\)', self.advance(MAX_AHEAD + 1))

    def test_a_lower_limit_binds_and_a_higher_or_invalid_one_is_refused(self):
        tip = self.advance(2)
        self.refuses('is 2 commits past', tip, max_ahead=1)
        self.refuses('is 2 commits past', tip, max_ahead=0)
        for limit in (MAX_AHEAD + 1, -1, True, '10'):
            with self.subTest(limit=limit):
                self.refuses('allowed distance must be 0 to 10', tip, max_ahead=limit)

    def test_conflicting_move_within_the_limit_refuses(self):
        tip = self.repo.advance_main('reveal.rs', 'fn reveal() -> u8 { 3 }\n')
        self.refuses(f'live main {tip} conflicts with head', tip)

    def test_main_that_does_not_contain_the_judged_commit_refuses(self):
        # Diverged: live main was rebuilt from the judged commit's parent.
        git(self.repo.path, 'checkout', '-q', '-B', 'main', self.judged + '~1')
        diverged = self.repo.advance_main('other2.txt', 'z\n')
        self.refuses('is not an ancestor of live main', diverged)
        # Behind: live main is an ancestor of the judged commit.
        self.refuses('is not an ancestor of live main', git(self.repo.path, 'rev-parse', self.judged + '~1'))

    def test_head_already_landed_refuses(self):
        git(self.repo.path, 'merge', '-q', '--no-ff', 'sync', '-m', 'landed')
        self.refuses('already in live main', git(self.repo.path, 'rev-parse', 'main'))

    def test_unknown_or_inexact_identity_refuses(self):
        self.refuses('exact 40-hex', 'main')
        self.refuses('live tip f+ is not a commit', 'f' * 40)
        with self.assertRaisesRegex(Refused, 'head f+ is not a commit'):
            guard(self.repo.path, self.judged, 'f' * 40, self.judged)

    def test_cli_guard_reads_live_main_from_the_remote(self):
        # The operator's clone still has main at the judged commit; the remote moved.
        remote = Path(self.scratch.name) / 'remote.git'
        git(self.repo.path, 'clone', '-q', '--bare', str(self.repo.path), str(remote))
        git(self.repo.path, 'remote', 'add', 'origin', str(remote))
        work = Path(self.scratch.name) / 'pusher'
        git(self.repo.path, 'clone', '-q', str(remote), str(work))
        (work / 'later.txt').write_text('landed\n')
        git(work, 'add', 'later.txt')
        git(work, 'commit', '-q', '-m', 'later')
        git(work, 'push', '-q', 'origin', 'HEAD:main')
        tip = git(work, 'rev-parse', 'HEAD')
        self.assertEqual(live_tip(self.repo.path, 'origin'), tip)
        args = ['guard', '--repo', str(self.repo.path), '--main', self.judged, '--head', self.repo.head]
        self.assertEqual(main(args), 0)
        (work / 'reveal.rs').write_text('fn reveal() -> u8 { 3 }\n')
        git(work, 'add', 'reveal.rs')
        git(work, 'commit', '-q', '-m', 'conflict')
        git(work, 'push', '-q', 'origin', 'HEAD:main')
        self.assertEqual(main(args), 1)
        self.assertEqual(main(args + ['--remote', 'missing']), 1)



if __name__ == '__main__':
    unittest.main()
