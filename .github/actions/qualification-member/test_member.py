"""Native-shaped singleton replay. G, B, H, tree, queue entry and paths were observed on #19391.

Live eligibility and the dormant workflow's run family are fixture responses. The
archived run was routed-rust, not the separately accepted qualification root.
"""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import member


B = "d345ecc0c1a563f882cdd2cb4d7c54f4ee498c65"
H = "2efa6b4cb282cb7f3f8795f7f1a57c5e072c495c"
G = "71f1ef5cb4f378ea3a7cc60e31fc94c789daff7f"
T = "564db2de5e694c692a399157e4f7269949218757"
C = "c" * 40
N = 19391
NODE = "PR_kwDOSiSx0c8AAAABWRPDuQ"
ENTRY = "MQE_lQDOSiSx0c8AAAABWRPDuc4ABWODzgTVHA8"
RUN = 49110328236
REF = f"refs/heads/gh-readonly-queue/main/pr-{N}-{B}"
PATHS = [
    ".ripr/traceability.d/18139-typescript-assigned-headers.toml",
    "changelog.d/18139-typescript-assigned-headers.md",
    "crates/ripr/src/analysis/language/typescript/owners.rs",
    "crates/ripr/src/analysis/language/typescript/probe_shape.rs",
    "crates/ripr/src/analysis/language/typescript/tests/commonjs_function_header_tests.rs",
]
HERE = Path(__file__).resolve().parent


