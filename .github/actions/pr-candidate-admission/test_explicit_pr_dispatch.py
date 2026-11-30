"""Execute the actual explicit-request workflow shells without creating a run.

Native API responses are fixture inputs; these controls establish source behavior,
not GitHub check attachment or hosted qualification.
"""
from __future__ import annotations

import copy
import json
import unittest

import test_history_sync_scope as controls

REPOSITORY = "EffortlessMetrics/ripr-swarm"
HEAD, BASE = "a" * 40, "b" * 40
REF = "refs/heads/fixture"
PR = {
    "number": 10, "state": "open", "draft": False, "changed_files": 1,
    "head": {"sha": HEAD, "ref": "fixture", "repo": {"full_name": REPOSITORY}},
    "base": {"sha": BASE, "ref": "main", "repo": {"full_name": REPOSITORY}},
    "labels": [{"name": "merge-ready"}],
}
GRAPH = {"data": {"repository": {"pullRequest": {
    "headRefOid": HEAD, "reviewDecision": "APPROVED", "mergeQueueEntry": None,
    "reviewThreads": {"nodes": [], "pageInfo": {"hasNextPage": False, "endCursor": None}},
}}}}


def run_record(event: str, identity: int = 100, number: int = 7,
               attempt: int = 1) -> dict:
    title = f"PR admission 10 {HEAD}" if event == "workflow_dispatch" else f"Merge-ready request {HEAD}"
    return {"id": identity, "run_number": number, "run_attempt": attempt,
            "head_sha": HEAD, "head_branch": "fixture", "event": event,
            "workflow_id": 7, "path": ".github/workflows/routed-rust.yml",
            "display_title": title, "repository": {"full_name": REPOSITORY}}


def page(*runs: dict, total: int | None = None) -> dict:
    return {"total_count": len(runs) if total is None else total, "workflow_runs": list(runs)}


# Every native call must hit this fixture boundary. Unknown calls refuse; no
# installed gh, credentials or network can turn a missing case into a pass.
API = r'''
export GITHUB_WORKSPACE="$PWD"
# All responses are immediate. The existing Result controls separately exercise
# the real GNU timeout; keep this wrapper inside the fixture's gh boundary.
timeout() {
  [ "$1" = --kill-after=1s ] && [ "$2" = 15s ] || return 92
  shift 2
  "$@"
}
gh() {
  [ "$1" = api ] || return 90
  shift
  [ "${1:-}" != --paginate ] || shift
  endpoint="$1"
  case "$endpoint" in
    "repos/$REPOSITORY/git/ref/heads/main")
      [ "$MOCK_MAIN_FAIL" = false ] || return 72
      printf '%s\n' "$MOCK_MAIN" ;;
    "repos/$REPOSITORY/pulls/10")
      if [[ " $* " == *' --include '* ]]; then
        printf 'HTTP/2.0 200 Fixture\ncontent-type: application/json\r\n\r\n'
      fi
      printf '%s\n' "$MOCK_PR" ;;
    "repos/$REPOSITORY/pulls/10/files?per_page=100") printf '%s\n' "$MOCK_FILES" ;;
    "repos/$REPOSITORY/actions/runs/100") printf '%s\n' "$MOCK_RUN" ;;
    "repos/$REPOSITORY/actions/workflows/7/runs?head_sha=$EXPECTED_HEAD&event="*)
      event="${endpoint#*&event=}"; event="${event%%&*}"
      number="${endpoint##*page=}"
      jq -e --arg event "$event" --arg number "$number" '.[$event][$number] // error("missing fixture page")' <<<"$MOCK_PAGES" ;;
    graphql) printf '%s\n' "$MOCK_GRAPH" ;;
    *) echo "unexpected native read: $endpoint" >&2; return 91 ;;
  esac
}
'''


