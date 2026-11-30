"""Full-history dispatch controls: real validators, literal shells and Git objects.

The native API is a closed fixture. These controls create no hosted proof,
workflow request, merge authority, seed or release observation.
"""
from __future__ import annotations

from copy import deepcopy
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import candidate_admission as admission
import history_sync_live as live
import test_explicit_pr_dispatch as ordinary
import test_history_sync_scope as controls

REPO, H, B = ordinary.REPOSITORY, ordinary.HEAD, ordinary.BASE
P, T, S, D = (char * 40 for char in 'cdef')
ROOT = 'repos/' + REPO
PR_PATH, MAIN = ROOT + '/pulls/10', ROOT + '/git/ref/heads/main'
MERGE_REF, COMMIT = ROOT + '/git/ref/pull/10/merge', ROOT + '/git/commits/' + P
EVENTS, ROLE = ROOT + '/issues/10/events?per_page=100', ROOT + '/collaborators/owner/permission'


class NativeHistory(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='ripr-explicit-history-')
        self.addCleanup(self.temp.cleanup)
        self.payload_path = Path(self.temp.name) / 'event.json'
        self.payload = dict(inputs=dict(mode='history-sync', pr_number='10', expected_head=H),
                            repository=dict(full_name=REPO, node_id='R_fixture'))
        self.env = dict(GITHUB_ACTIONS='true', GITHUB_EVENT_NAME='workflow_dispatch',
                        GITHUB_EVENT_PATH=str(self.payload_path), GITHUB_REPOSITORY=REPO,
                        GITHUB_SHA=H, GITHUB_WORKFLOW_SHA=H, GITHUB_REF='refs/heads/fixture',
                        GITHUB_WORKFLOW_REF=f'{REPO}/.github/workflows/routed-rust.yml@refs/heads/fixture')
        self.write_payload()
        pr = deepcopy(ordinary.PR)
        pr.update(node_id='PR_fixture', merge_commit_sha=P,
                  body=f'History-sync source: EffortlessMetrics/ripr@{S}\nHistory-sync destination base: {D}')
        pr['labels'].append(dict(name='history-sync'))
        for side in ('head', 'base'):
            pr[side]['repo']['node_id'] = 'R_fixture'
        self.rows = {
            PR_PATH: pr, MAIN: {'object': {'sha': B}},
            MERGE_REF: {'ref': 'refs/pull/10/merge', 'object': {'type': 'commit', 'sha': P}},
            COMMIT: {'sha': P, 'tree': {'sha': T}, 'parents': [{'sha': B}, {'sha': H}]},
            EVENTS: [{'id': 11, 'created_at': '2026-11-01T00:00:00Z', 'event': 'labeled',
                      'label': {'name': 'history-sync'}, 'actor': {'login': 'owner'}}],
            ROLE: {'role_name': 'maintain'}, 'repos/EffortlessMetrics/ripr': {'default_branch': 'main'},
        }
        for repo, older, newer in [('EffortlessMetrics/ripr', S, 'main'), (REPO, S, H), (REPO, D, H), (REPO, D, B)]:
            self.rows[f'repos/{repo}/compare/{older}...{newer}?per_page=1'] = {
                'base_commit': {'sha': older}, 'merge_base_commit': {'sha': older}, 'status': 'ahead'}
        self.rows[f'{ROOT}/compare/{S}...{D}?per_page=1'] = {
            'base_commit': {'sha': S}, 'merge_base_commit': {'sha': '1' * 40}, 'status': 'diverged'}

    def write_payload(self):
        self.payload_path.write_text(json.dumps(self.payload), encoding='utf-8')

    def api(self, path, **_):
        return deepcopy(self.rows.get(path))

    def witness(self):
        return live.snapshot(self.api, admission.history_sync_check, REPO, 10, H, B, '',
                             f'EffortlessMetrics/ripr@{S}', D, request_kind='history-sync',
                             request=admission.history_sync_native_request(self.env))

    def subject_env(self, subject=None):
        subject = live.qualification_subject(self.witness()) if subject is None else subject
        raw = live.canonical(subject)
        return self.env | {'RIPR_QUALIFICATION_SUBJECT_JSON': raw,
                           'RIPR_QUALIFICATION_SUBJECT_IDENTITY': hashlib.sha256(raw.encode()).hexdigest()}

    def verify(self, env=None):
        expected = {('rev-parse', 'HEAD^{commit}'): P, ('rev-parse', 'HEAD^{tree}'): T,
                    ('show', '-s', '--format=%P', 'HEAD'): B + ' ' + H}
        return live.verify_subject(self.subject_env() if env is None else env, lambda *args: expected[args])

    def test_real_canonical_validator_and_native_merge_ref_bind_the_subject(self):
        observed = self.witness()
        self.assertEqual((observed['head'], observed['base'], observed['integration'], observed['tree']), (H, B, P, T))
        self.assertEqual((observed['source'], observed['destination_base'], observed['label_actor']),
                         (f'EffortlessMetrics/ripr@{S}', D, 'owner'))
        self.assertEqual(self.verify()['parents'], [B, H])
        self.assertEqual(admission.history_sync_check(self.rows[PR_PATH], REPO, 'workflow_dispatch', B, self.api)['status'], 'rejected')

    def test_native_identity_cannot_be_replaced_by_mode_or_subject_inputs(self):
        for key, value in [('GITHUB_ACTIONS', ''), ('GITHUB_EVENT_NAME', 'pull_request'),
                           ('GITHUB_EVENT_PATH', ''),
                           ('GITHUB_SHA', B), ('GITHUB_WORKFLOW_SHA', B), ('GITHUB_REF', 'refs/heads/main'),
                           ('GITHUB_REF', 'refs/tags/fixture'), ('GITHUB_REPOSITORY', 'elsewhere/fork'),
                           ('GITHUB_WORKFLOW_REF', 'elsewhere/other.yml@refs/heads/fixture')]:
            with self.subTest(key=key, value=value):
                self.assertIsNone(admission.history_sync_native_request(self.env | {key: value}))
        for key, value in [('mode', 'pr-admission'), ('pr_number', '010'), ('pr_number', 10),
                           ('expected_head', B), ('expected_head', None)]:
            original = deepcopy(self.payload)
            self.payload['inputs'][key] = value
            self.write_payload()
            with self.subTest(key=key, value=value):
                self.assertIsNone(admission.history_sync_native_request(self.env))
            self.payload = original
        self.payload['repository']['node_id'] = ''
        self.write_payload()
        self.assertIsNone(admission.history_sync_native_request(self.env))

    def test_live_authority_ancestry_and_native_composition_each_remain_required(self):
        cases = [(PR_PATH, lambda x: x['labels'].pop()), (ROLE, lambda x: x.update(role_name='write')),
                 (EVENTS, lambda x: x[0].update(event='unlabeled')), (MAIN, lambda x: x['object'].update(sha=H)),
                 (MERGE_REF, lambda x: x['object'].update(sha=H)), (MERGE_REF, lambda x: x.update(ref='refs/heads/fixture')),
                 (COMMIT, lambda x: x['parents'].reverse()), (COMMIT, lambda x: x['parents'].append({'sha': S})),
                 (PR_PATH, lambda x: x['head'].update(ref='other')), (PR_PATH, lambda x: x.update(draft=True)),
                 (PR_PATH, lambda x: x['base']['repo'].update(node_id='other')),
                 (f'{ROOT}/compare/{S}...{D}?per_page=1', lambda x: x.update(status='ahead', merge_base_commit={'sha': S}))]
        for path, mutate in cases:
            original = deepcopy(self.rows[path])
            mutate(self.rows[path])
            with self.subTest(path=path):
                with self.assertRaises(live.Refused):
                    self.witness()
            self.rows[path] = original
        for path in (MERGE_REF, ROLE, f'{ROOT}/compare/{D}...{B}?per_page=1'):
            original = self.rows.pop(path)
            with self.subTest(unread=path):
                with self.assertRaises(live.Refused):
                    self.witness()
            self.rows[path] = original

    def test_missing_partial_noncanonical_or_foreign_subject_refuses(self):
        good = self.subject_env()
        for key in ('RIPR_QUALIFICATION_SUBJECT_JSON', 'RIPR_QUALIFICATION_SUBJECT_IDENTITY'):
            with self.subTest(key=key), self.assertRaises(live.Refused):
                self.verify(good | {key: ''})
        with self.assertRaises(live.Refused):
            self.verify(self.env)
        with self.assertRaises(live.Refused):
            self.verify({key: value for key, value in self.env.items() if key != 'GITHUB_EVENT_PATH'})
        subject = json.loads(good['RIPR_QUALIFICATION_SUBJECT_JSON'])
        for key, value in [('base', H), ('head', B), ('merge', H), ('tree', H), ('parents', [H, B]),
                           ('pr_number', True), ('repository_id', 'other'), ('request_kind', 'pr-admission'),
                           ('request_ref', 'refs/heads/other'), ('workflow_generation', B), ('version', 3)]:
            with self.subTest(key=key), self.assertRaises(live.Refused):
                self.verify(self.subject_env(subject | {key: value}))
        for raw in (json.dumps(subject, indent=2), good['RIPR_QUALIFICATION_SUBJECT_JSON'] + '\n',
                    good['RIPR_QUALIFICATION_SUBJECT_JSON'].replace('{', '{"version":2,', 1)):
            with self.subTest(raw=raw), self.assertRaises(live.Refused):
                self.verify(good | {'RIPR_QUALIFICATION_SUBJECT_JSON': raw,
                                    'RIPR_QUALIFICATION_SUBJECT_IDENTITY': hashlib.sha256(raw.encode()).hexdigest()})

    def test_unicode_branch_canonical_bytes_match_jq(self):
        branch = 'fixture-λ'
        self.env.update(GITHUB_REF='refs/heads/' + branch,
                        GITHUB_WORKFLOW_REF=f'{REPO}/.github/workflows/routed-rust.yml@refs/heads/{branch}')
        self.rows[PR_PATH]['head']['ref'] = branch
        env = self.subject_env()
        raw = env['RIPR_QUALIFICATION_SUBJECT_JSON']
        jq = subprocess.run(['jq', '-cS', '.'], input=raw, text=True, capture_output=True, check=True)
        self.assertEqual(jq.stdout, raw + '\n')
        self.assertEqual(self.verify(env)['request_ref'], 'refs/heads/' + branch)

    def test_real_git_checkout_h_cannot_substitute_for_p(self):
        root = Path(self.temp.name) / 'git'
        root.mkdir()
        env = {'PATH': os.environ['PATH'], 'GIT_AUTHOR_NAME': 'fixture', 'GIT_AUTHOR_EMAIL': 'fixture@invalid',
               'GIT_COMMITTER_NAME': 'fixture', 'GIT_COMMITTER_EMAIL': 'fixture@invalid'}
        def git(*args, input=None):
            return subprocess.check_output(['git', *args], cwd=root, env=env, input=input, stderr=subprocess.DEVNULL).decode().strip()
        git('init', '-q')
        tree = git('hash-object', '-t', 'tree', '--stdin', input=b'')
        base = git('commit-tree', tree, '-m', 'base')
        head = git('commit-tree', tree, '-p', base, '-m', 'head')
        merge = git('commit-tree', tree, '-p', base, '-p', head, '-m', 'native fixture')
        subject = live.qualification_subject(self.witness()) | dict(head=head, base=base, merge=merge, tree=tree,
                                                                    parents=[base, head], workflow_generation=head)
        self.env.update(GITHUB_SHA=head, GITHUB_WORKFLOW_SHA=head)
        self.payload['inputs']['expected_head'] = head
        self.write_payload()
        native = self.subject_env(subject)
        git('checkout', '--detach', '-q', merge)
        self.assertEqual(live.verify_subject(native, git)['merge'], merge)
        git('checkout', '--detach', '-q', head)
        with self.assertRaisesRegex(live.Refused, 'consumer checkout'):
            live.verify_subject(native, git)

    def test_terminal_real_helper_requires_same_witness_and_frozen_subject(self):
        digest = live.fingerprint(self.witness())
        argv = ['--repository', REPO, '--pr', '10', '--head', H, '--base', B, '--integration', P,
                '--source', f'EffortlessMetrics/ripr@{S}', '--destination-base', D,
                '--request-kind', 'history-sync', '--expect-digest', digest]
        def run(env):
            with patch.dict(os.environ, env, clear=True), patch.object(admission, 'gh_api_json', self.api), \
                    contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                return live.main(argv)
        env = self.subject_env()
        self.assertEqual(run(env), 0)
        self.assertNotEqual(run(self.env), 0)
        self.assertNotEqual(run(env | {'RIPR_QUALIFICATION_SUBJECT_IDENTITY': '0' * 64}), 0)
        self.rows[EVENTS][0]['id'] = 12
        self.assertNotEqual(run(env), 0)


