"""Executable refusal controls for the protected plan reader."""
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest

reader = runpy.run_path(str(Path(__file__).with_name("qualification_result.py")))
verify = reader["verify"]
REPO = "EffortlessMetrics/ripr-swarm"
HEAD = "a" * 40
BASE = "b" * 40
PACKED = "Ripr Rust Small tests on GitHub Hosted / Rust tests packed workspace"
GATE = "Ripr Rust Small on GitHub Hosted / Rust gates"
EVIDENCE = "Ripr Rust Small on GitHub Hosted / PR evidence"
PERL = "Ripr Rust Small on GitHub Hosted / Perl library tests"
VERIFY = "Ripr Rust Small tests on GitHub Hosted / Rust test shards verify"


def packet(docs=False, editor=False):
    env = dict(GITHUB_RUN_ID="123", GITHUB_RUN_ATTEMPT="1", GITHUB_SHA=HEAD,
               GITHUB_REPOSITORY=REPO, GITHUB_EVENT_NAME="merge_group", PROTECTED_MAIN=BASE)
    plan = dict(version="plan-v1", repository=REPO, event_name="merge_group", run_id="123",
                run_attempt="1", scope=dict(head=HEAD, protected_main=BASE), obligations=[],
                expected_results={"rust-github": "skipped" if docs else "success",
                                  "rust-github-tests": "skipped" if docs else "success",
                                  "docs-gate": "success" if docs else "skipped",
                                  "vscode-e2e": "success" if editor else "skipped"})
    steps = {"Admit PR Candidate": {"Compile and bind the protected qualification plan",
                                    "Preserve the issued plan for Result"}}
    if not docs:
        steps["Admit PR Candidate"].add("Format admitted integration before allocation")
        steps[PACKED] = {"Required Rust tests (concurrent native partitions)"}
        steps[VERIFY] = {"Upload combined test results"}
        steps[EVIDENCE] = {"Schema producer sweep of PR evidence"}
        steps[PERL] = {"Perl adapter library tests (lang-perl)"}
    if editor:
        steps["vscode extension e2e / vscode"] = {"Run npm ci"}
    for key, (job, step) in reader["STEPS"].items():
        owner = reader["OWNERS"][job]
        needed = plan["expected_results"][owner] == "success" and key not in {
            "repository.base_merge", "evidence.pr_exception"}
        if needed:
            steps.setdefault(job, set()).add(step)
        plan["obligations"].append(dict(id=f"product.{key}", producer=owner,
            disposition="execute" if needed else "not_applicable",
            result_key=f"{REPO}/{HEAD}/123/1/{owner}/product.{key}"))
    jobs = [
        dict(name=job, id=i, status="completed", conclusion="success", labels=["ubuntu-latest"],
             head_sha=HEAD, run_id=123, run_attempt=1, runner_id=i + 50,
             html_url=f"https://github.com/{REPO}/actions/runs/123/job/{i}",
             steps=[dict(name=s, status="completed", conclusion="success") for s in sorted(names)])
        for i, (job, names) in enumerate(steps.items(), 1)]
    return plan, dict(total_count=len(jobs), jobs=jobs), env


def encoded(plan, env):
    raw = json.dumps(plan).encode()
    env["PLAN_SHA"] = hashlib.sha256(raw).hexdigest()
    return raw


