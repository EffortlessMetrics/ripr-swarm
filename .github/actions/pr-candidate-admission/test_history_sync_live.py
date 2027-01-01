"""Controlled readback tests for the history-sync continuity witness.

The canonical ancestry validator is injected here; these tests prove continuity,
not the GitHub transport, canonical validator, or atomic protection enforcement.
"""
from __future__ import annotations

from copy import deepcopy
import unittest

from history_sync_live import Refused, fingerprint, snapshot

REPO = 'EffortlessMetrics/ripr-swarm'
ROOT = 'repos/' + REPO
HEAD, BASE, GROUP, TREE, SOURCE_SHA = (char * 40 for char in 'abcde')
LATER, OTHER, OLDER = '1' * 40, '2' * 40, '3' * 40
SOURCE = 'EffortlessMetrics/ripr@' + SOURCE_SHA
PR = ROOT + '/pulls/42'
REF = ROOT + '/git/ref/heads/main'
EVENTS = ROOT + '/issues/42/events?per_page=100'
ROLE = ROOT + '/collaborators/owner/permission'
COMMIT = ROOT + '/git/commits/' + GROUP


def compare(tip):
    return f'{ROOT}/compare/{BASE}...{tip}?per_page=1'


def relation(status, merge_base=BASE):
    return {'status': status, 'base_commit': {'sha': BASE},
            'merge_base_commit': {'sha': merge_base}}


class Fixture:
    def __init__(self):
        self.rows = {
            PR: {'number': 42, 'state': 'open', 'draft': False, 'body': 'declared inputs',
                 'head': {'sha': HEAD, 'repo': {'full_name': REPO}},
                 'base': {'sha': BASE, 'ref': 'main', 'repo': {'full_name': REPO}},
                 'merge_commit_sha': GROUP,
                 'labels': [{'name': 'history-sync'}, {'name': 'merge-ready'}]},
            REF: {'object': {'sha': BASE}},
            EVENTS: [{'id': 11, 'created_at': '2026-11-03T01:00:00Z', 'event': 'labeled',
                      'label': {'name': 'history-sync'}, 'actor': {'login': 'owner'}}],
            ROLE: {'role_name': 'maintain'},
            COMMIT: {'sha': GROUP, 'parents': [{'sha': BASE}, {'sha': HEAD}],
                     'tree': {'sha': TREE}},
        }
        self.verdict = {'status': 'validated', 'source': 'EffortlessMetrics/ripr',
                        'source_sha': SOURCE_SHA, 'destination_base': BASE}
        self.reads = {}
        self.after = {}
        self.record_events = True

    def api(self, path, **kwargs):
        self.reads[path] = self.reads.get(path, 0) + 1
        value = self.after.get(path) if self.reads[path] > 1 and path in self.after else self.rows.get(path)
        return deepcopy(value)

    def validate(self, current, repository, event, base, api):
        assert (repository, event, base) == (REPO, 'pull_request', BASE)
        if self.record_events:
            api(EVENTS, paginate=True)
        api(ROLE)
        return deepcopy(self.verdict)

    def observe(self, **kwargs):
        args = dict(repository=REPO, number=42, head=HEAD, base=BASE,
                    integration=GROUP, source=SOURCE, destination_base=BASE)
        args.update(kwargs)
        return snapshot(self.api, self.validate, **args)