class HistoryShells(ordinary.NativeFixture):
    def full_result(self, **overrides):
        return self.synced(**({'EVENT_NAME': 'workflow_dispatch', 'WORKFLOW_REF': ordinary.REF,
                              'DISPATCH_MODE': 'history-sync', 'DISPATCH_PR': '10', 'DISPATCH_HEAD': H,
                              'EVENT_SHA': H, 'ADMISSION_PR': '10', 'REQUEST_KIND': 'history-sync',
                              'TRUSTED_ADMISSION_GENERATION': 'native-h-admission-v1',
                              'TRUSTED_DISPATCH_GENERATION': 'native-pr-dispatch-v1',
                              'TRUSTED_HISTORY_DISPATCH_GENERATION': 'native-history-sync-dispatch-v1',
                              'VSCODE_SELECT_RESULT': 'success', 'VSCODE_E2E_RESULT': 'success'} | overrides))

    def test_full_dispatch_entry_requires_history_and_never_selects_docs(self):
        pr = deepcopy(ordinary.PR)
        pr['labels'].append({'name': 'history-sync'})
        result = self.api_step('Resolve queued PR', DISPATCH_MODE='history-sync', MOCK_PR=json.dumps(pr))
        self.assertEqual(result[0], 0, result)
        self.assertIn('request_kind=history-sync', result[1])
        self.assertIn('tip_docs_only=false', result[1])
        self.assertNotEqual(self.api_step('Resolve queued PR', DISPATCH_MODE='history-sync')[0], 0)
        self.assertNotEqual(self.api_step('Resolve queued PR', MOCK_PR=json.dumps(pr))[0], 0)
        self.assertEqual(self.api_step('Select trusted admission source', DISPATCH_MODE='history-sync')[0], 0)

    def test_history_phase_scope_and_product_portfolio_are_full(self):
        scope = self.scoped(EVENT_NAME='workflow_dispatch', REQUEST_KIND='history-sync',
                            ADMISSION_REASON='history_sync_admitted', HISTORY_SYNC_STATUS='validated')
        self.assertEqual(scope[0], 0, scope)
        self.assertIn('docs_only=false', scope[1])
        fixture = controls.NativeAdmissionTests()
        fixture.source = self.source
        values = dict(EVENT_NAME='workflow_dispatch', REQUEST_KIND='history-sync',
                      ADMISSION_REASON='history_sync_admitted', HISTORY_SYNC_STATUS='validated',
                      TRUSTED_DISPATCH_GENERATION='native-pr-dispatch-v1',
                      TRUSTED_HISTORY_DISPATCH_GENERATION='native-history-sync-dispatch-v1')
        result = fixture.phase(**values)
        self.assertEqual(result[0], 0, result)
        self.assertIn('proof_phase=qualification', result[1])
        for key, value in [('TRUSTED_HISTORY_DISPATCH_GENERATION', ''), ('TRUSTED_HISTORY_DISPATCH_GENERATION', 'unknown'),
                           ('HISTORY_SYNC_STATUS', 'not_requested'), ('REQUEST_BASE_REF', 'release')]:
            self.assertNotEqual(fixture.phase(**(values | {key: value}))[0], 0)
        for job in ('rust-github', 'rust-github-tests', 'vscode-select', 'vscode-e2e'):
            self.assertTrue(fixture.allocated(job, EVENT_NAME='workflow_dispatch', REQUEST_KIND='history-sync'), job)
        self.assertFalse(fixture.allocated('docs-gate', EVENT_NAME='workflow_dispatch', REQUEST_KIND='history-sync'))

    def test_result_refuses_missing_proof_and_typed_marker_misuse(self):
        self.assert_result(self.full_result(), True, 'selected implementation job succeeded')
        for key in ('GITHUB_RESULT', 'GITHUB_TESTS_RESULT', 'VSCODE_CHECK_RESULT', 'SOURCE_REVIEW_RESULT',
                    'ELIGIBILITY_RESULT', 'HISTORY_SYNC_LIVE_RESULT'):
            for outcome in ('skipped', 'failure', 'cancelled', ''):
                with self.subTest(key=key, outcome=outcome):
                    self.assertNotEqual(self.full_result(**{key: outcome})[0], 0)
        for key, value in [('PROOF_PHASE', 'admission'), ('DOCS_ONLY', 'true'),
                           ('TRUSTED_HISTORY_DISPATCH_GENERATION', ''), ('ADMISSION_PR', '11'),
                           ('GITHUB_PR_EVIDENCE', 'produced'), ('GITHUB_PR_EVIDENCE', 'not_applicable:history_sync:' + B),
                           ('ADMISSION_HISTORY_SYNC', 'not_requested'), ('RUN_CANCELLED', 'true')]:
            with self.subTest(key=key, value=value):
                self.assertNotEqual(self.full_result(**{key: value})[0], 0)
        script = controls.step_block(self.source, 'Require the extension e2e result for the admitted head')
        for selected, e2e in [('false', 'skipped'), ('true', 'skipped'), ('true', 'failure')]:
            self.assertNotEqual(controls.execute(script, dict(REQUEST_KIND='history-sync', SELECT_RESULT='success',
                                                              SELECTED=selected, E2E_RESULT=e2e))[0], 0)

    def test_same_head_succession_covers_every_installed_pr_request_class(self):
        own = ordinary.run_record('workflow_dispatch') | {'display_title': f'History sync 10 {H}'}
        pr = deepcopy(ordinary.PR)
        pr['labels'].append({'name': 'history-sync'})
        def read(rows):
            pages = {event: {'1': ordinary.page(*[r for r in rows if r['event'] == event])}
                     for event in ('pull_request', 'workflow_dispatch')}
            return self.api_step('Recheck initially admitted eligibility', REQUEST_KIND='history-sync',
                                 ADMISSION_REASON='history_sync_admitted', MOCK_PR=json.dumps(pr),
                                 MOCK_RUN=json.dumps(own), MOCK_PAGES=json.dumps(pages))
        self.assertEqual(read([own])[0], 0)
        for newer in (ordinary.run_record('pull_request', 101, 8), ordinary.run_record('workflow_dispatch', 101, 8),
                      own | {'id': 101, 'run_number': 8}):
            for conclusion in ('failure', 'cancelled', None):
                with self.subTest(newer=newer['display_title'], conclusion=conclusion):
                    self.assertNotEqual(read([own, newer | {'conclusion': conclusion}])[0], 0)
        for field in ('head_branch', 'path'):
            self.assertNotEqual(read([own, own | {'id': 101, 'run_number': 8, field: None}])[0], 0)

    def test_every_consumer_binds_p_and_missing_guard_is_detected(self):
        def job(source, name):
            return re.split(r'\n  [a-z][a-z0-9-]*:\n', source.split(f'  {name}:\n', 1)[1], maxsplit=1)[0]
        def validate(source, name, guard, checkout):
            block = job(source, name)
            self.assertIn(checkout, block)
            self.assertIn('RIPR_QUALIFICATION_SUBJECT_JSON: ${{ inputs.subject-json }}', block)
            self.assertIn('RIPR_QUALIFICATION_SUBJECT_IDENTITY: ${{ inputs.subject-identity }}', block)
            step = block.split('      - name: ' + guard + '\n', 1)[1].split('\n      - ', 1)[0]
            self.assertIn("if: github.event_name == 'workflow_dispatch' && github.event.inputs.mode == 'history-sync' || inputs.subject-json != '' || inputs.subject-identity != ''", step)
            self.assertIn('run: python3 .github/actions/pr-candidate-admission/history_sync_live.py --verify-subject', step)
            self.assertLess(block.index('name: ' + guard), block.index('      - uses: dtolnay/rust-toolchain')
                            if '      - uses: dtolnay/rust-toolchain' in block else block.index('      - uses: actions/download-artifact'))
        for filename, name, guard, checkout in [
                ('rust-gates.yml', 'rust-gates', 'Verify explicit history subject', 'ref: ${{ inputs.subject-sha || github.sha }}'),
                ('rust-test-shards.yml', 'rust-test-shard', 'Verify shard history subject', 'ref: ${{ inputs.subject-sha || github.sha }}'),
                ('rust-test-shards.yml', 'rust-test-shards-verify', 'Verify verifier history subject', 'ref: ${{ inputs.subject-sha || github.sha }}'),
                ('vscode-e2e.yml', 'vscode', 'Verify extension history subject', 'ref: ${{ inputs.ref || github.sha }}')]:
            source = (controls.ROOT / '.github/workflows' / filename).read_text()
            with self.subTest(consumer=name):
                validate(source, name, guard, checkout)
                with self.assertRaises(AssertionError):
                    validate(source.replace('history_sync_live.py --verify-subject', 'true'), name, guard, checkout)
        self.assertIn("group-members: ${{ github.event_name == 'merge_group' && needs.admission.outputs.constituents || '' }}", self.source)


if __name__ == '__main__':
    unittest.main()