class QualificationResultTests(unittest.TestCase):
    def test_rust_docs_and_editor(self):
        for docs in (True, False):
            for editor in (True, False):
                plan, frame, env = packet(docs, editor)
                self.assertEqual(len(plan["obligations"]), 41)
                self.assertGreater(verify(encoded(plan, env), frame, env), 5)

    def test_success_cannot_cover_missing_or_failed_execution(self):
        for job, step in (
            (GATE, "Strict workspace Clippy"),
            (EVIDENCE, "PR evidence"),
            (EVIDENCE, "Schema producer sweep of PR evidence"),
            (PACKED, "Required Rust tests (concurrent native partitions)"),
            (PACKED, "Upload partition 2 results"),
            (PERL, "Perl adapter library tests (lang-perl)"),
            (VERIFY, "Check the shards are a complete, disjoint, green cover"),
            ("vscode extension e2e / vscode", "Run xvfb-run -a npm run test:e2e"),
            ("Ripr Docs Gate", "Doc/spec gates (full precommit table)"),
        ):
            plan, frame, env = packet(job == "Ripr Docs Gate", True)
            raw = encoded(plan, env)
            rows = next(j for j in frame["jobs"] if j["name"] == job)["steps"]
            selected = next(s for s in rows if s["name"] == step)
            for outcome in ("skipped", "neutral", "cancelled", "failure", None):
                selected["conclusion"] = outcome
                with self.assertRaisesRegex(ValueError, "unsuccessful step"):
                    verify(raw, frame, env)
            selected["conclusion"] = "success"
            rows.remove(selected)
            with self.assertRaisesRegex(ValueError, "unsuccessful step"):
                verify(raw, frame, env)
            rows.extend([selected, selected])
            with self.assertRaisesRegex(ValueError, "unsuccessful step"):
                verify(raw, frame, env)

    def test_wrong_source_attempt_runner_and_incomplete_listing(self):
        for key, wrong in (("head_sha", BASE), ("run_attempt", 2), ("run_id", 124),
                           ("labels", ["self-hosted"]), ("runner_id", 0), ("html_url", "foreign"),
                           ("conclusion", "cancelled")):
            plan, frame, env = packet()
            frame["jobs"][1][key] = wrong
            with self.assertRaises(ValueError):
                verify(encoded(plan, env), frame, env)
        plan, frame, env = packet()
        raw = encoded(plan, env)
        with self.assertRaisesRegex(ValueError, "digest"):
            verify(raw + b" ", frame, env)
        frame["jobs"].pop()
        with self.assertRaisesRegex(ValueError, "incomplete"):
            verify(raw, frame, env)
        frame["total_count"] -= 1
        with self.assertRaisesRegex(ValueError, "missing"):
            verify(raw, frame, env)

    def test_green_gates_cannot_stand_in_for_the_evidence_job(self):
        # #20606: both jobs share one producer result, so each is read by name.
        plan, frame, env = packet()
        raw = encoded(plan, env)
        frame["jobs"] = [job for job in frame["jobs"] if job["name"] != EVIDENCE]
        frame["total_count"] = len(frame["jobs"])
        with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {EVIDENCE}"):
            verify(raw, frame, env)
        gate = next(job for job in frame["jobs"] if job["name"] == GATE)
        gate["steps"].append(dict(name="PR evidence", status="completed", conclusion="success"))
        with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {EVIDENCE}"):
            verify(raw, frame, env)
        # A run without a PR subject owes no evidence, but its job still ran green.
        plan, frame, env = packet()
        for row in plan["obligations"]:
            if row["id"] == "product.evidence.pr":
                row["disposition"] = "not_applicable"
        self.assertGreater(verify(encoded(plan, env), frame, env), 5)
        for outcome in ("skipped", "failure", "cancelled"):
            plan, frame, env = packet()
            next(job for job in frame["jobs"] if job["name"] == EVIDENCE)["conclusion"] = outcome
            with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {EVIDENCE}"):
                verify(encoded(plan, env), frame, env)

    def test_green_gates_and_evidence_cannot_stand_in_for_the_perl_job(self):
        # #20606: the Perl library tests have their own job, read by name, and
        # owe their step on every Rust plan.
        self.assertEqual(reader["STEPS"]["rust.lang_perl"],
                         (PERL, "Perl adapter library tests (lang-perl)"))
        plan, frame, env = packet()
        raw = encoded(plan, env)
        frame["jobs"] = [job for job in frame["jobs"] if job["name"] != PERL]
        frame["total_count"] = len(frame["jobs"])
        evidence = next(job for job in frame["jobs"] if job["name"] == EVIDENCE)
        evidence["steps"].append(dict(name="Perl adapter library tests (lang-perl)",
                                      status="completed", conclusion="success"))
        with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {PERL}"):
            verify(raw, frame, env)
        for outcome in ("skipped", "failure", "cancelled"):
            plan, frame, env = packet()
            next(job for job in frame["jobs"] if job["name"] == PERL)["conclusion"] = outcome
            with self.assertRaisesRegex(ValueError, f"missing or unsuccessful job {PERL}"):
                verify(encoded(plan, env), frame, env)
        plan, frame, env = packet()
        for row in plan["obligations"]:
            if row["id"] == "product.rust.lang_perl":
                row["disposition"] = "not_applicable"
        next(job for job in frame["jobs"] if job["name"] == PERL)["steps"] = []
        with self.assertRaisesRegex(ValueError, "unsuccessful step"):
            verify(encoded(plan, env), frame, env)

    def test_rehashed_foreign_obligation_cannot_qualify(self):
        plan, frame, env = packet()
        plan["obligations"][0]["result_key"] += "/previous"
        with self.assertRaisesRegex(ValueError, "obligation key"):
            verify(encoded(plan, env), frame, env)
        del plan["obligations"][0]
        with self.assertRaisesRegex(ValueError, "obligation set"):
            verify(encoded(plan, env), frame, env)



