"""Real-Git controls for the history-sync landing composition check.

The gates are injected: these tests prove which tree is judged, that every
gate must pass and that conflicts and unread identities refuse. They do not
run cargo.
"""
from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from history_sync_landing import GATES, Refused, check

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

    def test_empty_gate_list_refuses(self):
        tip = git(self.repo.path, 'rev-parse', 'main')
        with self.assertRaisesRegex(Refused, 'no gate was selected'):
            check(self.repo.path, tip, self.repo.head, self.runner(), gates=())


if __name__ == '__main__':
    unittest.main()
