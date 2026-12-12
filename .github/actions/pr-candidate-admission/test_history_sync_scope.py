"""Execute history scope, native admission and formatting handoff controls.

These use the workflow's Bash with controlled job results and formatter exits,
not hosted GitHub or native rustfmt execution. No network, candidate code or
protected check publication is involved (#12437, #8198).
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[3]
WORKFLOW = ROOT / '.github/workflows/routed-rust.yml'
HEAD = 'a' * 40


def step_block(source: str, name: str) -> str:
    """Extract one literal run block; refuse missing/ambiguous markers."""
    marker = f'      - name: {name}\n'
    if source.count(marker) != 1:
        raise ValueError(f'exactly one step required: {name}')
    rest = source.split(marker, 1)[1]
    rest = rest.split('\n      - ', 1)[0]
    if '        run: |\n' not in rest:
        raise ValueError(f'literal run block missing: {name}')
    body = rest.split('        run: |\n', 1)[1]
    lines = []
    for line in body.splitlines():
        if line and not line.startswith('          '):
            break
        lines.append(line[10:] if line else '')
    if not lines:
        raise ValueError('run block is empty')
    return '\n'.join(lines) + '\n'


def execute(script: str, values: dict[str, str]) -> tuple[int, str, str]:
    if shutil.which('bash') is None:
        raise RuntimeError('Bash is required for executed workflow controls')
    with tempfile.TemporaryDirectory(prefix='ripr-sync-scope-') as directory:
        root = Path(directory)
        output, summary = root / 'outputs', root / 'summary'
        # No inherited shell startup or CI variables can alter the fixture.
        env = {'PATH': os.environ.get('PATH', ''), 'HOME': directory,
               'LANG': 'C.UTF-8', 'GITHUB_OUTPUT': str(output),
               'GITHUB_STEP_SUMMARY': str(summary)}
        env.update(values)
        done = subprocess.run(['bash', '--noprofile', '--norc', '-e', '-c', script],
                              cwd=root, env=env, text=True, capture_output=True,
                              timeout=10, check=False)
        text = summary.read_text() if summary.exists() else ''
        text += output.read_text() if output.exists() else ''
        return done.returncode, text, done.stdout + done.stderr


class WorkflowFixture(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.source = WORKFLOW.read_text(encoding='utf-8')
        cls.scope = step_block(cls.source, 'Select admitted qualification scope')
        cls.result = step_block(cls.source, 'Summarize routed result')

    def scoped(self, **overrides: str) -> tuple[int, str, str]:
        values = dict(DOCS_ONLY='true', ADMISSION_STATUS='admitted',
                      ADMISSION_REASON='admitted', HISTORY_SYNC_STATUS='not_requested',
                      EVENT_NAME='pull_request')
        values.update(overrides)
        return execute(self.scope, values)

    def results(self, **overrides: str) -> tuple[int, str, str]:
        # Give every referenced variable an explicit value. Named successes
        # are supplied below, so absent child evidence never inherits a pass.
        names = re.findall(r'\$\{?([A-Z][A-Z0-9_]*)', self.result)
        values = dict.fromkeys(names, '')
        values.update(ADMISSION_RESULT='success', ADMISSION_STATUS='admitted',
                      PROOF_PHASE='qualification', TRUSTED_ADMISSION_GENERATION='',
                      REQUEST_BASE_REF='main',
                      SOURCE_REVIEW_RESULT='success',
                      ADMISSION_REASON='admitted', ADMISSION_CUT_STATUS='inactive',
                      EVENT_NAME='pull_request', LABEL_NAME='merge-ready',
                      DOCS_DETECT_RESULT='success', DOCS_ONLY='false',
                      DOCS_GATE_RESULT='skipped', ELIGIBILITY_RESULT='success',
                      VSCODE_CHECK_RESULT='success', GITHUB_RESULT='success',
                      GITHUB_TESTS_RESULT='success',
                      GITHUB_PR_EVIDENCE='generated',
                      ADMISSION_HISTORY_SYNC='not_requested', ADMISSION_HEAD=HEAD,
                      HISTORY_SYNC_LIVE_RESULT='skipped',
                      ADMISSION_POLICY_RESULT='skipped',
                      ADMISSION_FOCUSED_RESULT='skipped',
                      WORKFLOW_REF='refs/pull/42/merge')
        receipt = f'rustfmt-v1:EffortlessMetrics/ripr-swarm:{HEAD}:100:1:1.100.0'
        values['EXPECTED_FORMATTING_RECEIPT'] = receipt
        full = (overrides.get('PROOF_PHASE', 'qualification'),
                overrides.get('DOCS_ONLY', 'false')) == ('qualification', 'false')
        values['FORMATTING_RECEIPT'] = receipt if full else ''
        values.update(overrides)
        # The test driver owns these paths, not the workflow fixture data.
        values.pop('GITHUB_STEP_SUMMARY', None)
        values.pop('GITHUB_OUTPUT', None)
        return execute(self.result, values)

    def synced(self, **overrides: str) -> tuple[int, str, str]:
        values = dict(ADMISSION_REASON='history_sync_admitted',
                      ADMISSION_HISTORY_SYNC='validated', HISTORY_SYNC_LIVE_RESULT='success',
                      GITHUB_PR_EVIDENCE=f'not_applicable:history_sync:{HEAD}')
        values.update(overrides)
        return self.results(**values)

    def assert_result(self, observation: tuple[int, str, str], passed: bool,
                      reason: str) -> None:
        status, summary, console = observation
        if passed:
            self.assertEqual(status, 0, console + summary)
            self.assertIn('- status: `pass`', summary)
        else:
            self.assertNotEqual(status, 0, console + summary)
            self.assertIn('- status: `fail`', summary)
        self.assertIn(reason, summary)


class HistorySyncScopeTests(WorkflowFixture):
    def test_ordinary_docs_remain_docs_only(self) -> None:
        rc, text, console = self.scoped()
        self.assertEqual(rc, 0, console)
        self.assertEqual(text, 'docs_only=true\n')

    def test_ordinary_code_remains_product(self) -> None:
        rc, text, console = self.scoped(DOCS_ONLY='false')
        self.assertEqual(rc, 0, console)
        self.assertEqual(text, 'docs_only=false\n')

    def test_admitted_docs_sync_forces_product(self) -> None:
        rc, text, console = self.scoped(ADMISSION_REASON='history_sync_admitted',
                                       HISTORY_SYNC_STATUS='validated')
        self.assertEqual(rc, 0, console)
        self.assertEqual(text, 'docs_only=false\n')

    def test_scope_refuses_missing_classification(self) -> None:
        rc, _, console = self.scoped(DOCS_ONLY='')
        self.assertNotEqual(rc, 0)
        self.assertIn('docs-only scope is unavailable', console)

    def test_scope_refuses_contradictory_sync_identity(self) -> None:
        for changes in ({'HISTORY_SYNC_STATUS': 'validated'},
                        {'ADMISSION_REASON': 'history_sync_admitted'},
                        {'ADMISSION_REASON': 'history_sync_admitted',
                         'HISTORY_SYNC_STATUS': 'validated', 'ADMISSION_STATUS': 'refused'},
                        {'ADMISSION_REASON': 'history_sync_admitted',
                         'HISTORY_SYNC_STATUS': 'validated', 'EVENT_NAME': 'merge_group'}):
            with self.subTest(changes=changes):
                rc, _, console = self.scoped(**changes)
                self.assertNotEqual(rc, 0)
                self.assertIn('history-sync admission is contradictory', console)

    def test_rejected_sync_does_not_gain_exception(self) -> None:
        rc, text, console = self.scoped(HISTORY_SYNC_STATUS='rejected')
        self.assertEqual(rc, 0, console)
        self.assertEqual(text, 'docs_only=true\n')

    def test_ordinary_docs_result_unchanged(self) -> None:
        self.assert_result(self.results(DOCS_ONLY='true', DOCS_GATE_RESULT='success',
                                        GITHUB_RESULT='skipped', GITHUB_TESTS_RESULT='skipped'),
                           True, 'docs-only surface; heavy lanes skipped; docs-gate passed')

    def test_valid_sync_requires_executed_product_and_exact_evidence(self) -> None:
        self.assert_result(self.synced(), True, 'selected implementation job succeeded')

    def test_docs_only_gate_cannot_qualify_history_sync(self) -> None:
        self.assert_result(self.synced(DOCS_ONLY='true', DOCS_GATE_RESULT='success',
                                       GITHUB_RESULT='skipped', GITHUB_TESTS_RESULT='skipped'),
                           False, 'full product scope')

    def test_no_implementation_is_not_a_sync_success(self) -> None:
        self.assert_result(self.synced(GITHUB_RESULT='skipped', GITHUB_TESTS_RESULT='skipped'),
                           False, 'requires a succeeded implementation lane')

    def test_missing_typed_evidence_refuses(self) -> None:
        self.assert_result(self.synced(GITHUB_PR_EVIDENCE=''), False,
                           'requires github to record PR evidence')

    def test_wrong_head_evidence_refuses(self) -> None:
        self.assert_result(self.synced(GITHUB_PR_EVIDENCE='not_applicable:history_sync:' + 'b' * 40),
                           False, 'requires github to record PR evidence')

    def test_malformed_head_refuses(self) -> None:
        self.assert_result(self.synced(ADMISSION_HEAD='short'), False,
                           'consistent exact-head admission')

    def test_nonvalidated_typed_skip_refuses(self) -> None:
        self.assert_result(self.results(GITHUB_PR_EVIDENCE=f'not_applicable:history_sync:{HEAD}'),
                           False, 'without a history-sync admission')

    def test_contradictory_sync_status_refuses(self) -> None:
        self.assert_result(self.synced(ADMISSION_HISTORY_SYNC='rejected'), False,
                           'consistent exact-head admission')

    def test_queue_cannot_borrow_sync_exception(self) -> None:
        self.assert_result(self.synced(EVENT_NAME='merge_group'), False,
                           'consistent exact-head admission')

    def test_late_sync_continuity_remains_mandatory(self) -> None:
        for result in ('failure', 'skipped', 'cancelled', ''):
            with self.subTest(result=result):
                self.assert_result(self.synced(HISTORY_SYNC_LIVE_RESULT=result), False,
                                   'authorization or composition continuity is not established')

    def test_hosted_shards_remain_mandatory(self) -> None:
        for result in ('failure', 'skipped', 'cancelled', ''):
            with self.subTest(result=result):
                self.assert_result(self.synced(GITHUB_TESTS_RESULT=result), False,
                                   'GitHub-hosted sharded tests result')

    def test_each_succeeded_implementation_requires_exact_record(self) -> None:
        self.assert_result(self.synced(GITHUB_PR_EVIDENCE='generated'), False,
                           'requires github to record PR evidence')

    def test_ordinary_hosted_product_still_passes(self) -> None:
        self.assert_result(self.results(), True, 'selected implementation job succeeded')

    def test_retired_self_hosted_success_cannot_replace_hosted_proof(self) -> None:
        self.assert_result(self.results(TARGET='cx43', CX43_RESULT='success',
                                        GITHUB_RESULT='skipped', GITHUB_TESTS_RESULT='skipped'),
                           False, 'GitHub-hosted job result was skipped')

    def test_summary_reports_configured_hosted_route_without_inventory_claims(self) -> None:
        observation = self.results()
        self.assert_result(observation, True, 'selected implementation job succeeded')
        summary = observation[1]
        self.assertIn('- qualification route: `github-hosted`', summary)
        self.assertNotIn('- execution:', summary)
        self.assertIn('- github: `success`', summary)
        self.assertIn('- github tests: `success`', summary)
        for retired in ('runner query', 'visible runners', 'idle ready', 'scratch',
                        'cx43', 'cpx42', 'cx53'):
            self.assertNotIn(retired, summary)

    def test_live_eligibility_failure_still_refuses(self) -> None:
        self.assert_result(self.synced(ELIGIBILITY_RESULT='failure'), False,
                           'live eligibility no longer established')

    def test_routing_and_result_consume_post_admission_scope(self) -> None:
        admission = self.source.split('  admission:\n', 1)[1].split('  rust-github:\n', 1)[0]
        self.assertIn('docs_only: ${{ steps.scope.outputs.docs_only }}', admission)
        # A merge group classifies each constituent, so the tip's own
        # classification wins; the pull_request route leaves tip_docs_only
        # empty and falls back to the detect-docs-only job, then 'false'.
        self.assertIn(
            "docs-only: ${{ steps.entry.outputs.tip_docs_only || "
            "needs.detect-docs-only.outputs.docs_only || 'false' }}",
            admission,
        )
        downstream = self.source.split('  rust-github:\n', 1)[1]
        self.assertNotIn('needs.detect-docs-only.outputs.docs_only', downstream)
        for job in ('rust-github', 'rust-github-tests', 'docs-gate'):
            block = self.source.split(f'  {job}:\n', 1)[1].split('    steps:', 1)[0]
            self.assertIn('needs.admission.outputs.docs_only', block)
        self.assertIn('DOCS_ONLY: ${{ needs.admission.outputs.docs_only }}', downstream)


class NativeAdmissionTests(WorkflowFixture):
    """The checked-in phase, allocation and terminal shells, without Actions."""

    def phase(self, **overrides: str) -> tuple[int, str, str]:
        values = dict(EVENT_NAME='pull_request', LABEL_NAME='merge-ready',
                      REQUEST_BASE_REF='main',
                      ADMISSION_STATUS='admitted', ADMISSION_REASON='admitted',
                      HISTORY_SYNC_STATUS='not_requested',
                      TRUSTED_ADMISSION_GENERATION='native-h-admission-v1')
        values.update(overrides)
        return execute(step_block(self.source, 'Select native proof phase'), values)

    def admitted(self, **overrides: str) -> tuple[int, str, str]:
        values = dict(PROOF_PHASE='admission',
                      TRUSTED_ADMISSION_GENERATION='native-h-admission-v1',
                      GITHUB_RESULT='skipped', GITHUB_TESTS_RESULT='skipped',
                      DOCS_GATE_RESULT='skipped', VSCODE_SELECT_RESULT='skipped',
                      VSCODE_E2E_RESULT='skipped', VSCODE_CHECK_RESULT='skipped',
                      GITHUB_PR_EVIDENCE='', ADMISSION_POLICY_RESULT='success',
                      ADMISSION_FOCUSED_RESULT='success')
        values.update(overrides)
        return self.results(**values)

    def allocated(self, job: str, **overrides: str) -> bool:
        """Execute each real job predicate; unknown expression inputs refuse."""
        marker = f'  {job}:\n'
        self.assertEqual(self.source.count(marker), 1)
        block = self.source.split(marker, 1)[1]
        block = re.split(r'\n  [a-z][a-z0-9-]*:\n', block, maxsplit=1)[0]
        condition = re.search(r'^    if: (.+)$', block, re.MULTILINE)
        self.assertIsNotNone(condition, job)
        expression = condition.group(1)
        if expression == '>-':
            tail = block[condition.end():].lstrip('\n')
            expression = ' '.join(re.match(r'(?:      .+\n)+', tail).group().split())
        expression = expression.removeprefix('${{').removesuffix('}}').strip()
        values = dict(ADMISSION_RESULT='success', PROOF_PHASE='qualification',
                      ADMISSION_STATUS='admitted', DOCS_DETECT_RESULT='success',
                      DOCS_ONLY='false', EVENT_NAME='merge_group', LABEL_NAME='',
                      SELECT_RESULT='success', SELECTED='true', CANCELLED='false')
        values.update(overrides)
        atoms = {
            'needs.admission.result': 'ADMISSION_RESULT',
            'needs.admission.outputs.proof_phase': 'PROOF_PHASE',
            'needs.admission.outputs.status': 'ADMISSION_STATUS',
            'needs.admission.outputs.docs_only': 'DOCS_ONLY',
            'needs.detect-docs-only.result': 'DOCS_DETECT_RESULT',
            'needs.vscode-select.result': 'SELECT_RESULT',
            'needs.vscode-select.outputs.selected': 'SELECTED',
            'github.event_name': 'EVENT_NAME',
            'github.event.label.name': 'LABEL_NAME',
        }
        for atom, variable in atoms.items():
            expression = expression.replace(atom, f'"${variable}"')
        explicit_status = '!cancelled()' in expression
        expression = expression.replace('!cancelled()', '"$CANCELLED" == "false"')
        self.assertIsNone(re.search(r'\b(?:needs|github)\.|\w+\(\)', expression), expression)
        # GitHub applies implicit success() when no status function is present.
        if not explicit_status:
            needs = re.search(r'^    needs: \[(.+)\]$', block, re.MULTILINE)
            self.assertIsNotNone(needs, job)
            outcomes = {'admission': 'ADMISSION_RESULT',
                        'detect-docs-only': 'DOCS_DETECT_RESULT',
                        'vscode-select': 'SELECT_RESULT'}
            if any(values[outcomes[need.strip()]] != 'success'
                   for need in needs.group(1).split(',')):
                return False
        status, _, console = execute(f'[[ {expression} ]]\n', values)
        self.assertIn(status, (0, 1), console)
        return status == 0

    def test_protected_generation_selects_admission_only_after_rollout(self) -> None:
        self.assertEqual(self.phase()[:2], (0, 'proof_phase=admission\n'))
        # The enabling PR reads its old protected first parent. A candidate
        # action with the new output cannot change that absent capability.
        self.assertEqual(self.phase(TRUSTED_ADMISSION_GENERATION='')[:2],
                         (0, 'proof_phase=qualification\n'))
        self.assert_result(self.results(), True, 'selected implementation job succeeded')
        self.assert_result(self.admitted(TRUSTED_ADMISSION_GENERATION=''), False,
                           'protected-base generation')

    def test_capability_is_wired_from_the_verified_base_action(self) -> None:
        self.assertIn('uses: ./.admission-trusted/.github/actions/pr-candidate-admission',
                      self.source)
        self.assertIn('native_admission_generation: ${{ steps.candidate.outputs.native_admission_generation }}',
                      self.source)
        self.assertIn('TRUSTED_ADMISSION_GENERATION: ${{ steps.candidate.outputs.native_admission_generation }}',
                      self.source)
        self.assertIn('proof_phase: ${{ steps.phase.outputs.proof_phase }}', self.source)
        self.assertEqual(self.source.count(
            'REQUEST_BASE_REF: ${{ github.event.pull_request.base.ref }}'), 2)
        action = (ROOT / '.github/actions/pr-candidate-admission/action.yml').read_text()
        self.assertIn('value: ${{ steps.admit.outputs.native_admission_generation }}', action)
        self.assertIn('echo "native_admission_generation=native-h-admission-v1"', action)

    def test_non_main_request_cannot_borrow_a_later_main_admission(self) -> None:
        for base in ('maintenance', 'master', '', 'main\nmaintenance'):
            phase = self.phase(REQUEST_BASE_REF=base)
            # Live eligibility is successful for the same H on main, as if
            # a maintenance-targeted request were retargeted during its run.
            result = self.admitted(REQUEST_BASE_REF=base)
            with self.subTest(base=base, boundary='allocation'):
                self.assertEqual(phase[:2], (0, 'proof_phase=qualification\n'))
            with self.subTest(base=base, boundary='result'):
                self.assert_result(result, False, 'main request')

    def test_unknown_generation_event_and_phase_refuse(self) -> None:
        for value in ('native-h-admission-v2', 'qualification', 'true'):
            self.assertNotEqual(self.phase(TRUSTED_ADMISSION_GENERATION=value)[0], 0)
            self.assert_result(self.results(TRUSTED_ADMISSION_GENERATION=value), False,
                               'unknown trusted native admission generation')
        self.assertNotEqual(self.phase(EVENT_NAME='schedule')[0], 0)
        for phase in ('', 'unknown', 'success', 'Admission'):
            self.assert_result(self.admitted(PROOF_PHASE=phase), False, 'native proof phase')
            self.assert_result(self.results(PROOF_PHASE=phase), False, 'native proof phase')

    def test_group_manual_and_history_sync_stay_qualification(self) -> None:
        for event in ('merge_group', 'workflow_dispatch', 'push'):
            self.assertEqual(self.phase(EVENT_NAME=event)[:2],
                             (0, 'proof_phase=qualification\n'))
        self.assertEqual(self.phase(ADMISSION_REASON='history_sync_admitted',
                                    HISTORY_SYNC_STATUS='validated')[:2],
                         (0, 'proof_phase=qualification\n'))
        self.assertNotEqual(self.phase(HISTORY_SYNC_STATUS='validated')[0], 0)
        self.assertNotEqual(self.phase(ADMISSION_REASON='history_sync_admitted')[0], 0)

    def test_h_admission_has_no_product_job_allocation(self) -> None:
        for docs in ('true', 'false'):
            for job in ('rust-github', 'rust-github-tests', 'docs-gate',
                        'vscode-select', 'vscode-e2e'):
                with self.subTest(docs=docs, job=job):
                    self.assertFalse(self.allocated(job, PROOF_PHASE='admission',
                                                    EVENT_NAME='pull_request',
                                                    LABEL_NAME='merge-ready', DOCS_ONLY=docs,
                                                    SELECT_RESULT='skipped', SELECTED=''))
            focused = 'skipped' if docs == 'true' else 'success'
            observation = self.admitted(DOCS_ONLY=docs, ADMISSION_FOCUSED_RESULT=focused)
            self.assert_result(observation, True, 'current H admitted')
            self.assertIn('- qualification route: `github-hosted`', observation[1])
            self.assertNotIn('- execution:', observation[1])

    def test_g_keeps_the_complete_selected_portfolio(self) -> None:
        for phase in ('qualification',):
            for job in ('rust-github', 'rust-github-tests', 'vscode-select', 'vscode-e2e'):
                self.assertTrue(self.allocated(job, PROOF_PHASE=phase), job)
            self.assertFalse(self.allocated('docs-gate', PROOF_PHASE=phase))
            self.assertTrue(self.allocated('docs-gate', PROOF_PHASE=phase, DOCS_ONLY='true'))
            for job in ('rust-github', 'rust-github-tests'):
                self.assertFalse(self.allocated(job, DOCS_ONLY='true'))
                self.assertFalse(self.allocated(job, ADMISSION_RESULT='failure'))
                self.assertFalse(self.allocated(job, DOCS_DETECT_RESULT='failure'))
                self.assertFalse(self.allocated(job, CANCELLED='true'))
                for unknown in ('', 'unknown'):
                    self.assertFalse(self.allocated(job, PROOF_PHASE=unknown))

    def test_h_admission_requires_positive_metadata_verdicts(self) -> None:
        for name in ('ADMISSION_RESULT', 'DOCS_DETECT_RESULT',
                     'SOURCE_REVIEW_RESULT', 'ELIGIBILITY_RESULT'):
            for value in ('failure', 'skipped', 'cancelled', ''):
                with self.subTest(name=name, value=value):
                    self.assert_result(self.admitted(**{name: value}), False, 'fail')
        for status in ('not_applicable', 'refused', ''):
            self.assert_result(self.admitted(ADMISSION_STATUS=status), False, 'fail')
        for head in ('', 'short', 'a' * 39):
            self.assert_result(self.admitted(ADMISSION_HEAD=head), False, 'current ordinary H')
        for scope in ('', 'unknown', 'TRUE'):
            self.assert_result(self.admitted(DOCS_ONLY=scope), False, 'scope is missing or unknown')
            self.assert_result(self.results(EVENT_NAME='merge_group', DOCS_ONLY=scope),
                               False, 'scope is missing or unknown')

    def test_h_policy_preflight_is_required_on_h_and_absent_elsewhere(self) -> None:
        # #17438: H admission needs its repository policy preflight to pass;
        # every qualification needs that H-only job to have been skipped, so
        # a blank, successful or failed row there is refused, not ignored.
        self.assert_result(self.admitted(), True, 'pass')
        for value in ('failure', 'skipped', 'cancelled', ''):
            with self.subTest(phase='admission', value=value):
                self.assert_result(self.admitted(ADMISSION_POLICY_RESULT=value), False,
                                   'repository policy preflight')
        self.assert_result(self.results(), True, 'pass')
        for value in ('success', 'failure', 'cancelled', ''):
            with self.subTest(phase='qualification', value=value):
                self.assert_result(self.results(ADMISSION_POLICY_RESULT=value), False,
                                   'outside an H admission request')
                self.assert_result(self.results(EVENT_NAME='merge_group',
                                                ADMISSION_POLICY_RESULT=value), False,
                                   'outside an H admission request')

    def test_h_focused_tests_evidence_is_required_on_rust_h_and_absent_elsewhere(self) -> None:
        # #17709: a non-docs H admission needs the Focused Tests evidence job
        # to pass; a docs-only H admission and every qualification need it
        # skipped, so any other row is refused, not ignored.
        self.assert_result(self.admitted(), True, 'pass')
        for value in ('failure', 'skipped', 'cancelled', ''):
            with self.subTest(phase='admission', value=value):
                self.assert_result(self.admitted(ADMISSION_FOCUSED_RESULT=value), False,
                                   'Focused Tests evidence')
        self.assert_result(self.admitted(DOCS_ONLY='true', ADMISSION_FOCUSED_RESULT='skipped'),
                           True, 'pass')
        for value in ('success', 'failure', 'cancelled', ''):
            with self.subTest(phase='docs-only admission', value=value):
                self.assert_result(self.admitted(DOCS_ONLY='true', ADMISSION_FOCUSED_RESULT=value),
                                   False, 'Focused Tests evidence')
        h = dict(PROOF_PHASE='admission', EVENT_NAME='pull_request', LABEL_NAME='merge-ready')
        self.assertTrue(self.allocated('admission-focused-tests', **h))
        for name, value in (('DOCS_ONLY', 'true'), ('DOCS_ONLY', ''),
                            ('PROOF_PHASE', 'qualification'), ('EVENT_NAME', 'merge_group'),
                            ('LABEL_NAME', 'other'), ('ADMISSION_STATUS', 'refused'),
                            ('ADMISSION_RESULT', 'failure'), ('CANCELLED', 'true')):
            with self.subTest(allocation=name, value=value):
                self.assertFalse(self.allocated('admission-focused-tests', **{**h, name: value}))
        self.assert_result(self.results(), True, 'pass')
        for value in ('success', 'failure', 'cancelled', ''):
            with self.subTest(phase='qualification', value=value):
                self.assert_result(self.results(ADMISSION_FOCUSED_RESULT=value), False,
                                   'outside an H admission request')
                self.assert_result(self.results(EVENT_NAME='merge_group',
                                                ADMISSION_FOCUSED_RESULT=value), False,
                                   'outside an H admission request')

    def test_h_cannot_claim_allocated_or_borrowed_product_evidence(self) -> None:
        for name in ('GITHUB_RESULT', 'GITHUB_TESTS_RESULT', 'DOCS_GATE_RESULT',
                     'VSCODE_SELECT_RESULT', 'VSCODE_E2E_RESULT', 'VSCODE_CHECK_RESULT'):
            for value in ('success', 'failure', 'cancelled', ''):
                self.assert_result(self.admitted(**{name: value}), False, 'no product jobs')
        self.assert_result(self.admitted(GITHUB_PR_EVIDENCE='generated'), False, 'no product evidence')

    def test_h_evidence_cannot_satisfy_g_or_manual_result(self) -> None:
        for event in ('merge_group', 'workflow_dispatch', 'push'):
            self.assert_result(self.admitted(EVENT_NAME=event, WORKFLOW_REF='refs/heads/main'),
                               False, 'current ordinary H')
        for obligation in ('GITHUB_RESULT', 'GITHUB_TESTS_RESULT', 'VSCODE_CHECK_RESULT'):
            for missing in ('failure', 'skipped', 'cancelled', ''):
                self.assert_result(self.results(EVENT_NAME='merge_group',
                                                **{obligation: missing}), False, 'fail')
        for missing in ('failure', 'skipped', 'cancelled', ''):
            self.assert_result(self.results(EVENT_NAME='merge_group', DOCS_ONLY='true',
                                            DOCS_GATE_RESULT=missing,
                                            GITHUB_RESULT='skipped', GITHUB_TESTS_RESULT='skipped'),
                               False, 'docs-gate result')

    def test_mechanical_relocation_h_is_admission_but_g_keeps_proof(self) -> None:
        reason = 'mechanical_relocation_admitted'
        self.assertEqual(self.phase(ADMISSION_REASON=reason)[:2],
                         (0, 'proof_phase=admission\n'))
        self.assert_result(self.admitted(ADMISSION_REASON=reason), True, 'current H admitted')
        self.assert_result(self.results(EVENT_NAME='merge_group', ADMISSION_REASON=reason,
                                        GITHUB_PR_EVIDENCE=f'not_applicable:mechanical_relocation:{HEAD}'),
                           True, 'selected implementation job succeeded')
        self.assert_result(self.admitted(EVENT_NAME='merge_group', ADMISSION_REASON=reason,
                                         PROOF_PHASE='qualification'), False, 'succeeded implementation')

    def test_history_sync_never_takes_the_cheap_shortcut(self) -> None:
        self.assert_result(self.admitted(ADMISSION_REASON='history_sync_admitted',
                                         ADMISSION_HISTORY_SYNC='validated',
                                         HISTORY_SYNC_LIVE_RESULT='success'),
                           False, 'consistent exact-head admission and full product scope')
        self.assert_result(self.synced(TRUSTED_ADMISSION_GENERATION='native-h-admission-v1'),
                           True, 'selected implementation job succeeded')

    def test_required_result_is_live_in_both_phases(self) -> None:
        result = self.source.split('  result:\n', 1)[1]
        self.assertIn('    if: always()\n', result)
        self.assertIn("&& 'Ripr Rust Small Result' || 'Merge-ready Nonrequest'", result)
        self.assertIn('SOURCE_REVIEW_RESULT: ${{ steps.source-review.outcome }}', result)
        self.assertIn('ELIGIBILITY_RESULT: ${{ steps.eligibility.outcome }}', result)
        self.assert_result(self.admitted(), True, 'proof phase: `admission`')
        self.assert_result(self.results(), True, 'proof phase: `qualification`')


class FormattingPreflightTests(WorkflowFixture):
    @classmethod
    def setUpClass(cls) -> None:
        super().setUpClass()
        cls.gates = (ROOT / '.github/workflows/rust-gates.yml').read_text(encoding='utf-8')
        cls.producer = step_block(cls.source, 'Format admitted integration before allocation')
        cls.consumer = step_block(cls.gates, 'Formatting preflight')

    def observed(self, script: str, **overrides: str) -> tuple[int, str, str]:
        # Real Git supplies P/G distinct from its H parent. Only formatter exit
        # and mutation are controlled; this does not claim a native rustfmt pass.
        prefix = r'''
git init -q -b main
git config user.name 'Formatting fixture'
git config user.email fixture@example.invalid
git config commit.gpgsign false
printf 'base\n' > fixture
git add fixture
git commit -qm base
base=$(git rev-parse HEAD)
printf 'head\n' > fixture
git commit -qam head
head=$(git rev-parse HEAD)
integration=$(printf integration | git commit-tree HEAD^{tree} -p "$base" -p "$head")
git checkout -q --detach "$integration"
GITHUB_SHA=${FORMAT_CONTEXT_SHA-$integration}
EXPECTED_FORMATTING_SHA=${FORMAT_SUBJECT-$integration}
if [ "$FORMAT_SUBJECT_KIND" = head ]; then EXPECTED_FORMATTING_SHA=$head; fi
NATIVE_FORMATTING_RECEIPT=${RECEIPT_OVERRIDE-rustfmt-v1:EffortlessMetrics/ripr-swarm:$integration:100:1:1.100.0}
printf 'observed_sha=%s\n' "$integration" >> "$GITHUB_STEP_SUMMARY"
mkdir .admission-trusted
printf retained > .admission-trusted/marker
trap 'printf "trusted_bundle=%s\n" "$(cat .admission-trusted/marker)"' EXIT
if [ "$FORMAT_STATE" = moved_before ]; then git commit --allow-empty -qm moved; fi
if [ "$FORMAT_STATE" = dirty_before ]; then printf dirty > fixture; fi
cargo() {
  printf 'formatter_call=%s\n' "$*"
  if [ "$FORMAT_STATE" = moved_during ]; then git commit --allow-empty -qm moved; fi
  if [ "$FORMAT_STATE" = dirty_during ]; then printf dirty > fixture; fi
  return "$FORMAT_EXIT"
}
'''
        values = dict(GITHUB_REPOSITORY='EffortlessMetrics/ripr-swarm',
                      GITHUB_RUN_ID='100', GITHUB_RUN_ATTEMPT='1',
                      FORMAT_EXIT='0', FORMAT_STATE='', FORMAT_SUBJECT_KIND='',
                      USE_SCRATCH='false', TEST_SHARDS='2',
                      GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null')
        values.update(overrides)
        return execute(prefix + script, values)

    def check_wiring(self, source: str) -> None:
        admission = source.split('\n  admission:\n', 1)[1].split('\n  rust-github:\n', 1)[0]
        names = ('Isolate formatting toolchain', 'Install formatting toolchain',
                 'Verify formatting toolchain', 'Format admitted integration before allocation')
        condition = ("        if: ${{ steps.phase.outputs.proof_phase == 'qualification' && "
                     "steps.scope.outputs.docs_only == 'false' }}")
        previous = admission.index('      - name: Select native proof phase\n')
        for name in names:
            marker = f'      - name: {name}\n'
            self.assertEqual(admission.count(marker), 1)
            position = admission.index(marker)
            self.assertGreater(position, previous)
            previous = position
            block = admission[position:].split('\n      - ', 1)[0]
            self.assertEqual(block.count(condition), 1)
            self.assertNotIn('continue-on-error:', block)
            self.assertNotIn('working-directory:', block)
        self.assertIn('          toolchain: 1.100.0\n          components: rustfmt\n', admission)
        self.assertIn('uses: ./.github/actions/verify-hosted-rustup', admission)
        self.assertIn('          EXPECTED_FORMATTING_SHA: ${{ github.sha }}', admission)
        self.assertIn('      formatting_receipt: ${{ steps.formatting.outputs.receipt }}', admission)
        self.assertEqual(source.count('          cargo fmt --check\n'), 1)
        self.assertIn('native-formatting-receipt: ${{ needs.admission.outputs.formatting_receipt }}',
                      source)
        self.assertIn("format('rustfmt-v1:{0}:{1}:{2}:{3}:1.100.0', github.repository, "
                      "github.sha, github.run_id, github.run_attempt)", source)

    def test_formatter_wiring_blocks_product_fanout(self) -> None:
        self.check_wiring(self.source)
        for old, new in (
            ("steps.scope.outputs.docs_only == 'false'", "true"),
            ('EXPECTED_FORMATTING_SHA: ${{ github.sha }}',
             'EXPECTED_FORMATTING_SHA: ${{ steps.entry.outputs.head }}'),
            ('components: rustfmt', 'components: clippy'),
            ('needs.admission.outputs.formatting_receipt', "'invented'"),
        ):
            with self.assertRaises(AssertionError):
                self.check_wiring(self.source.replace(old, new))
        for job in ('rust-github', 'rust-github-tests', 'docs-gate',
                    'vscode-select', 'vscode-e2e'):
            self.assertFalse(NativeAdmissionTests.allocated(
                self, job, ADMISSION_RESULT='failure', SELECT_RESULT='skipped', SELECTED=''))

    def test_formatter_receipt_requires_zero_exit_on_the_actual_integration(self) -> None:
        rc, text, console = self.observed(self.producer)
        self.assertEqual(rc, 0, console)
        sha = re.search(r'^observed_sha=([0-9a-f]{40})$', text, re.MULTILINE).group(1)
        self.assertEqual(text.splitlines(),
                         [f'observed_sha={sha}',
                          f'receipt=rustfmt-v1:EffortlessMetrics/ripr-swarm:{sha}:100:1:1.100.0'])
        self.assertEqual(console.count('formatter_call=fmt --check\n'), 1)
        self.assertIn('trusted_bundle=retained', console)
        rc, text, console = self.observed(self.producer, FORMAT_EXIT='19')
        self.assertEqual(rc, 19, console)
        self.assertNotIn('receipt=', text)
        self.assertEqual(console.count('formatter_call=fmt --check\n'), 1)

    def test_formatter_refuses_unbound_inputs_before_calling_cargo(self) -> None:
        for values in ({'FORMAT_SUBJECT': ''}, {'FORMAT_SUBJECT': 'main'},
                       {'FORMAT_SUBJECT': 'b' * 40}, {'FORMAT_SUBJECT_KIND': 'head'},
                       {'GITHUB_RUN_ID': '0'}, {'GITHUB_RUN_ATTEMPT': '1\nextra=1'},
                       {'GITHUB_REPOSITORY': 'foreign:repo'}):
            rc, text, console = self.observed(self.producer, **values)
            self.assertNotEqual(rc, 0, (values, console))
            self.assertNotIn('receipt=', text)
            self.assertNotIn('formatter_call=', console)

    def test_formatter_refuses_moved_and_dirty_source(self) -> None:
        for state in ('moved_before', 'moved_during', 'dirty_before', 'dirty_during'):
            rc, text, console = self.observed(self.producer, FORMAT_STATE=state)
            self.assertNotEqual(rc, 0, (state, console))
            self.assertNotIn('receipt=', text)
            self.assertIn('trusted_bundle=retained', console)

    def test_shared_receipt_avoids_duplicate_formatting_and_legacy_keeps_it(self) -> None:
        rc, _, console = self.observed(self.consumer)
        self.assertEqual(rc, 0, console)
        self.assertNotIn('formatter_call=', console)
        for scratch, shards in (('false', '2'), ('false', '1'), ('true', '1')):
            for exit_code in ('0', '19'):
                rc, _, console = self.observed(self.consumer, RECEIPT_OVERRIDE='',
                                               USE_SCRATCH=scratch, TEST_SHARDS=shards,
                                               FORMAT_EXIT=exit_code)
                self.assertEqual(rc, int(exit_code), console)
                self.assertEqual(console.count('formatter_call=fmt --check\n'), 1)

    def test_shared_receipt_refuses_stale_or_incompatible_handoffs(self) -> None:
        for values in ({'RECEIPT_OVERRIDE': 'not-a-receipt'},
                       {'RECEIPT_OVERRIDE': 'rustfmt-v0:foreign'},
                       {'GITHUB_REPOSITORY': 'foreign/repository'}, {'GITHUB_RUN_ID': '101'},
                       {'GITHUB_RUN_ATTEMPT': '2'}, {'FORMAT_CONTEXT_SHA': 'b' * 40},
                       {'FORMAT_STATE': 'moved_before'}, {'FORMAT_STATE': 'dirty_before'},
                       {'USE_SCRATCH': 'true'}, {'TEST_SHARDS': '1'}):
            rc, _, console = self.observed(self.consumer, **values)
            self.assertNotEqual(rc, 0, (values, console))
            self.assertNotIn('formatter_call=', console)

    def test_result_requires_a_current_receipt_only_for_full_proof(self) -> None:
        valid = f'rustfmt-v1:EffortlessMetrics/ripr-swarm:{HEAD}:100:1:1.100.0'
        self.assert_result(self.results(), True, 'selected implementation job succeeded')
        for receipt in ('', 'not-a-receipt', valid + '\n', valid.replace(HEAD, 'b' * 40),
                        valid.replace(':100:1:', ':101:1:'), valid.replace(':100:1:', ':100:2:'),
                        valid.replace(':1.100.0', ':1.95.0'),
                        valid.replace('EffortlessMetrics/ripr-swarm', 'foreign/repository')):
            self.assert_result(self.results(FORMATTING_RECEIPT=receipt),
                               False, 'formatting receipt is missing or invalid')
        self.assert_result(NativeAdmissionTests.admitted(self), True, 'current H admitted')
        self.assert_result(NativeAdmissionTests.admitted(self, FORMATTING_RECEIPT=valid),
                           False, 'cannot borrow a formatting receipt')
        self.assert_result(self.results(DOCS_ONLY='true', DOCS_GATE_RESULT='success',
                                        GITHUB_RESULT='skipped', GITHUB_TESTS_RESULT='skipped'),
                           True, 'docs-gate passed')
        self.assert_result(self.results(DOCS_ONLY='true', FORMATTING_RECEIPT=valid),
                           False, 'cannot borrow a formatting receipt')

    def test_receipt_order_and_validation_mutations_are_discriminated(self) -> None:
        lines = self.producer.splitlines()
        publish = next(line for line in lines if line.startswith("printf 'receipt="))
        changed = self.producer.replace(publish + '\n', '').replace(
            'cargo fmt --check\n', publish + '\ncargo fmt --check\n')
        self.assertNotEqual(changed, self.producer)
        rc, text, _ = self.observed(changed, FORMAT_EXIT='19')
        self.assertEqual(rc, 19)
        self.assertIn('receipt=', text, 'early publication violates the refusal control')
        check = '[[ "$NATIVE_FORMATTING_RECEIPT" == "$expected" ]]'
        self.assertEqual(self.consumer.count(check), 1)
        changed = self.consumer.replace(check, ':')
        rc, _, console = self.observed(changed, RECEIPT_OVERRIDE='not-a-receipt')
        self.assertEqual(rc, 0, console)
        self.assertNotIn('formatter_call=', console)
        rc, _, _ = self.observed(self.consumer, RECEIPT_OVERRIDE='not-a-receipt')
        self.assertNotEqual(rc, 0)


class FocusedEvidenceTests(unittest.TestCase):
    """#17709: execute the H Focused Tests evidence step against a real Git
    preview and a stub `gh` whose `--jq` expression runs through real jq."""

    STEP = 'Require a green Focused Tests run on the admitted head'
    REPO = 'EffortlessMetrics/ripr-swarm'
    BRANCH = 'claude/fix'

    @classmethod
    def setUpClass(cls) -> None:
        cls.script = step_block(WORKFLOW.read_text(encoding='utf-8'), cls.STEP)
        for tool in ('bash', 'git', 'jq'):
            if shutil.which(tool) is None:
                raise RuntimeError(f'{tool} is required for executed focused-evidence controls')

    EARLIER = 'e' * 40

    def run_step(self, changed: list[str], runs: list[dict], compare=None,
                 **overrides: str) -> tuple[int, str]:
        """`compare(files)` gets the preview's own change set as GitHub-shaped
        file rows and returns the compare body for EARLIER, or None to fail."""
        with tempfile.TemporaryDirectory(prefix='ripr-focused-') as directory:
            root = Path(directory)
            work, stub = root / 'work', root / 'bin'
            work.mkdir()
            stub.mkdir()
            env = {'PATH': f'{stub}:{os.environ.get("PATH", "")}', 'HOME': directory,
                   'LANG': 'C.UTF-8', 'GIT_CONFIG_NOSYSTEM': '1',
                   'GIT_AUTHOR_NAME': 'f', 'GIT_AUTHOR_EMAIL': 'f@example.invalid',
                   'GIT_COMMITTER_NAME': 'f', 'GIT_COMMITTER_EMAIL': 'f@example.invalid'}

            def git(*args: str) -> str:
                return subprocess.run(['git', *args], cwd=work, env=env, text=True,
                                      capture_output=True, check=True).stdout.strip()

            git('init', '-q', '-b', 'main')
            (work / 'README.md').write_text('base\n')
            # A product source that pins a repository file, as ripr's tests do.
            pin = work / 'crates/ripr/tests/pin.rs'
            pin.parent.mkdir(parents=True)
            pin.write_text('const A: &str = include_str!("../../../.github/actions/ripr-check/action.yml");\n'
                           'const B: &str = include_str!("../../../docs/CI.md");\n')
            git('add', '-A')
            git('commit', '-qm', 'base')
            base = git('rev-parse', 'HEAD')
            git('checkout', '-qb', 'pr')
            for path in changed:
                target = work / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text('changed\n')
            git('add', '-A')
            git('commit', '-qm', 'pr', '--allow-empty')
            head = git('rev-parse', 'HEAD')
            git('checkout', '-q', '--detach', base)
            git('merge', '-q', '--no-ff', '-m', 'preview', head)
            preview = git('rev-parse', 'HEAD')
            runs_file = root / 'runs.json'
            rows = [{'head_sha': head, 'event': 'workflow_dispatch', 'conclusion': 'success',
                     'head_branch': self.BRANCH, 'head_repository': {'full_name': self.REPO},
                     **run} for run in runs]
            runs_file.write_text(json.dumps({'workflow_runs': rows}))
            compare_file = root / 'compare.json'
            files = [{'filename': path, 'status': 'added', 'sha': git('rev-parse', f'{preview}:{path}')}
                     for path in changed]
            body = compare(files) if compare else None
            if body is not None:
                compare_file.write_text(json.dumps(body))
            gh = stub / 'gh'
            gh.write_text('#!/usr/bin/env bash\nset -eu\n[ "$1" = api ] && [ "$3" = --jq ] '
                          '|| { echo "unexpected gh call: $*" >&2; exit 9; }\n'
                          'printf "%s\\n" "$2" >> "$GH_CALLS"\n'
                          'case "$2" in\n'
                          f'  */compare/{base}...{self.EARLIER}) [ -f "$MOCK_COMPARE" ] || exit 1; jq -r "$4" "$MOCK_COMPARE" ;;\n'
                          '  */compare/*) exit 1 ;;\n'
                          '  *) jq -r "$4" "$MOCK_RUNS" ;;\n'
                          'esac\n')
            gh.chmod(0o755)
            env.update(GITHUB_SHA=preview, ADMITTED_HEAD=head, REPO=self.REPO,
                       HEAD_REF=self.BRANCH, HEAD_REPO=self.REPO, GH_TOKEN='x',
                       MOCK_RUNS=str(runs_file), MOCK_COMPARE=str(compare_file),
                       GH_CALLS=str(root / 'calls'))
            env.update({k: v.replace('{head}', head) for k, v in overrides.items()})
            done = subprocess.run(['bash', '--noprofile', '--norc', '-e', '-c', self.script],
                                  cwd=work, env=env, text=True, capture_output=True,
                                  timeout=20, check=False)
            calls = (root / 'calls').read_text() if (root / 'calls').exists() else ''
            if done.returncode == 0 and 'no package needs' not in done.stdout:
                self.assertIn(f'branch={self.BRANCH}&', calls)
                self.assertIn('status=success', calls)
            return done.returncode, done.stdout + done.stderr

    def title(self, packages: str, test_filter: str = 'all()', branch: str = BRANCH) -> dict:
        return {'display_title': f'Focused tests {branch} [{packages}] {test_filter}'}

    def test_admission_requires_green_all_run_covering_changed_packages(self) -> None:
        rust = ['crates/ripr/src/lib.rs']
        rc, out = self.run_step(rust, [self.title('ripr')])
        self.assertEqual(rc, 0, out)
        self.assertIn('focused evidence: Focused tests', out)
        rc, out = self.run_step(rust, [self.title('xtask ripr repo-policy')])
        self.assertEqual(rc, 0, out)
        rc, out = self.run_step(['.github/workflows/x.yml', 'tools/ci/x.py', 'policy/x.txt'],
                                [self.title('xtask repo-policy')])
        self.assertEqual(rc, 0, out)
        rc, out = self.run_step(['.github/actions/ripr-check/action.yml'],
                                [self.title('ripr xtask repo-policy')])
        self.assertEqual(rc, 0, out)
        rc, out = self.run_step(['changelog.d/1-x.md'], [])
        self.assertEqual(rc, 0, out)
        self.assertIn('no package needs focused evidence', out)
        refusals = {
            'no run': (rust, [], {}),
            'narrow filter': (rust, [self.title('ripr', 'test(/lsp::/)')], {}),
            'filter suffix': (rust, [self.title('ripr', 'all() - test(x)')], {}),
            'other package': (rust, [self.title('xtask')], {}),
            'package prefix': (rust, [self.title('ripr-contract')], {}),
            'contract needs ripr': (['crates/ripr-contract/src/lib.rs'],
                                    [self.title('ripr-contract')], {}),
            'manifest needs all': (['Cargo.lock'], [self.title('ripr xtask repo-policy')], {}),
            'workflow needs repo-policy': (['.github/workflows/x.yml'], [self.title('ripr xtask')], {}),
            'fixtures need ripr': (['fixtures/x/input.rs'], [self.title('xtask repo-policy')], {}),
            'action pinned by ripr': (['.github/actions/ripr-check/action.yml'],
                                      [self.title('xtask repo-policy')], {}),
            'docs need xtask': (['docs/X.md'], [self.title('ripr')], {}),
            'failed run': (rust, [{**self.title('ripr'), 'conclusion': 'failure'}], {}),
            'other head': (rust, [{**self.title('ripr'), 'head_sha': 'b' * 40}], {}),
            'other event': (rust, [{**self.title('ripr'), 'event': 'push'}], {}),
            'other branch': (rust, [{**self.title('ripr'), 'head_branch': 'main'}], {}),
            'other branch title': (rust, [self.title('ripr', branch='main')], {}),
            'fork repository': (rust, [{**self.title('ripr'),
                                        'head_repository': {'full_name': 'x/ripr-swarm'}}], {}),
            'fork head': (rust, [self.title('ripr')], {'HEAD_REPO': 'x/ripr-swarm'}),
            'admitted head not in preview': (rust, [self.title('ripr')], {'ADMITTED_HEAD': 'c' * 40}),
            'malformed admitted head': (rust, [self.title('ripr')], {'ADMITTED_HEAD': ''}),
        }
        for name, (changed, runs, overrides) in refusals.items():
            with self.subTest(refusal=name):
                rc, out = self.run_step(changed, runs, **overrides)
                self.assertNotEqual(rc, 0, out)
                self.assertIn('::error::', out)

    def test_earlier_head_with_the_same_change_set_carries_its_evidence(self) -> None:
        rust = ['crates/ripr/src/lib.rs', 'xtask/src/x.rs']
        earlier = {**self.title('ripr xtask'), 'head_sha': self.EARLIER}

        def body(files: list[dict], **edits) -> dict:
            return {'commits': [{'sha': 'f' * 40}, {'sha': self.EARLIER}], 'files': files, **edits}

        rc, out = self.run_step(rust, [earlier], compare=body)
        self.assertEqual(rc, 0, out)
        self.assertIn(f'focused evidence carried from {self.EARLIER}', out)
        refusals = {
            'comparison unreadable': lambda files: None,
            'other blob': lambda files: body([{**files[0], 'sha': '0' * 40}, *files[1:]]),
            'extra file': lambda files: body([*files, {'filename': 'z', 'status': 'added', 'sha': '1' * 40}]),
            'missing file': lambda files: body(files[1:]),
            'renamed': lambda files: body([{**files[0], 'status': 'renamed'}, *files[1:]]),
            'other status': lambda files: body([{**files[0], 'status': 'modified'}, *files[1:]]),
            'head not last commit': lambda files: body(files, commits=[{'sha': self.EARLIER}, {'sha': 'f' * 40}]),
            'no commits': lambda files: body(files, commits=[]),
            'truncated file list': lambda files: body(files * 150),
        }
        for name, compare in refusals.items():
            with self.subTest(refusal=name):
                rc, out = self.run_step(rust, [earlier], compare=compare)
                self.assertNotEqual(rc, 0, out)
                self.assertIn('::error::', out)
        for name, run in (('narrow title', {**self.title('ripr'), 'head_sha': self.EARLIER}),
                          ('failed run', {**earlier, 'conclusion': 'failure'}),
                          ('other branch', {**earlier, 'head_branch': 'main'})):
            with self.subTest(refusal=name):
                rc, out = self.run_step(rust, [run], compare=body)
                self.assertNotEqual(rc, 0, out)

    def test_docs_pinned_by_a_product_crate_need_that_crate(self) -> None:
        # The fixture's crates/ripr source embeds docs/CI.md but not docs/X.md.
        rc, out = self.run_step(['docs/X.md'], [self.title('xtask')])
        self.assertEqual(rc, 0, out)
        rc, out = self.run_step(['docs/CI.md'], [self.title('xtask')])
        self.assertNotEqual(rc, 0, out)
        rc, out = self.run_step(['docs/CI.md'], [self.title('ripr xtask')])
        self.assertEqual(rc, 0, out)

class DocsGateBaseTests(unittest.TestCase):
    """Execute the identity freeze against real local Git remotes, before Cargo."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='ripr-docs-base-')
        self.addCleanup(self.temp.cleanup)
        parent = Path(self.temp.name)
        self.root = parent / 'checkout'
        self.root.mkdir()
        self.remote = parent / 'origin.git'
        self.outputs = parent / 'outputs'
        self.env = {'PATH': os.environ.get('PATH', ''), 'HOME': self.temp.name,
                    'LANG': 'C.UTF-8', 'GIT_CONFIG_NOSYSTEM': '1',
                    'GITHUB_OUTPUT': str(self.outputs)}
        self.git('init', '-q', '--initial-branch=main')
        self.git('config', 'user.name', 'Fixture')
        self.git('config', 'user.email', 'fixture@example.invalid')
        self.git('config', 'commit.gpgsign', 'false')
        (self.root / 'source.rs').write_text('fn original() {}')
        self.old = self.commit('original')
        (self.root / 'source.rs').write_text('fn repaired() {}')
        self.base = self.commit('base product repair')
        self.git('init', '--bare', str(self.remote))
        self.git('remote', 'add', 'origin', str(self.remote))
        self.git('push', 'origin', f'{self.base}:refs/heads/main')
        (self.root / 'change.md').write_text('Changelog only')
        self.head = self.commit('docs candidate')
        self.git('update-ref', 'refs/remotes/origin/main', self.old)
        self.env.update(BASE_SHA=self.base, EXPECTED_G=self.head)

    def git(self, *args):
        return subprocess.run(['git', *args], cwd=self.root, env=self.env,
                              text=True, capture_output=True, check=True,
                              timeout=10).stdout.strip()

    def commit(self, message):
        self.git('add', '.')
        self.git('commit', '-qm', message)
        return self.git('rev-parse', 'HEAD')

    def execute_gate(self, **overrides):
        self.outputs.unlink(missing_ok=True)
        script = step_block(WORKFLOW.read_text(), 'Freeze docs qualification identities')
        return subprocess.run(['bash', '--noprofile', '--norc', '-e', '-c', script],
                              cwd=self.root, env={**self.env, **overrides}, text=True,
                              capture_output=True, timeout=10)

    def test_stale_main_does_not_select_inherited_rust_changes(self):
        result = self.execute_gate()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.outputs.read_text().splitlines(),
                         [f'protected_main={self.base}', f'base={self.base}', f'head={self.head}'])
        self.assertEqual(self.git('rev-parse', 'origin/main'), self.old)
        self.assertEqual(self.git('rev-parse', 'HEAD'), self.head)

    def test_binding_does_not_hide_real_rust_changes(self):
        # A speculative event base is not accepted main. The Rust scope owner
        # consumes both identities and tests the full per-entry union directly.
        self.git('--git-dir', str(self.remote), 'update-ref', 'refs/heads/main', self.old)
        result = self.execute_gate()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.outputs.read_text().splitlines(),
                         [f'protected_main={self.old}', f'base={self.base}', f'head={self.head}'])
        self.assertEqual(self.git('rev-parse', 'origin/main'), self.old)

    def test_workflow_binds_event_base_and_checked_out_integration(self):
        source = WORKFLOW.read_text()
        job = source.split('  docs-gate:\n', 1)[1].split('\n  result:', 1)[0]
        self.assertIn('BASE_SHA: ${{ github.event.pull_request.base.sha || github.event.merge_group.base_sha }}', job)
        self.assertIn('EXPECTED_G: ${{ github.sha }}', job)
        self.assertIn('timeout-minutes: 45', job)
        self.assertLess(job.index('Freeze docs qualification identities'), job.index('cargo fetch'))
        self.assertEqual(job.count('RIPR_DOCS_QUALIFICATION_SCOPE: target/ripr/reports/docs-qualification-scope.nul'), 4)
        for binding in ('RIPR_DOCS_PROTECTED_MAIN: ${{ steps.docs-scope.outputs.protected_main }}',
                        'RIPR_DOCS_EVENT_BASE: ${{ steps.docs-scope.outputs.base }}',
                        'RIPR_DOCS_EVENT_HEAD: ${{ steps.docs-scope.outputs.head }}'):
            self.assertEqual(job.count(binding), 4)
        self.assertEqual(job.count('cargo policy qualification-scope paths > "$changed"'), 2)
        self.assertIn('cargo policy qualification-scope capture', job)
        self.assertIn('cargo xtask precommit', job)
        self.assertNotIn('git update-ref', job)

    def test_invalid_base_or_checkout_refused_before_cargo(self):
        for overrides in ({'BASE_SHA': ''}, {'BASE_SHA': 'main'},
                          {'BASE_SHA': 'f' * 40}, {'EXPECTED_G': self.old}):
            with self.subTest(overrides=overrides):
                result = self.execute_gate(**overrides)
                self.assertNotEqual(result.returncode, 0)
                self.assertFalse(self.outputs.exists())
        self.git('remote', 'set-url', 'origin', str(self.remote) + '-missing')
        result = self.execute_gate()
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.outputs.exists(), 'a failed fresh fetch cannot reuse a cached main')

    def test_nonancestor_base_refused(self):
        unrelated = self.git('commit-tree', 'HEAD^{tree}', '-m', 'unrelated root')
        result = self.execute_gate(BASE_SHA=unrelated)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.outputs.exists())


if __name__ == '__main__':
    unittest.main()