class NativeFixture(controls.WorkflowFixture):
    def api_step(self, name: str, event: str = "workflow_dispatch", **overrides: str) -> tuple[int, str, str]:
        own = run_record(event)
        pages = {"pull_request": {"1": page()}, "workflow_dispatch": {"1": page()}}
        pages[event] = {"1": page(own)}
        values = {
            "REPOSITORY": REPOSITORY, "EVENT_NAME": event,
            "EVENT_SHA": HEAD, "EVENT_REF": REF,
            "NATIVE_WORKFLOW_SHA": HEAD,
            "NATIVE_WORKFLOW_REF": f"{REPOSITORY}/.github/workflows/routed-rust.yml@{REF}",
            "DISPATCH_MODE": "pr-admission", "DISPATCH_PR": "10", "DISPATCH_HEAD": HEAD,
            "PR_NUMBER": "10" if event == "pull_request" else "",
            "PR_HEAD_SHA": HEAD if event == "pull_request" else "",
            "PR_HEAD_REF": "fixture" if event == "pull_request" else "",
            "PR_BASE_REF": "main" if event == "pull_request" else "", "PR_LABELS": "merge-ready",
            "EXPECTED_HEAD": HEAD, "EXPECTED_HEAD_REF": "fixture",
            "EXPECTED_REQUEST": "100-1", "EXPECTED_QUEUE_ENTRY": "",
            "REQUEST_KIND": "pr-admission" if event == "workflow_dispatch" else event,
            "GITHUB_RUN_ID": "100", "GITHUB_RUN_ATTEMPT": "1",
            "ADMISSION_REASON": "admitted", "GROUP_HEAD_SHA": "", "GROUP_BASE_SHA": "",
            "GROUP_HEAD_REF": "", "CONSTITUENTS": "[]",
            "MOCK_PR": json.dumps(PR), "MOCK_FILES": '[{"filename":"docs/change.md"}]',
            "MOCK_MAIN": json.dumps({"ref": "refs/heads/main", "object": {"type": "commit", "sha": BASE}}),
            "MOCK_MAIN_FAIL": "false", "MOCK_RUN": json.dumps(own),
            "MOCK_PAGES": json.dumps(pages), "MOCK_GRAPH": json.dumps(GRAPH),
        } | overrides
        if name == "Recheck initially admitted eligibility":
            values["PR_NUMBER"] = overrides.get("PR_NUMBER", "10")
        return controls.execute(API + controls.step_block(self.source, name), values)

    def explicit_result(self, **overrides: str) -> tuple[int, str, str]:
        values = {
            "EVENT_NAME": "workflow_dispatch", "WORKFLOW_REF": REF,
            "EVENT_SHA": HEAD, "DISPATCH_MODE": "pr-admission", "DISPATCH_PR": "10",
            "DISPATCH_HEAD": HEAD, "ADMISSION_PR": "10", "ADMISSION_HEAD": HEAD,
            "REQUEST_KIND": "pr-admission", "REQUEST_BASE_REF": "main",
            "PROOF_PHASE": "admission", "TRUSTED_ADMISSION_GENERATION": "native-h-admission-v1",
            "TRUSTED_DISPATCH_GENERATION": "native-pr-dispatch-v1",
            "ADMISSION_HISTORY_SYNC": "not_requested", "RUN_CANCELLED": "false",
            "GITHUB_RESULT": "skipped", "GITHUB_TESTS_RESULT": "skipped",
            "DOCS_GATE_RESULT": "skipped", "VSCODE_SELECT_RESULT": "skipped",
            "VSCODE_E2E_RESULT": "skipped", "VSCODE_CHECK_RESULT": "skipped", "GITHUB_PR_EVIDENCE": "",
        } | overrides
        return self.results(**values)