inventory = runpy.run_path(str(Path(__file__).with_name("qualification_inventory.py")))
ledger = b"""[[allow]]
covered_by = ["cargo test -p xtask --bin xtask --locked --offline portable_consumer", "cargo xtask check-file-policy"]
covered_by_unix = ["cargo test -p ripr --locked --offline --test suite_n_p portable_consumer_packet::"]
covered_by_windows = ["cargo test -p xtask --test windows"]
[[allow]]
covered_by = ["cargo test -p ripr --lib", "cargo test -p ripr --test suite_n_p"]
"""


PACKET_TESTS = (
    "portable_consumer_packet::native_packet_analyzes_a_boundary_gap_without_path_or_compiler_fallback",
    "portable_consumer_packet::native_packet_pilot_consumes_the_summary_artifact",
)


def inventories(root, env, mutate=lambda doc: None, gate_mutate=lambda doc: None, *,
                fresh=True, packet_tests=PACKET_TESTS, **worker_settings):
    digest = inventory["digest"]
    policy = root / "policy"
    policy.mkdir()
    (root / "issued/ledger.toml").write_bytes(ledger)
    env.update(GATE_UPLOAD="14", RIPR_UPLOAD="15", NATIVE_DOWNLOAD="success",
               LEDGER_SHA=digest(ledger), LOCK_SHA="7" * 64)
    gate = [(1, "cargo test -p xtask --bin xtask --locked --offline portable_consumer", "all"),
            (1, "cargo test -p xtask --test windows", "windows")]
    ripr = [(1, "cargo test -p ripr --locked --offline --test suite_n_p portable_consumer_packet::", "unix"),
            (5, "cargo test -p ripr --lib", "all"), (5, "cargo test -p ripr --test suite_n_p", "all")]
    native = {"rust-build-meta":{"target-directory":"/build","build-script-out-dirs":{"ripr":"out"}},
              "rust-binaries":{}}
    files = {}
    for key, kind in [("ripr", "lib"), ("ripr::suite_n_p", "test")]:
        name = key.split("::")[-1]
        native["rust-binaries"][key] = {"kind":kind, "binary-name":name,
                                         "binary-path":"/deps/"+name, "package-id":"ripr"}
        files["/deps/"+name] = {"sha256":"3"*64}
    binaries = json.dumps(native).encode()
    files["target/nextest/ci/prepared/binaries.json"] = {"sha256":digest(binaries)}
    files.update({"/lib.so": {"sha256": "d" * 64}, "/extra.so": {"sha256": "e" * 64}})
    package = dict(sha256="c" * 64, units=[dict(fresh=True)])
    settings = dict(RIPR_PACKED_CRATE_ROOT="/ws/crates/ripr", RIPR_LIB_TEST_AREAS="")
    gate_subject = dict(job="rust-gates", workspace="/ws", build_settings=settings)
    gate_cli = dict(subject=gate_subject, product=package, libraries={"/lib.so": files["/lib.so"]})
    raw = json.dumps(gate_cli, sort_keys=True, separators=(",", ":")).encode()
    package.update(transfer="16:" + digest(raw), library_paths=["/lib.so"], units=[dict(fresh=fresh)])
    env["CLI_BINDING"] = package["transfer"] + ":" + package["sha256"]
    worker = dict(gate_subject, job="rust-test-shard", build_settings={**settings, **worker_settings})
    producer = json.dumps(dict(files=files, ripr_library_cfgs=[], package_cli=package,
                               subject=worker, native_libraries=["/lib.so", "/extra.so"])).encode()
    (policy / "binaries.json").write_bytes(binaries)
    (policy / "producer.json").write_bytes(producer)
    env["PRODUCER"] = digest(producer)
    listed = root / "policy-list" / "nextest" / "ci"
    listed.mkdir(parents=True)
    suite = [*packet_tests, "other_module::unrelated_case"]
    (listed / "list-all.txt").write_text("ripr case\n" + "".join(
        f"ripr::suite_n_p {case}\n" for case in suite))
    (listed / "run-context.txt").write_text(
        f"repository={REPO}\ncheckout_sha={HEAD}\nrun_id=123\nrun_attempt=1\nprofile=ci\n"
        f"shard=1/2\nproducer_sha256={env['PRODUCER']}\nnextest_exit=0\n")
    def declarations(data):
        return digest(json.dumps(data, separators=(",", ":")).encode())
    for side, declared in (("gate", gate), ("ripr", ripr)):
        prepared = side == "ripr"
        context = dict(schema="ripr.file-policy-native-receipt.v3", repository=REPO, checkout=HEAD,
                       tree=env["PLAN_TREE"], plan_digest=env["PLAN_SHA"], ledger_sha256=digest(ledger),
                       run="123", attempt="1", lock_sha256="7" * 64, gate_count=2, ripr_count=3,
                       gate_sha256=declarations(gate), ripr_sha256=declarations(ripr), side=side,
                       producer=env["PRODUCER"] if prepared else "",
                       status="prepared_verified" if prepared else "full_proof_pending")
        rows = [dict(line=n, command=c, declared_host=h,
                     selected=None if h == "windows" else ["case"]) for n, c, h in declared]
        rows[0]["selected"] = list(packet_tests) if prepared else sorted(inventory["PACKET"][side][2])
        if prepared:
            rows[2]["selected"] = suite.copy()
        products = [dict(kind=k, target=t, product=dict(package="ripr", executable="/deps/" + t,
                          sha256="3" * 64, build_script_out_dir="/build/out", library_cfgs=[]))
                    for k, t in [("lib", "ripr"), ("test", "suite_n_p")]] if prepared else None
        doc = dict(context=context, rows=rows, products=products, cargo="cargo 1", rustc="rustc 1", host="linux")
        if prepared:
            mutate(doc)
        else:
            rows[0]["listing"] = "".join(f"{case}: test\n" for case in rows[0]["selected"])
            gate_mutate(doc)
        raw = json.dumps(doc).encode()
        (policy / f"file-policy-native-{side}.json").write_bytes(raw)
        env[side.upper() + "_RECEIPT"] = json.dumps(dict(context, inventory_sha256=digest(raw)))


