"""Execute history scope, native admission and formatting handoff controls.

These use the workflow's Bash with controlled job results and formatter exits,
not hosted GitHub or native rustfmt execution. No network, candidate code or
protected check publication is involved (#12437, #8198).
"""
from __future__ import annotations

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


def job_block(source: str, name: str) -> str:
    """Extract one top-level job; refuse missing or duplicated job markers."""
    marker = f'\n  {name}:\n'
    if source.count(marker) != 1:
        raise ValueError(f'exactly one job required: {name}')
    rest = source.split(marker, 1)[1]
    return re.split(r'\n  [A-Za-z0-9_-]+:\n', rest, maxsplit=1)[0]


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
                      GITHUB_TESTS_RESULT='success', POLICY_PREFLIGHT_RESULT='skipped',
                      GITHUB_PR_EVIDENCE='generated',
                      ADMISSION_HISTORY_SYNC='not_requested', ADMISSION_HEAD=HEAD,
                      HISTORY_SYNC_LIVE_RESULT='skipped',
                      WORKFLOW_REF='refs/pull/42/merge')
        receipt = f'rustfmt-v1:EffortlessMetrics/ripr-swarm:{HEAD}:100:1:1.100.0'
        values['EXPECTED_FORMATTING_RECEIPT'] = receipt
        full = (overrides.get('PROOF_PHASE', 'qualification'),
                overrides.get('DOCS_ONLY', 'false')) == ('qualification', 'false')
        values['FORMATTING_RECEIPT'] = receipt if full else ''
        values.update(overrides)
        if values['EVENT_NAME'] == 'merge_group' and 'POLICY_PREFLIGHT_RESULT' not in overrides:
            values['POLICY_PREFLIGHT_RESULT'] = 'success'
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
                      GITHUB_PR_EVIDENCE='')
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
                      SELECT_RESULT='success', SELECTED='true', CANCELLED='false',
                      POLICY_PREFLIGHT_RESULT='success')
        values.update(overrides)
        atoms = {
            'needs.admission.result': 'ADMISSION_RESULT',
            'needs.policy-preflight.result': 'POLICY_PREFLIGHT_RESULT',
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
                        'vscode-select': 'SELECT_RESULT',
                        'policy-preflight': 'POLICY_PREFLIGHT_RESULT'}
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
            observation = self.admitted(DOCS_ONLY=docs)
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

    def test_h_cannot_claim_allocated_or_borrowed_product_evidence(self) -> None:
        for name in ('POLICY_PREFLIGHT_RESULT', 'GITHUB_RESULT', 'GITHUB_TESTS_RESULT', 'DOCS_GATE_RESULT',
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


    def test_queue_preflight_failure_withholds_every_product_and_refuses_result(self) -> None:
        self.assertTrue(self.allocated('policy-preflight'))
        for status in ('failure', 'skipped', 'cancelled', ''):
            for docs in ('false', 'true'):
                with self.subTest(status=status, docs=docs):
                    for job in ('rust-github', 'rust-github-tests', 'docs-gate', 'vscode-e2e'):
                        self.assertFalse(self.allocated(job, POLICY_PREFLIGHT_RESULT=status,
                                                        DOCS_ONLY=docs), job)
                    self.assert_result(self.results(EVENT_NAME='merge_group', DOCS_ONLY=docs,
                                                    DOCS_GATE_RESULT='success',
                                                    POLICY_PREFLIGHT_RESULT=status),
                                       False, 'queue policy preflight did not succeed')
        for job, needs in (('rust-github', 'admission, detect-docs-only, policy-preflight'),
                           ('rust-github-tests', 'admission, detect-docs-only, policy-preflight'),
                           ('docs-gate', 'admission, detect-docs-only, policy-preflight'),
                           ('vscode-e2e', 'vscode-select, policy-preflight')):
            # Check the actual dependency line, including skipped-needs semantics.
            self.assertIn(f'    needs: [{needs}]', self.source.split(f'  {job}:\n', 1)[1].split('    steps:', 1)[0])

    def test_skipped_queue_preflight_preserves_non_group_qualification(self) -> None:
        for event in ('pull_request', 'workflow_dispatch', 'push'):
            self.assertFalse(self.allocated('policy-preflight', EVENT_NAME=event))
            for job in ('rust-github', 'rust-github-tests', 'vscode-e2e'):
                self.assertTrue(self.allocated(job, EVENT_NAME=event,
                                              POLICY_PREFLIGHT_RESULT='skipped'), job)
            self.assert_result(self.results(EVENT_NAME=event, WORKFLOW_REF='refs/heads/main'),
                               True, 'selected implementation job succeeded')
        self.assertTrue(self.allocated('docs-gate', EVENT_NAME='pull_request',
                                       DOCS_ONLY='true', POLICY_PREFLIGHT_RESULT='skipped'))
        self.assert_result(self.admitted(), True, 'current H admitted')
        self.assert_result(self.synced(), True, 'selected implementation job succeeded')


class FormattingPreflightTests(WorkflowFixture):
    @classmethod
    def setUpClass(cls) -> None:
        super().setUpClass()
        cls.gates = (ROOT / '.github/workflows/rust-gates.yml').read_text(encoding='utf-8')
        cls.producer = step_block(job_block(cls.source, 'admission'),
                                  'Format admitted integration before allocation')
        cls.consumer = step_block(job_block(cls.gates, 'rust-gates'), 'Formatting preflight')
        cls.preflight = step_block(job_block(cls.source, 'policy-preflight'),
                                   'Validate current formatting proof')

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
if [ "$RECEIPT_SUBJECT_KIND" = head ]; then
  NATIVE_FORMATTING_RECEIPT="rustfmt-v1:EffortlessMetrics/ripr-swarm:$head:100:1:1.100.0"
fi
if [ -n "$RECEIPT_TOOLCHAIN" ]; then
  NATIVE_FORMATTING_RECEIPT="${NATIVE_FORMATTING_RECEIPT%:*}:$RECEIPT_TOOLCHAIN"
fi
FORMATTING_RECEIPT=$NATIVE_FORMATTING_RECEIPT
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
                      RECEIPT_SUBJECT_KIND='', RECEIPT_TOOLCHAIN='',
                      USE_SCRATCH='false', TEST_SHARDS='2', DOCS_ONLY='false',
                      GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL='/dev/null')
        values.update(overrides)
        return execute(prefix + script, values)

    def check_wiring(self, source: str) -> None:
        admission = job_block(source, 'admission')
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
        self.assertEqual(admission.count('          cargo fmt --check\n'), 1)
        self.assertIn('native-formatting-receipt: ${{ needs.admission.outputs.formatting_receipt }}',
                      source)
        self.assertIn("format('rustfmt-v1:{0}:{1}:{2}:{3}:1.100.0', github.repository, "
                      "github.sha, github.run_id, github.run_attempt)", source)
        preflight = job_block(source, 'policy-preflight')
        self.assertIn('          DOCS_ONLY: ${{ needs.admission.outputs.docs_only }}', preflight)
        self.assertIn('          FORMATTING_RECEIPT: ${{ needs.admission.outputs.formatting_receipt }}',
                      preflight)
        proof = step_block(preflight, 'Validate current formatting proof')
        self.assertEqual(proof.count('cargo fmt --check\n'), 1)
        self.assertEqual(proof.count('[[ "$FORMATTING_RECEIPT" == "$expected" ]]'), 1)
        self.assertEqual(proof.count('[[ -z "$FORMATTING_RECEIPT" ]]'), 1)
        self.assertEqual(proof.count('[[ "$(git rev-parse HEAD)" == "$GITHUB_SHA" ]]'), 2)
        self.assertEqual(proof.count('git diff --quiet HEAD --'), 2)

    def test_formatter_wiring_blocks_product_fanout(self) -> None:
        self.check_wiring(self.source)
        for old, new in (
            ("steps.scope.outputs.docs_only == 'false'", "true"),
            ('EXPECTED_FORMATTING_SHA: ${{ github.sha }}',
             'EXPECTED_FORMATTING_SHA: ${{ steps.entry.outputs.head }}'),
            ('components: rustfmt', 'components: clippy'),
            ('needs.admission.outputs.formatting_receipt', "'invented'"),
            ('DOCS_ONLY: ${{ needs.admission.outputs.docs_only }}', 'DOCS_ONLY: true'),
            ('[[ "$FORMATTING_RECEIPT" == "$expected" ]]', ':'),
            ('[[ -z "$FORMATTING_RECEIPT" ]]', ':'),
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

        for state in ('moved_before', 'dirty_before', 'moved_during', 'dirty_during'):
            rc, text, console = self.observed(self.preflight, DOCS_ONLY='true',
                                               RECEIPT_OVERRIDE='', FORMAT_STATE=state)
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

        rc, text, console = self.observed(self.preflight)
        self.assertEqual(rc, 0, console)
        self.assertNotIn('formatter_call=', console)
        self.assertNotIn('receipt=', text)
        for exit_code in ('0', '19'):
            rc, text, console = self.observed(self.preflight, DOCS_ONLY='true',
                                               RECEIPT_OVERRIDE='', FORMAT_EXIT=exit_code)
            self.assertEqual(rc, int(exit_code), console)
            self.assertEqual(console.count('formatter_call=fmt --check\n'), 1)
            self.assertNotIn('receipt=', text)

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

        for values in ({'RECEIPT_OVERRIDE': ''}, {'RECEIPT_OVERRIDE': 'not-a-receipt'},
                       {'GITHUB_REPOSITORY': 'foreign/repository'}, {'GITHUB_RUN_ID': '101'},
                       {'GITHUB_RUN_ATTEMPT': '2'}, {'FORMAT_CONTEXT_SHA': 'b' * 40},
                       {'FORMAT_STATE': 'moved_before'}, {'FORMAT_STATE': 'dirty_before'},
                       {'DOCS_ONLY': ''}, {'DOCS_ONLY': 'unknown'}, {'DOCS_ONLY': 'true'},
                       {'RECEIPT_SUBJECT_KIND': 'head'}, {'RECEIPT_TOOLCHAIN': '1.95.0'}):
            rc, _, console = self.observed(self.preflight, **values)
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
        check = '[[ "$FORMATTING_RECEIPT" == "$expected" ]]'
        self.assertEqual(self.preflight.count(check), 1)
        changed = self.preflight.replace(check, ':')
        rc, _, console = self.observed(changed, RECEIPT_OVERRIDE='not-a-receipt')
        self.assertEqual(rc, 0, console)
        self.assertNotIn('formatter_call=', console)
        rc, _, _ = self.observed(self.preflight, RECEIPT_OVERRIDE='not-a-receipt')
        self.assertNotEqual(rc, 0)
        check = '[[ -z "$FORMATTING_RECEIPT" ]]'
        self.assertEqual(self.preflight.count(check), 1)
        changed = self.preflight.replace(check, ':')
        rc, _, console = self.observed(changed, DOCS_ONLY='true')
        self.assertEqual(rc, 0, console)
        self.assertEqual(console.count('formatter_call=fmt --check\n'), 1)
        rc, _, _ = self.observed(self.preflight, DOCS_ONLY='true')
        self.assertNotEqual(rc, 0)
        self.assertEqual(self.preflight.count('cargo fmt --check\n'), 1)
        changed = self.preflight.replace('cargo fmt --check\n', ':\n')
        rc, _, console = self.observed(changed, DOCS_ONLY='true',
                                       RECEIPT_OVERRIDE='', FORMAT_EXIT='19')
        self.assertEqual(rc, 0, console)
        self.assertNotIn('formatter_call=', console)
        rc, _, _ = self.observed(self.preflight, DOCS_ONLY='true',
                                 RECEIPT_OVERRIDE='', FORMAT_EXIT='19')
        self.assertEqual(rc, 19)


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