class ExplicitPhaseControls(NativeFixture):
    def phase(self, **overrides: str) -> tuple[int, str, str]:
        values = {
            "EVENT_NAME": "workflow_dispatch", "LABEL_NAME": "",
            "REQUEST_KIND": "pr-admission", "REQUEST_BASE_REF": "main",
            "ADMISSION_STATUS": "admitted", "ADMISSION_REASON": "candidate_admitted",
            "HISTORY_SYNC_STATUS": "not_requested",
            "TRUSTED_ADMISSION_GENERATION": "native-h-admission-v1",
            "TRUSTED_DISPATCH_GENERATION": "native-pr-dispatch-v1",
        } | overrides
        return controls.execute(controls.step_block(self.source, "Select native proof phase"), values)

    def test_installed_explicit_request_selects_metadata_only_admission(self) -> None:
        self.assertEqual(self.phase()[:2], (0, "proof_phase=admission\n"))

    def test_each_protected_capability_is_required(self) -> None:
        for key in ("TRUSTED_ADMISSION_GENERATION", "TRUSTED_DISPATCH_GENERATION"):
            for value in ("", "future", "true", "native-pr-dispatch-v0"):
                with self.subTest(key=key, value=value):
                    self.assertNotEqual(self.phase(**{key: value})[0], 0)
                    self.assertNotEqual(self.explicit_result(**{key: value})[0], 0)

    def test_history_sync_never_uses_ordinary_dispatch(self) -> None:
        for change in ({"ADMISSION_REASON": "history_sync_admitted"},
                       {"HISTORY_SYNC_STATUS": "validated"},
                       {"HISTORY_SYNC_STATUS": "rejected"}):
            with self.subTest(change=change):
                self.assertNotEqual(self.phase(**change)[0], 0)
        live = copy.deepcopy(PR)
        live["labels"].append({"name": "history-sync"})
        rc, output, log = self.api_step("Resolve queued PR", MOCK_PR=json.dumps(live))
        self.assertNotEqual(rc, 0)
        self.assertIn("full legacy proof", log)
        self.assertNotIn("request_kind=pr-admission", output)

    def test_main_and_groups_keep_full_qualification(self) -> None:
        for event, kind in (("workflow_dispatch", "main-qualification"), ("merge_group", "merge_group")):
            self.assertEqual(self.phase(EVENT_NAME=event, REQUEST_KIND=kind)[:2],
                             (0, "proof_phase=qualification\n"))
        for kind in ("", "pull_request", "other"):
            self.assertNotEqual(self.phase(REQUEST_KIND=kind)[0], 0)