class Admission(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(dir=HERE)
        self.addCleanup(self.tmp.cleanup)
        self.repo = dict(id=member.REPO_ID,full_name=member.REPO,node_id="R_kgDOSiSx0Q")
        self.event = dict(action="checks_requested", repository=self.repo,
                          merge_group=dict(base_ref="refs/heads/main", head_ref=REF, head_sha=G, base_sha=B))
        self.env = dict(GITHUB_EVENT_NAME="merge_group", GITHUB_SHA=G, GENERATION=C, GITHUB_WORKFLOW_SHA=C,
                        GITHUB_REPOSITORY=member.REPO, GITHUB_REPOSITORY_ID=str(member.REPO_ID),
                        GITHUB_RUN_ID=str(RUN), GITHUB_RUN_ATTEMPT="1", GITHUB_REF=REF,
                        GITHUB_EVENT_PATH=str(Path(self.tmp.name)/"event.json"))
        self.pr = dict(number=N, state="open",draft=False,node_id=NODE,changed_files=len(PATHS),
                       head=dict(sha=H,repo=self.repo),base=dict(sha=B,ref="main",repo=self.repo),
                       labels=[dict(name="merge-ready")])
        self.graph = dict(id=NODE,headRefOid=H,reviewDecision="APPROVED",mergeQueueEntry=dict(id=ENTRY),
                          reviewThreads=dict(nodes=[dict(isResolved=True)],pageInfo=dict(hasNextPage=False,endCursor=None)))
        self.group_live = G
        self.base_live = B
        self.fetch = H
        self.git_parents = B
        self.run = dict(id=RUN, run_attempt=1, workflow_id=777,run_number=47005,
                        event="merge_group",head_sha=G, repository=self.repo,path=member.ROOT)
        self.history = [self.run]
        self.files = [dict(filename=p,status="modified") for p in PATHS]
        self.policy_drift = ""
        self.integration_files = None
        self.policy = dict(ADMISSION_STATUS="admitted", CUT_STATUS="admitted",
                           ADMISSION_GENERATION="native-h-admission-v1", HISTORY_SYNC_STATUS="not_requested",
                           ADMISSION_REASON="candidate_current_unique_bounded",PHASE="initial")

    def git(self,*args):
        if args == ("rev-parse","HEAD"): return G
        if args == ("rev-parse","HEAD^{tree}"): return T
        if args == ("-C","control","rev-parse","HEAD"): return C
        if args == ("show","-s","--format=%P",G): return self.git_parents
        if args == ("show","-s","--format=%s",G): return "TypeScript callback call results (#18139) (#19391)"
        if args == ("rev-parse","FETCH_HEAD"): return self.fetch
        if args == ("fetch","--quiet","--no-tags","origin",f"refs/pull/{N}/head"): return ""
        if args[0] == "diff": return self.policy_drift
        if args == ("rev-parse",B+":policy/release-hard-cut-admission.json"): return "a"*40
        if args == ("hash-object","--no-filters","policy/release-hard-cut-admission.json"): return "a"*40
        self.fail(str(args))

    def api(self,*args):
        url = args[0]
        prefix = f"repos/{member.REPO}/"
        if url == "graphql":
            return dict(data=dict(repository=dict(databaseId=member.REPO_ID,pullRequest=self.graph)))
        if url == prefix+f"pulls/{N}": return self.pr
        if url == prefix+f"pulls/{N}/files?per_page=100&page=1": return self.files
        if url == prefix+f"actions/runs/{RUN}": return self.run
        if url.startswith(prefix+"actions/workflows/777/runs?"): return dict(total_count=len(self.history),workflow_runs=self.history)
        if url == prefix+"git/ref/"+REF.removeprefix("refs/"): return dict(ref=REF,object=dict(type="commit",sha=self.group_live))
        if url == prefix+"git/ref/heads/main": return dict(ref="refs/heads/main",object=dict(type="commit",sha=self.base_live))
        self.fail(str(args))

    def observe(self):
        Path(self.env["GITHUB_EVENT_PATH"]).write_text(json.dumps(self.event))
        actual = self.integration_files
        if actual is None:
            actual = {p for row in self.files for p in [row["filename"],row.get("previous_filename")] if p}
        with patch.object(member,"integration_paths",return_value=actual), patch.object(member,"git",self.git), patch.object(member,"api",self.api):
            return member.observe(self.env)

    def seal(self,initial=None):
        observation = self.observe()
        env = {**self.policy, "OBSERVED":json.dumps(observation["observed"])}
        if initial is not None:
            env.update(PHASE="final", EXPECTED_MEMBER=json.dumps(initial))
        return member.seal(env)["member"]

    def test_observed_singleton_then_final(self):
        initial = self.seal()
        self.assertEqual(self.seal(initial),initial)
        self.assertEqual([initial[key] for key in ("pr","node","base","head","subject","tree","queue_entry","run")],
                         [N,NODE,B,H,G,T,ENTRY,RUN])
        self.assertEqual(self.observe()["members"],[dict(pr=N,head=H,queue_entry=ENTRY)])
        self.assertEqual(initial["docs_only"],"false")

    def test_withdrawn(self):
        self.graph["mergeQueueEntry"] = None
        with self.assertRaisesRegex(ValueError,"withdrawn"): self.observe()

    def test_requeued_same_head(self):
        initial = self.seal()
        self.graph["mergeQueueEntry"] = dict(id="replacement")
        with self.assertRaisesRegex(ValueError,"stale admission"): self.seal(initial)

    def test_moved_head(self):
        self.pr["head"]["sha"] = "e"*40
        with self.assertRaisesRegex(ValueError,"fetched PR head"): self.observe()

    def test_moved_destination(self):
        self.base_live = H
        with self.assertRaisesRegex(ValueError,"destination moved"): self.observe()

    def test_replaced_group(self):
        self.group_live = H
        with self.assertRaisesRegex(ValueError,"replaced group"): self.observe()

    def test_prefix_single_parent_is_not_destination(self):
        self.git_parents = H
        with self.assertRaisesRegex(ValueError,"unsupported prefix"): self.observe()

    def test_superseded_run(self):
        self.history.append({**self.run,"id":RUN+1,"run_number":self.run["run_number"]+1})
        with self.assertRaisesRegex(ValueError,"superseded run"): self.observe()

    def test_superseded_attempt(self):
        self.run["run_attempt"] = 2
        with self.assertRaisesRegex(ValueError,"attempt"): self.observe()

    def test_foreign_generation(self):
        self.env["GENERATION"] = H
        with self.assertRaisesRegex(ValueError,"generation changed"): self.observe()

    def test_policy_drift(self):
        self.policy_drift = ".github/actions/pr-candidate-admission/candidate_admission.py"
        with self.assertRaisesRegex(ValueError,"policy have diverged"): self.observe()

    def test_review_changed(self):
        self.graph["reviewDecision"]="CHANGES_REQUESTED"
        with self.assertRaisesRegex(ValueError,"review rejected"): self.observe()

    def test_unresolved(self):
        self.graph["reviewThreads"]["nodes"][0]["isResolved"] = False
        with self.assertRaisesRegex(ValueError,"unresolved"): self.observe()

    def test_embedded_previous_name(self):
        self.files = [dict(filename="docs/guide.md",previous_filename="docs/CI.md",status="renamed")]
        self.pr["changed_files"] = 1
        obs = self.observe()
        self.assertEqual((obs["docs-only"],obs["embedded-contract"]),("true","true"))
        self.files[0]["previous_filename"] = "crates/ripr/src/lib.rs"
        obs = self.observe()
        self.assertEqual((obs["docs-only"],obs["embedded-contract"]),("false","false"))

    def test_native_source_roster_does_not_describe_composed_tree(self):
        self.integration_files = set(PATHS) | {"crates/ripr/src/runtime.rs"}
        with self.assertRaisesRegex(ValueError,"differ on integration tree"): self.observe()

    def test_partial_files(self):
        self.files.pop()
        with self.assertRaisesRegex(ValueError,"incomplete changed paths"): self.observe()

    def test_label_change(self):
        initial = self.seal()
        self.pr["labels"].append(dict(name="run-vscode"))
        with self.assertRaisesRegex(ValueError,"stale admission"): self.seal(initial)

    def test_unbounded_or_exceptional_disposition(self):
        for key, value in (("CUT_STATUS","refused"),("ADMISSION_STATUS","refused"),("ADMISSION_GENERATION","other"),
                           ("ADMISSION_REASON","history_sync_admitted"),("ADMISSION_REASON","mechanical_relocation_admitted"),
                           ("ADMISSION_REASON","new_unknown_reason"),("HISTORY_SYNC_STATUS","validated")):
            with self.subTest(key=key,value=value), patch.dict(self.policy,{key:value}), self.assertRaises(ValueError):
                self.seal()

    def head_fixture(self):
        self.event = dict(action="synchronize",repository=self.repo,number=N,pull_request=self.pr)
        self.env.update(GITHUB_EVENT_NAME="pull_request",GITHUB_REF=f"refs/pull/{N}/merge")
        self.run.update(event="pull_request",head_sha=H)
        self.git_parents = f"{B} {H}"

    def test_late_label_and_ready_events(self):
        self.head_fixture()
        self.event.update(action="labeled", label={"name":"merge-ready"})
        self.assertEqual(self.seal()["head"],H)
        self.event["label"] = {"name":"needs-attention"}
        with self.assertRaisesRegex(ValueError,"unsupported admission event"): self.observe()
        self.event["action"] = "ready_for_review"
        self.assertEqual(self.seal()["head"],H)
        self.pr["draft"] = True
        with self.assertRaisesRegex(ValueError,"draft"): self.observe()

    def test_current_h_and_withdrawn_h(self):
        self.head_fixture()
        initial = self.seal()
        self.assertEqual(self.seal(initial)["queue_entry"],None)
        self.pr["labels"] = []
        with self.assertRaisesRegex(ValueError,"withdrawn"): self.observe()


if __name__ == "__main__":
    unittest.main()