class ContinuityTests(unittest.TestCase):
    def setUp(self):
        self.f = Fixture()

    def refuses(self, reason):
        with self.assertRaisesRegex(Refused, reason):
            self.f.observe()

    def test_complete_subject_has_stable_fingerprint(self):
        first = self.f.observe()
        self.assertEqual(first['head'], HEAD)
        self.assertEqual(first['integration'], GROUP)
        self.assertEqual(first['tree'], TREE)
        self.assertEqual(first['label_event'], 11)
        self.assertEqual(first['role'], 'maintain')
        self.assertEqual(fingerprint(first), fingerprint(self.f.observe()))

    def test_moved_head_refuses(self):
        self.f.rows[PR]['head']['sha'] = 'f' * 40
        self.refuses('live PR no longer')

    def test_draft_refuses(self):
        self.f.rows[PR]['draft'] = True
        self.refuses('live PR no longer')

    def test_fork_refuses(self):
        self.f.rows[PR]['head']['repo']['full_name'] = 'elsewhere/fork'
        self.refuses('live PR no longer')

    def test_changed_pr_base_refuses(self):
        for recorded in ('f' * 40, None, 'abc'):
            self.f = Fixture()
            self.f.rows[PR]['base']['sha'] = recorded
            with self.subTest(recorded=recorded):
                self.refuses('recorded PR base is not contained')

    def record_base(self, status='ahead', merge_base=OLDER):
        self.f.rows[PR]['base']['sha'] = OLDER
        self.f.rows[f'{ROOT}/compare/{OLDER}...{BASE}?per_page=1'] = {
            'status': status, 'base_commit': {'sha': OLDER},
            'merge_base_commit': {'sha': merge_base}}

    def test_merge_built_on_a_later_main_than_the_recorded_base_is_accepted(self):
        # Run 52021824212: push recorded 9be0932465, G was built on e415f5a192,
        # and the live merge was rebuilt again on c5b6560ab3 during the read.
        expected = fingerprint(self.f.observe())
        self.f = Fixture()
        self.record_base()
        self.recompose()
        self.assertEqual(fingerprint(self.f.observe()), expected)

    def test_recorded_base_the_admitted_base_lacks_refuses(self):
        for status, merge_base in (('diverged', OTHER), ('behind', BASE),
                                   ('identical', OLDER), ('ahead', OTHER)):
            self.f = Fixture()
            self.record_base(status, merge_base)
            with self.subTest(status=status):
                self.refuses('recorded PR base is not contained')

    def test_older_recorded_base_does_not_license_other_parents(self):
        # The recorded base must not stand in for B in G itself.
        self.record_base()
        self.f.rows[COMMIT]['parents'][0]['sha'] = OLDER
        self.refuses('integration parents differ')

    def test_older_recorded_base_does_not_license_a_base_off_main(self):
        self.record_base()
        self.f.rows[REF]['object']['sha'] = LATER
        self.f.rows[compare(LATER)] = relation('diverged', OLDER)
        self.refuses('admitted base is not an ancestor of live main')

    def test_recorded_base_changing_during_readback_refuses(self):
        self.f.after[PR] = deepcopy(self.f.rows[PR])
        self.f.after[PR]['base']['sha'] = OTHER
        self.refuses('subject moved while reading')

    def test_other_base_branch_refuses(self):
        self.f.rows[PR]['base']['ref'] = 'release'
        self.refuses('live PR no longer')

    def recompose(self, onto=LATER, head=HEAD, status='ahead'):
        live = 'f' * 40
        self.f.rows[PR]['merge_commit_sha'] = live
        self.f.rows[f'{ROOT}/git/commits/{live}'] = {
            'sha': live, 'parents': [{'sha': onto}, {'sha': head}]}
        self.f.rows[REF]['object']['sha'] = LATER
        self.f.rows[compare(LATER)] = relation(status)

    def test_unread_recomposed_merge_refuses(self):
        for live in ('f' * 40, None, 'abc'):
            self.f = Fixture()
            self.f.rows[PR]['merge_commit_sha'] = live
            with self.subTest(live=live):
                self.refuses('live merge commit is not H')

    def test_head_recomposed_on_a_later_main_keeps_the_same_witness(self):
        initial = fingerprint(self.f.observe())
        self.f = Fixture()
        self.recompose()
        recomposed = self.f.observe()
        self.assertEqual(recomposed['integration'], GROUP)
        self.assertEqual(initial, fingerprint(recomposed))

    def test_recomposed_merge_of_another_head_refuses(self):
        self.recompose(head=OTHER)
        self.refuses('live merge commit is not H')

    def test_merge_recomposed_off_the_admitted_base_refuses(self):
        self.recompose(status='diverged')
        self.refuses('live merge commit is not H')

    def test_merge_recomposed_on_a_commit_main_lacks_refuses(self):
        self.recompose(onto=OTHER)
        self.f.rows[compare(OTHER)] = relation('ahead')
        self.refuses('live merge commit is not H')

    def test_merge_recomposed_on_main_older_than_the_admitted_base_refuses(self):
        self.recompose(onto=OLDER)
        self.f.rows[compare(OLDER)] = relation('behind', OLDER)
        self.refuses('live merge commit is not H')

    def test_recomposed_merge_with_wrong_shape_refuses(self):
        live = 'f' * 40
        for parents in ([HEAD, LATER], [LATER], [LATER, HEAD, OTHER], [], None):
            self.f = Fixture()
            self.recompose()
            self.f.rows[f'{ROOT}/git/commits/{live}']['parents'] = (
                parents and [{'sha': sha} for sha in parents])
            with self.subTest(parents=parents):
                self.refuses('live merge commit is not H')

    def test_recomposed_merge_read_as_another_commit_refuses(self):
        self.recompose()
        self.f.rows[f'{ROOT}/git/commits/{"f" * 40}']['sha'] = OTHER
        self.refuses('live merge commit is not H')

    def test_merge_recomposed_during_the_read_on_another_head_refuses(self):
        self.recompose(head=OTHER)
        moved = self.f.rows[PR]
        self.f.after[PR] = moved
        self.f.rows[PR] = dict(moved, merge_commit_sha=GROUP)
        self.refuses('subject moved while reading')

    def test_missing_either_label_refuses(self):
        for removed in ('history-sync', 'merge-ready'):
            self.f = Fixture()
            self.f.rows[PR]['labels'] = [row for row in self.f.rows[PR]['labels'] if row['name'] != removed]
            with self.subTest(removed=removed):
                self.refuses('live PR no longer')

    def test_main_that_advanced_past_the_base_keeps_the_same_witness(self):
        initial = fingerprint(self.f.observe())
        self.f = Fixture()
        self.f.rows[REF]['object']['sha'] = LATER
        self.f.rows[compare(LATER)] = relation('ahead')
        advanced = self.f.observe()
        self.assertEqual(advanced['base'], BASE)
        self.assertEqual(self.f.reads[compare(LATER)], 2)
        self.assertEqual(initial, fingerprint(advanced))

    def test_main_that_does_not_contain_the_base_refuses(self):
        # diverged: main was rewritten off B. behind: main sits before B.
        # identical/ahead with a foreign merge base or base commit: the reply
        # does not describe B. None: the comparison was unreadable.
        rows = [relation('diverged', OTHER), relation('behind', LATER), relation('identical'),
                relation('ahead', OTHER), dict(relation('ahead'), base_commit={'sha': OTHER}),
                {'status': 'ahead'}, None]
        for row in rows:
            self.f = Fixture()
            self.f.rows[REF]['object']['sha'] = LATER
            self.f.rows[compare(LATER)] = row
            with self.subTest(row=row):
                self.refuses('admitted base is not an ancestor of live main')

    def test_unreadable_main_refuses(self):
        for row in (None, {}, {'object': {'sha': 'abc'}}):
            self.f = Fixture()
            self.f.rows[REF] = row
            with self.subTest(row=row):
                self.refuses('admitted base is not an ancestor of live main')

    def test_pr_base_that_follows_main_refuses(self):
        # The recorded base may lag B; it may not move past B, even to a later
        # tip that main does contain.
        self.f.rows[REF]['object']['sha'] = LATER
        self.f.rows[compare(LATER)] = relation('ahead')
        self.f.rows[PR]['base']['sha'] = LATER
        self.refuses('recorded PR base is not contained')

    def test_parents_on_the_later_main_refuse(self):
        self.f.rows[REF]['object']['sha'] = LATER
        self.f.rows[compare(LATER)] = relation('ahead')
        self.f.rows[COMMIT]['parents'][0]['sha'] = LATER
        self.refuses('integration parents differ')

    def test_canonical_rejection_refuses(self):
        self.f.verdict['status'] = 'rejected'
        self.refuses('canonical history-sync admission no longer')

    def test_changed_declared_source_refuses(self):
        self.f.verdict['source_sha'] = 'f' * 40
        self.refuses('source declaration changed')

    def test_changed_declared_destination_refuses(self):
        self.f.verdict['destination_base'] = 'f' * 40
        self.refuses('source declaration changed')

    def test_unobserved_event_refuses(self):
        self.f.record_events = False
        self.refuses('authorized label event was not observed')

    def test_removed_label_event_refuses_even_if_label_list_is_stale(self):
        self.f.rows[EVENTS].append({'id': 12, 'created_at': '2026-11-03T02:00:00Z',
                                  'event': 'unlabeled', 'label': {'name': 'history-sync'},
                                  'actor': {'login': 'owner'}})
        self.refuses('authorization was withdrawn')

    def test_reapplied_authorized_label_changes_witness(self):
        initial = fingerprint(self.f.observe())
        self.f.rows[EVENTS][0]['id'] = 12
        self.assertNotEqual(initial, fingerprint(self.f.observe()))

    def test_changed_actor_role_is_not_accepted(self):
        self.f.rows[ROLE]['role_name'] = 'write'
        self.refuses('authorizing actor no longer')

    def test_same_head_changed_authorization_is_visible(self):
        initial = fingerprint(self.f.observe())
        self.f.rows[ROLE]['role_name'] = 'admin'
        self.assertNotEqual(initial, fingerprint(self.f.observe()))

    def test_missing_event_identity_refuses(self):
        self.f.rows[EVENTS][0].pop('id')
        self.refuses('authorized label event identity is invalid')

    def test_wrong_commit_resource_refuses(self):
        self.f.rows[COMMIT]['sha'] = 'f' * 40
        self.refuses('integration parents differ')

    def test_reversed_parents_refuse(self):
        self.f.rows[COMMIT]['parents'].reverse()
        self.refuses('integration parents differ')

    def test_extra_parent_refuses(self):
        self.f.rows[COMMIT]['parents'].append({'sha': 'f' * 40})
        self.refuses('integration parents differ')

    def test_missing_tree_refuses(self):
        self.f.rows[COMMIT]['tree'] = {}
        self.refuses('integration tree is unavailable')

    def test_changed_body_during_readback_refuses(self):
        self.f.after[PR] = deepcopy(self.f.rows[PR])
        self.f.after[PR]['body'] = 'other controls'
        self.refuses('subject moved while reading')

    def test_identity_changing_during_readback_refuses(self):
        def move_head(pr): pr['head']['sha'] = OTHER
        def drop_request(pr): pr['labels'].pop()
        def drop_sync(pr): pr['labels'].pop(0)
        def close(pr): pr['state'] = 'closed'
        for change in (move_head, drop_request, drop_sync, close):
            self.f = Fixture()
            self.f.after[PR] = deepcopy(self.f.rows[PR])
            change(self.f.after[PR])
            with self.subTest(change=change.__name__):
                self.refuses('subject moved while reading')

    def test_main_advancing_during_readback_is_accepted(self):
        self.f.after[REF] = {'object': {'sha': LATER}}
        self.f.rows[compare(LATER)] = relation('ahead')
        self.assertEqual(self.f.observe()['base'], BASE)

    def test_main_leaving_the_base_during_readback_refuses(self):
        self.f.after[REF] = {'object': {'sha': OTHER}}
        self.f.rows[compare(OTHER)] = relation('diverged', LATER)
        self.refuses('subject moved while reading')

    def test_unreadable_live_pr_refuses(self):
        self.f.rows[PR] = None
        self.refuses('live PR no longer')

    def test_boolean_pr_identity_is_invalid(self):
        with self.assertRaisesRegex(Refused, 'invalid repository or PR identity'):
            self.f.observe(number=True)

    def test_short_commit_identity_is_invalid(self):
        with self.assertRaisesRegex(Refused, 'invalid exact commit identity'):
            self.f.observe(integration='abc')


if __name__ == '__main__':
    unittest.main()