class ExplicitIdentityControls(NativeFixture):
    def test_dispatch_anchors_to_protected_main_not_candidate_h(self) -> None:
        rc, output, log = self.api_step("Select trusted admission source")
        self.assertEqual((rc, output), (0, f"sha={BASE}\n"), log)
        self.assertNotEqual(BASE, HEAD)

    def test_unreadable_or_malformed_main_has_no_candidate_fallback(self) -> None:
        for changes in ({"MOCK_MAIN_FAIL": "true"}, {"MOCK_MAIN": "{}"},
                        {"MOCK_MAIN": "not-json"},
                        {"MOCK_MAIN": json.dumps({"ref": "refs/heads/main", "object": {"type": "tag", "sha": BASE}})}):
            with self.subTest(changes=changes):
                rc, output, _ = self.api_step("Select trusted admission source", **changes)
                self.assertNotEqual(rc, 0)
                self.assertEqual(output, "")

    def test_native_workflow_and_branch_identity_cannot_be_inputs(self) -> None:
        cases = ({"EVENT_SHA": BASE}, {"NATIVE_WORKFLOW_SHA": BASE},
                 {"NATIVE_WORKFLOW_REF": f"{REPOSITORY}/.github/workflows/other.yml@{REF}"},
                 {"EVENT_REF": "refs/tags/fixture"}, {"EVENT_REF": "refs/heads/main"},
                 {"DISPATCH_PR": "01"}, {"DISPATCH_PR": ""}, {"DISPATCH_HEAD": "short"},
                 {"DISPATCH_MODE": ""}, {"DISPATCH_MODE": "other"}, {"REPOSITORY": "someone/else"})
        for changes in cases:
            with self.subTest(changes=changes):
                rc, output, _ = self.api_step("Select trusted admission source", **changes)
                self.assertNotEqual(rc, 0)
                self.assertEqual(output, "")

    def test_main_dispatch_requires_its_mode_and_no_pr_inputs(self) -> None:
        values = {"DISPATCH_MODE": "main-qualification", "DISPATCH_PR": "", "DISPATCH_HEAD": "",
                  "EVENT_REF": "refs/heads/main"}
        self.assertEqual(self.api_step("Select trusted admission source", **values)[:2], (0, f"sha={HEAD}\n"))
        for changes in ({"DISPATCH_PR": "10"}, {"DISPATCH_HEAD": HEAD}, {"EVENT_REF": REF}, {"DISPATCH_MODE": ""}):
            with self.subTest(changes=changes):
                self.assertNotEqual(self.api_step("Select trusted admission source", **(values | changes))[0], 0)

    def test_resolver_binds_live_pr_and_complete_docs_metadata(self) -> None:
        rc, output, log = self.api_step("Resolve queued PR")
        self.assertEqual(rc, 0, log)
        for binding in ("pr=10", f"head={HEAD}", "head_ref=fixture", "base_ref=main",
                        "request=100-1", "request_kind=pr-admission", "tip_docs_only=true"):
            self.assertIn(binding + "\n", output)
        for files in ([{"filename": "src/change.rs"}],
                      [{"filename": "docs/change.md", "previous_filename": "src/change.rs"}]):
            rc, output, log = self.api_step("Resolve queued PR", MOCK_FILES=json.dumps(files))
            self.assertEqual(rc, 0, log)
            self.assertIn("tip_docs_only=false\n", output)
        live = copy.deepcopy(PR)
        live["changed_files"] = 2
        rc, output, _ = self.api_step("Resolve queued PR", MOCK_PR=json.dumps(live))
        self.assertNotEqual(rc, 0)
        self.assertNotIn("tip_docs_only=true", output)

    def test_moved_closed_fork_retargeted_or_withdrawn_pr_refuses(self) -> None:
        for field, value in (("state", "closed"), ("draft", True), ("number", 11),
                             ("labels", []), ("changed_files", 0)):
            with self.subTest(field=field):
                live = copy.deepcopy(PR)
                live[field] = value
                self.assertNotEqual(self.api_step("Resolve queued PR", MOCK_PR=json.dumps(live))[0], 0)
        for side, field, value in (("head", "sha", BASE), ("head", "ref", "other"),
                                   ("base", "ref", "other"),
                                   ("head", "repo", {"full_name": "fork/repo"}),
                                   ("base", "repo", {"full_name": "fork/repo"})):
            with self.subTest(side=side, field=field):
                live = copy.deepcopy(PR)
                live[side][field] = value
                self.assertNotEqual(self.api_step("Resolve queued PR", MOCK_PR=json.dumps(live))[0], 0)


