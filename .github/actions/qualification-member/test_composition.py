"""Execute the pinned verifier shell from action.yml against real Git trees."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import yaml


HERE = Path(__file__).resolve().parent
VERIFIER = HERE.parent / "verify-merge-group-subject.yml"
if not VERIFIER.is_file():
    VERIFIER = HERE.parent / "verify-merge-group-subject" / "action.yml"


class GitComposition(unittest.TestCase):
    def test_exact_tree_and_substituted_tree(self):
        source = yaml.safe_load(VERIFIER.read_text())["runs"]["steps"][0]["run"]
        with tempfile.TemporaryDirectory(dir=HERE) as temp:
            work = Path(temp)
            def git(*args, input=None):
                proc = subprocess.run(["git",*args],cwd=work,input=input,text=True,capture_output=True,check=True)
                return proc.stdout.strip()
            git("init","-q")
            git("config","user.name","Fixture")
            git("config","user.email","fixture@example.invalid")
            path = work / "input"
            path.write_text("protected base\n")
            git("add","input")
            git("commit","-qm","base")
            base = git("rev-parse","HEAD")
            path.write_text("reviewed input\n")
            git("add","input")
            git("commit","-qm","head")
            head = git("rev-parse","HEAD")
            tree = git("rev-parse","HEAD^{tree}")
            group = git("commit-tree",tree,"-p",base,input="reviewed input (#19391)\n")
            ref = f"refs/heads/gh-readonly-queue/main/pr-19391-{base}"
            success_tree = tree
            for correct in (True, False):
                if not correct:
                    path.write_text("substituted group input\n")
                    git("add","input")
                    tree = git("write-tree")
                    group = git("commit-tree",tree,"-p",base,input="reviewed input (#19391)\n")
                git("checkout","--detach","-q",group)
                event = dict(action="checks_requested", repository=dict(full_name="EffortlessMetrics/ripr-swarm",node_id="R_kgDOSiSx0Q"),
                             merge_group=dict(base_ref="refs/heads/main",head_ref=ref,base_sha=base,head_sha=group))
                (work/"event.json").write_text(json.dumps(event))
                dest = work / ("valid.out" if correct else "bad.out")
                env = dict(os.environ,GITHUB_REPOSITORY=event["repository"]["full_name"],GITHUB_EVENT_NAME="merge_group",
                           GITHUB_EVENT_PATH=str(work/"event.json"),GITHUB_OUTPUT=str(dest),GITHUB_REF=ref,GITHUB_SHA=group,
                           GITHUB_RUN_ID="41",GITHUB_RUN_ATTEMPT="1",GITHUB_WORKFLOW_SHA=base,
                           ADMITTED_HEAD=head,ADMITTED_BASE=base,ADMITTED_SUBJECT=group,ADMITTED_TREE=tree,
                           ADMITTED_GENERATION=base,ADMITTED_REQUEST="41-1",CONSTITUENT_PR_NUMBER="19391",
                           CONSTITUENT_PR_NODE_ID="PR_kwDOSiSx0c8AAAABWRPDuQ",CONSTITUENT_HEAD=head)
                process = subprocess.run([sys.executable,"-I","-c",source],cwd=work,env=env,capture_output=True,text=True)
                if correct:
                    self.assertEqual(process.returncode,0,process.stderr)
                    output = dict(row.split("=",1) for row in dest.read_text().splitlines())
                    receipt = json.loads(output["subject_json"])
                    self.assertEqual((receipt["base"],receipt["head"],receipt["merge"],receipt["tree"]),
                                     (base,head,group,success_tree))
                    self.assertEqual(len(output["subject_identity"]),64)
                else:
                    self.assertNotEqual(process.returncode,0)
                    self.assertIn("not the admitted singleton",process.stderr)
                    self.assertFalse(dest.exists())


if __name__ == "__main__":
    unittest.main()