class InventoryTests(unittest.TestCase):
    def check_pair(self, mutate=lambda doc: None, oversized=None, damage=None, gate_mutate=lambda doc: None,
                   packet_tests=PACKET_TESTS, **overrides):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "issued").mkdir()
            env = dict(packet()[2], PLAN_TREE="c" * 40, PLAN_SHA="e" * 64, PRODUCER="d" * 64,
                       ONE="11", TWO="12", ARTIFACT_ID="10", VERIFIED="verified:13")
            inventories(root, env, mutate, gate_mutate, packet_tests=packet_tests)
            if damage:
                filename, missing = damage
                path = root / "policy" / filename
                if missing:
                    path.unlink()
                else:
                    path.write_bytes(path.read_bytes() + b" ")
            if oversized:
                with (root / "policy" / f"file-policy-native-{oversized}.json").open("r+b") as stream:
                    stream.truncate(64 * 1024 * 1024 + 1)
            return inventory["verify"](ledger, root / "policy", {**env, **overrides})

    def test_compatible_selectors_match_the_partition_one_workspace_listing(self):
        for filename, missing in (("list-all.txt", True), ("list-all.txt", False),
                                  ("run-context.txt", True), ("run-context.txt", False)):
            with self.subTest(filename=filename, missing=missing), self.assertRaises(ValueError):
                self.check_pair(damage=("../policy-list/nextest/ci/" + filename, missing))
        for index, names in [(1, ["other"]), (1, ["case", "extra"]), (2, ["case"]),
                             (2, list(PACKET_TESTS))]:
            with self.subTest(index=index, names=names), self.assertRaises(ValueError):
                self.check_pair(lambda doc: doc["rows"][index].update(selected=names))

    def test_packet_subjects_are_required_even_when_list_and_receipt_agree(self):
        for names in (PACKET_TESTS[:1], ["neighbor::" + s for s in PACKET_TESTS],
                      [s + "_neighbor" for s in PACKET_TESTS]):
            with self.subTest(names=names), self.assertRaisesRegex(ValueError, "wrong packet subjects"):
                self.check_pair(packet_tests=names)

    def test_packet_has_one_declaration_across_both_inventories(self):
        for host in ("unix", "linux", "windows", "macos"):
            for command in ("cargo test -p ripr --test portable_consumer_packet",
                            "cargo test -p xtask --bin xtask portable_consumer",
                            "cargo test -p ripr --offline  --locked --test suite_n_p portable_consumer_packet::",
                            "cargo test -p ripr --locked --offline --test suite_n_p portable_consumer_packet::"):
                mixed = ledger + f'[[allow]]\ncovered_by_{host} = ["{command}"]\n'.encode()
                with self.subTest(host=host, command=command), self.assertRaisesRegex(ValueError, "packet"):
                    inventory["partition"](mixed)

    def test_incompatible_native_filters_and_repeated_listings_must_agree(self):
        observed = {}
        check = inventory["check_selector"]
        cmd = "cargo test -p xtask --bin xtask"
        check(cmd, ["scope::a", "scope::b", "other"], observed, None)
        check(cmd + " --offline scope", ["scope::b", "scope::a"], observed, None)
        for suffix, names in [(" scope", ["different"]), (" scope", ["scope::a"]),
                              ("", ["other"]), (" --locked scope::b", ["scope::b", "scope::bad"])]:
            with self.subTest(suffix=suffix), self.assertRaises(ValueError):
                check(cmd + suffix, names, observed, None)

    def test_gate_names_must_come_from_its_own_native_output(self):
        for mutation in [lambda d: d["rows"][0]["selected"].append("portable_consumer::made_up"),
                         lambda d: d["rows"][0].pop("listing"),
                         lambda d: d["rows"][0].update(listing="portable_consumer::other: test\n")]:
            with self.assertRaisesRegex(ValueError, "gate listing"):
                self.check_pair(gate_mutate=mutation)

    def test_manifests_must_be_present_and_unchanged(self):
        for filename in ("producer.json", "binaries.json"):
            for missing in (False, True):
                with self.subTest(filename=filename, missing=missing), self.assertRaises(ValueError):
                    self.check_pair(damage=(filename, missing))

    def test_oversized_receipts_refused_before_decoding(self):
        for side in ("gate", "ripr"):
            with self.subTest(side=side), self.assertRaisesRegex(ValueError, "oversized native policy inventory"):
                self.check_pair(oversized=side)

    def test_both_inventories_required_and_bound_to_production(self):
        self.assertEqual(self.check_pair(), 5)
        for overrides in (dict(RIPR_UPLOAD="11"), dict(GATE_UPLOAD="15"), dict(LEDGER_SHA="0" * 64),
                          dict(RIPR_RECEIPT="{}"), dict(GITHUB_RUN_ATTEMPT="2"), dict(PRODUCER="f" * 64)):
            with self.assertRaises(ValueError):
                self.check_pair(**overrides)

    def test_rehashed_mutations_still_refused(self):
        def swap(doc):
            one, two = doc["products"]
            one["product"], two["product"] = two["product"], one["product"]

        def reassign(doc):
            for row in doc["products"]:
                row["product"].update(package="foreign")

        for mutate in (swap, reassign, lambda d: d["rows"].pop(), lambda d: d["rows"].reverse(),
                       lambda d: d["rows"][0].update(line=4), lambda d: d["context"].update(gate_count=1),
                       lambda d: d["rows"][0].update(selected=[]), lambda d: d.update(cargo="cargo 2"),
                       lambda d: d["rows"][0].update(selected=["other"]), lambda d: d["products"].pop(), lambda d: d["products"][0].update(target="unknown"),
                       lambda d: d["products"][0]["product"].update(sha256="1"*64),
                       lambda d: d["products"][0]["product"].update(executable="/deps/foreign"),
                       lambda d: d["products"][0]["product"].update(build_script_out_dir="/foreign"),
                       lambda d: d["products"][1]["product"].update(library_cfgs=["ripr_lib_test_area"])):
            with self.assertRaises(ValueError):
                self.check_pair(mutate)


if __name__ == "__main__":
    unittest.main()