class ExplicitResultControls(NativeFixture):
    def test_exact_ordinary_h_admission_succeeds_without_products(self) -> None:
        self.assert_result(self.explicit_result(), True, "current H admitted")

    def test_missing_cut_review_currentness_or_metadata_cannot_pass(self) -> None:
        for key in ("ADMISSION_RESULT", "SOURCE_REVIEW_RESULT", "ELIGIBILITY_RESULT", "DOCS_DETECT_RESULT"):
            for value in ("failure", "cancelled", "skipped", ""):
                with self.subTest(key=key, value=value):
                    self.assertNotEqual(self.explicit_result(**{key: value})[0], 0)
        for changes in ({"ADMISSION_CUT_STATUS": "refused"}, {"ADMISSION_STATUS": "not_applicable"},
                        {"REQUEST_KIND": "main-qualification"}, {"ADMISSION_PR": "11"},
                        {"ADMISSION_HEAD": BASE}, {"PROOF_PHASE": "qualification"},
                        {"REQUEST_BASE_REF": "other"}, {"ADMISSION_HISTORY_SYNC": "validated"}):
            with self.subTest(changes=changes):
                self.assertNotEqual(self.explicit_result(**changes)[0], 0)

    def test_cancelled_or_unbound_native_invocation_cannot_pass(self) -> None:
        for changes in ({"RUN_CANCELLED": "true"}, {"EVENT_SHA": BASE}, {"DISPATCH_HEAD": BASE},
                        {"DISPATCH_PR": "01"}, {"DISPATCH_MODE": ""},
                        {"WORKFLOW_REF": "refs/heads/main"}, {"WORKFLOW_REF": "refs/tags/fixture"}):
            with self.subTest(changes=changes):
                self.assertNotEqual(self.explicit_result(**changes)[0], 0)

    def test_any_product_allocation_or_borrowed_evidence_refuses(self) -> None:
        for key in ("GITHUB_RESULT", "GITHUB_TESTS_RESULT", "DOCS_GATE_RESULT",
                    "VSCODE_SELECT_RESULT", "VSCODE_E2E_RESULT", "VSCODE_CHECK_RESULT"):
            for value in ("success", "failure", "cancelled", ""):
                with self.subTest(key=key, value=value):
                    self.assertNotEqual(self.explicit_result(**{key: value})[0], 0)
        self.assertNotEqual(self.explicit_result(GITHUB_PR_EVIDENCE="produced")[0], 0)

    def test_actual_product_guards_allocate_nothing_and_removal_is_detected(self) -> None:
        allocation = controls.NativeAdmissionTests()
        allocation.source = self.source
        for job in ("rust-github", "rust-github-tests", "docs-gate", "vscode-select", "vscode-e2e"):
            with self.subTest(job=job):
                self.assertFalse(allocation.allocated(job, EVENT_NAME="workflow_dispatch",
                                                      PROOF_PHASE="admission", SELECT_RESULT="skipped"))
        # A removed phase predicate on the actual hosted gate allocates work,
        # even though the terminal Result would subsequently reject that cost.
        start = self.source.index("\n  rust-github:\n")
        end = self.source.index("\n  rust-github-tests:\n")
        block = self.source[start:end]
        guard = "      needs.admission.outputs.proof_phase == 'qualification' &&\n"
        self.assertEqual(block.count(guard), 1)
        allocation.source = self.source[:start] + block.replace(guard, "") + self.source[end:]
        self.assertTrue(allocation.allocated("rust-github", EVENT_NAME="workflow_dispatch", PROOF_PHASE="admission"))

    def test_removing_manual_pr_from_terminal_guards_exposes_false_green(self) -> None:
        self.assertNotEqual(self.explicit_result(SOURCE_REVIEW_RESULT="skipped")[0], 0)
        guard = ' || [ "$explicit_pr" = true ]'
        self.assertEqual(self.source.count(guard), 1)
        original = self.source
        try:
            self.source = original.replace(guard, '')
            self.result = controls.step_block(self.source, "Summarize routed result")
            self.assertEqual(self.explicit_result(SOURCE_REVIEW_RESULT="skipped")[0], 0)
        finally:
            self.source = original
            self.result = controls.step_block(original, "Summarize routed result")

    def test_main_maintenance_still_needs_both_full_children(self) -> None:
        values = {"EVENT_NAME": "workflow_dispatch", "WORKFLOW_REF": "refs/heads/main",
                  "DISPATCH_MODE": "main-qualification", "REQUEST_KIND": "main-qualification",
                  "DISPATCH_PR": "", "DISPATCH_HEAD": "", "ADMISSION_STATUS": "not_applicable"}
        self.assert_result(self.results(**values), True, "selected implementation job succeeded")
        for key in ("GITHUB_RESULT", "GITHUB_TESTS_RESULT"):
            for value in ("failure", "skipped", "cancelled", ""):
                with self.subTest(key=key, value=value):
                    self.assertNotEqual(self.results(**(values | {key: value}))[0], 0)


class ExplicitSuccessionControls(NativeFixture):
    def check(self, event: str = "workflow_dispatch", **changes: str) -> tuple[int, str, str]:
        return self.api_step("Recheck initially admitted eligibility", event, **changes)

    def test_each_current_interface_accepts_its_exact_native_run(self) -> None:
        for event in ("pull_request", "workflow_dispatch"):
            result = self.check(event)
            self.assertEqual(result[0], 0, result)

    def test_newer_request_on_either_interface_revokes_even_if_failed_or_cancelled(self) -> None:
        for event in ("pull_request", "workflow_dispatch"):
            for successor_event in ("pull_request", "workflow_dispatch"):
                for conclusion in ("success", "failure", "cancelled", None):
                    with self.subTest(event=event, successor=successor_event, conclusion=conclusion):
                        own = run_record(event)
                        newer = run_record(successor_event, 101, 8) | {"conclusion": conclusion}
                        rows = {"pull_request": [], "workflow_dispatch": []}
                        rows[event].append(own)
                        rows[successor_event].append(newer)
                        pages = {key: {"1": page(*value)} for key, value in rows.items()}
                        result = self.check(event, MOCK_PAGES=json.dumps(pages))
                        self.assertNotEqual(result[0], 0, result)
                        self.assertIn("same_head_succession", result[2])

    def test_main_maintenance_other_branches_and_metadata_are_not_requests(self) -> None:
        others = [run_record("workflow_dispatch", 101, 8) | {"display_title": "Routed Rust Small main"},
                  run_record("workflow_dispatch", 102, 9) | {"head_branch": "other"},
                  run_record("workflow_dispatch", 103, 10) | {"display_title": f"PR admission 11 {HEAD}"},
                  run_record("pull_request", 104, 11) | {"display_title": "Label metadata 104"},
                  run_record("workflow_dispatch", 90, 2)]
        pages = {"pull_request": {"1": page(others[3])},
                 "workflow_dispatch": {"1": page(run_record("workflow_dispatch"), *[r for r in others if r["event"] == "workflow_dispatch"])}}
        result = self.check(MOCK_PAGES=json.dumps(pages))
        self.assertEqual(result[0], 0, result)

    def test_malformed_branch_or_path_cannot_hide_a_newer_request(self) -> None:
        for event, successor_event in (("pull_request", "workflow_dispatch"),
                                       ("workflow_dispatch", "pull_request")):
            for field in ("head_branch", "path"):
                for malformed in ("missing", None, 42, {}, ""):
                    with self.subTest(event=event, field=field, malformed=malformed):
                        newer = run_record(successor_event, 101, 8)
                        if malformed == "missing":
                            del newer[field]
                        else:
                            newer[field] = malformed
                        pages = {event: {"1": page(run_record(event))},
                                 successor_event: {"1": page(newer)}}
                        result = self.check(event, MOCK_PAGES=json.dumps(pages))
                        self.assertNotEqual(result[0], 0, result)
                        self.assertIn("same_head_succession", result[2])

    def test_wrong_run_head_branch_path_attempt_or_request_refuses(self) -> None:
        for key, value in (("head_sha", BASE), ("head_branch", "other"),
                           ("path", ".github/workflows/other.yml"), ("run_attempt", 2),
                           ("display_title", "Routed Rust Small main"), ("event", "pull_request")):
            with self.subTest(key=key):
                own = run_record("workflow_dispatch") | {key: value}
                self.assertNotEqual(self.check(MOCK_RUN=json.dumps(own))[0], 0)
        self.assertNotEqual(self.check(EXPECTED_REQUEST="99-1")[0], 0)
        self.assertNotEqual(self.check(GITHUB_RUN_ATTEMPT="2")[0], 0)

    def test_missing_or_truncated_other_interface_cannot_hide_a_successor(self) -> None:
        own = run_record("workflow_dispatch")
        newer = run_record("pull_request", 101, 8)
        valid = {"workflow_dispatch": {"1": page(own)},
                 "pull_request": {"1": page(total=1)}}
        self.assertNotEqual(self.check(MOCK_PAGES=json.dumps(valid))[0], 0)
        valid["pull_request"] = {"1": page(run_record("pull_request", 90, 2), total=2),
                                 "2": page(newer, total=2)}
        self.assertNotEqual(self.check(MOCK_PAGES=json.dumps(valid))[0], 0)
        del valid["pull_request"]
        self.assertNotEqual(self.check(MOCK_PAGES=json.dumps(valid))[0], 0)

    def test_late_history_label_or_branch_change_refuses(self) -> None:
        for change in ({"labels": []}, {"head": PR["head"] | {"ref": "other"}},
                       {"labels": PR["labels"] + [{"name": "history-sync"}]}):
            with self.subTest(change=change):
                self.assertNotEqual(self.check(MOCK_PR=json.dumps(PR | change))[0], 0)

    def test_same_event_only_mutant_misses_a_newer_legacy_request(self) -> None:
        pages = {"workflow_dispatch": {"1": page(run_record("workflow_dispatch"))},
                 "pull_request": {"1": page(run_record("pull_request", 101, 8))}}
        self.assertNotEqual(self.check(MOCK_PAGES=json.dumps(pages))[0], 0)
        guard = "local events=(pull_request workflow_dispatch)"
        self.assertEqual(self.source.count(guard), 1)
        original = self.source
        try:
            self.source = original.replace(guard, 'local events=("$EVENT_NAME")')
            result = self.check(MOCK_PAGES=json.dumps(pages))
            self.assertEqual(result[0], 0, result)
        finally:
            self.source = original


class ExplicitWiringControls(NativeFixture):
    def test_metadata_guards_and_native_identities_are_wired_in_their_steps(self) -> None:
        for name in ("Require source review disposition at request time", "Refuse unresolved review threads at request time"):
            section = self.source.split(f"      - name: {name}\n", 1)[1].split("\n      - ", 1)[0]
            self.assertIn("steps.entry.outputs.request_kind == 'pr-admission'", section)
        for name in ("Check out trusted admission bundle for the review recheck",
                     "Recheck source review disposition for the admitted head", "Recheck initially admitted eligibility"):
            section = self.source.split(f"      - name: {name}\n", 1)[1].split("\n      - ", 1)[0]
            self.assertIn("needs.admission.outputs.request_kind == 'pr-admission'", section)
        self.assertIn("NATIVE_WORKFLOW_SHA: ${{ github.workflow_sha }}", self.source)
        self.assertIn("NATIVE_WORKFLOW_REF: ${{ github.workflow_ref }}", self.source)
        self.assertIn("EXPECTED_HEAD_REF: ${{ needs.admission.outputs.head_ref }}", self.source)
        self.assertIn("DOCS_ONLY: ${{ steps.entry.outputs.tip_docs_only || needs.detect-docs-only.outputs.docs_only }}", self.source)
        self.assertIn("RUN_CANCELLED: ${{ job.status == 'cancelled' }}", self.source)
        self.assertNotIn("checks: write", self.source)
        self.assertNotIn("actions: write", self.source)
        self.assertNotIn("statuses: write", self.source)

    def test_cancelled_request_has_a_terminal_native_failure(self) -> None:
        guard = controls.step_block(self.source, "Refuse cancelled routed request")
        self.assertEqual(controls.execute(guard, {})[0], 1)
        self.assertEqual(guard.count("exit 1"), 1)
        self.assertEqual(controls.execute(guard.replace("exit 1", "true"), {})[0], 0)

    def test_dispatch_generation_comes_only_from_the_verified_base_action(self) -> None:
        action = (controls.ROOT / ".github/actions/pr-candidate-admission/action.yml").read_text()
        self.assertIn('echo "native_dispatch_generation=native-pr-dispatch-v1"', action)
        self.assertIn("value: ${{ steps.admit.outputs.native_dispatch_generation }}", action)
        self.assertIn("uses: ./.admission-trusted/.github/actions/pr-candidate-admission", self.source)
        self.assertIn("TRUSTED_DISPATCH_GENERATION: ${{ steps.candidate.outputs.native_dispatch_generation }}", self.source)
        self.assertIn("TRUSTED_DISPATCH_GENERATION: ${{ needs.admission.outputs.native_dispatch_generation }}", self.source)
        self.assertIn("ref: ${{ steps.trusted.outputs.sha }}", self.source)


if __name__ == "__main__":
    unittest.main()
