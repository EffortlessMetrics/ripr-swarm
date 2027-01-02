"""Disposable command-entry/ZIP controls; no hosted credentials or artifact execution."""
import copy
import hashlib
import importlib.util
import json
import os
import re
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest import mock
import warnings
import zipfile

SCRIPT = Path(__file__).with_name("shard-verifier-artifact.py").resolve()
ROOT = SCRIPT.parents[2]
SPEC = importlib.util.spec_from_file_location("verifier_artifact", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)
SHA = "1" * 40


def default_xtask_features():
    """The features Cargo enables for the real xtask driver, so the reader's pinned list cannot drift."""
    table = tomllib.loads((ROOT / "xtask/Cargo.toml").read_text(encoding="utf-8"))["features"]
    enabled, pending = set(), ["default"]
    while pending:
        name = pending.pop()
        if name in table and name not in enabled:
            enabled.add(name)
            pending.extend(table[name])
    return sorted(enabled)


class ExecutableArtifact(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.checkout = self.root / "checkout"
        (self.checkout / "tools/ci").mkdir(parents=True)
        shutil.copyfile(SCRIPT, self.checkout / "tools/ci" / SCRIPT.name)
        self.runner = self.root / "runner"
        self.runner.mkdir()
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.marker = self.root / "marker"
        self.expected = MODULE.identity("owner/repo", 27, 2, SHA)
        self.run = dict(id=27, run_attempt=2, repository=dict(id=42, full_name="owner/repo"),
                        head_repository=dict(id=42), head_sha="2" * 40)
        self.artifacts = []
        self.responses = {}
        self.payload = (f"#!{sys.executable}\n" + '''import json,os,sys
from pathlib import Path
with open(os.environ['MARKER'], 'a') as out:
 out.write(json.dumps(dict(path=sys.argv[0], args=sys.argv[1:], token=os.environ.get('GH_TOKEN'), github_token=os.environ.get('GITHUB_TOKEN'))) + '\\n')
Path('target/nextest/ci/shards-summary.txt').write_text('fixture summary\\n')
sys.exit(int(os.environ.get('STUB_EXIT', '0')))
''').encode()
        self._stub("git", '#!/bin/sh\nprintf "%s\\n" "' + SHA + '"\n')
        self._stub("gh", f"#!{sys.executable}\n" + '''import json,os,sys
from pathlib import Path
assert sys.argv[1:4] == ['api','--hostname','github.com']
endpoint=sys.argv[4]
root=Path(os.environ['FIXTURE'])
with (root/'requests').open('a') as log: log.write(endpoint+'\\n')
data=json.loads((root/'responses.json').read_text())
if data.get('error_endpoint') == endpoint:
 print(data['error_message'],file=sys.stderr)
 sys.exit(1)
if endpoint.endswith('/zip'):
 sys.stdout.buffer.write(Path(data[endpoint]).read_bytes())
else:
 result=data[endpoint]
 if endpoint.endswith('artifacts?per_page=100'): assert sys.argv[5:] == ['--paginate','--slurp']
 if endpoint.endswith('/runs/27') and (root/'requests').read_text().count(endpoint+'\\n') > 1:
  result=data.get('second_run',result)
 print(json.dumps(result))
''')
        self.env = dict(os.environ, PATH=str(self.bin) + os.pathsep + os.environ['PATH'],
                        MARKER=str(self.marker), FIXTURE=str(self.root), GH_TOKEN='read-only-fixture',
                        GITHUB_TOKEN='second-read-only-fixture', GITHUB_REPOSITORY='owner/repo',
                        GITHUB_RUN_ID='27', GITHUB_RUN_ATTEMPT='2', RUNNER_TEMP=str(self.runner),
                        ARTIFACT_PREFIX='proof', GITHUB_STEP_SUMMARY=str(self.root/'summary'))

    def _stub(self, name, body):
        path = self.bin / name
        path.write_text(body)
        path.chmod(0o700)

    def artifact(self, attempt=2, members=None, receipt_patch=None, name=None, artifact_id=None):
        artifact_id = artifact_id or 100 + len(self.artifacts)
        receipt = dict(self.expected, run_attempt=attempt, schema=1,
                       binary_sha256=hashlib.sha256(self.payload).hexdigest())
        receipt.update(receipt_patch or {})
        members = members if members is not None else [('xtask', self.payload, stat.S_IFREG | 0o644),
                                      ('identity.json', json.dumps(receipt).encode(), stat.S_IFREG | 0o644)]
        archive = self.root / f'{artifact_id}.zip'
        with warnings.catch_warnings():
            warnings.simplefilter('ignore', UserWarning)
            with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED) as output:
                for filename, data, mode in members:
                    member = zipfile.ZipInfo(filename)
                    member.create_system = 3
                    member.external_attr = mode << 16
                    output.writestr(member, data)
        metadata = dict(id=artifact_id, name=name or f'proof-xtask-{attempt}', expired=False,
                        size_in_bytes=archive.stat().st_size, digest='sha256:'+MODULE.digest(archive),
                        workflow_run=dict(id=27, head_sha=self.run['head_sha'], repository_id=42, head_repository_id=42))
        self.artifacts.append(metadata)
        self.responses[f'repos/owner/repo/actions/artifacts/{artifact_id}'] = metadata
        self.responses[f'repos/owner/repo/actions/artifacts/{artifact_id}/zip'] = str(archive)
        return metadata

    def execute(self, workflow=True):
        self.responses['repos/owner/repo/actions/runs/27'] = self.run
        self.responses['repos/owner/repo/actions/runs/27/artifacts?per_page=100'] = [dict(
            total_count=len(self.artifacts), artifacts=self.artifacts)]
        (self.root / 'responses.json').write_text(json.dumps(self.responses))
        if workflow:
            source = (ROOT / '.github/workflows/rust-test-shards.yml').read_text()
            step = source.split('      - name: Check the shards are a complete, disjoint, green cover\n')[1]
            lines = step.split('        run: |\n')[1].split('\n\n      - name:')[0].splitlines()
            command = '\n'.join(line[10:] for line in lines)
            args = ['bash', '-e', '-o', 'pipefail', '-c', command]
        else:
            args = [sys.executable, str(SCRIPT), 'launch', '--repository', 'owner/repo', '--run-id', '27',
                    '--attempt', '2', '--sha', SHA, '--prefix', 'proof', '--runner-temp', str(self.runner),
                    '--provenance', 'target/nextest/ci/verifier-artifact.json', '--', 'verify-test-shards']
        result = subprocess.run(args, cwd=self.checkout, env=self.env, text=True, capture_output=True, timeout=10)
        self.assertEqual(list(self.runner.iterdir()), [], 'temporary executable archive leaked')
        return result

    def refused(self, expected_error):
        result = self.execute()
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(expected_error, result.stderr)
        self.assertFalse(self.marker.exists(), 'refusal executed an artifact')

    def test_workflow_launches_single_exact_artifact_and_retains_identity(self):
        self.artifact()
        result = self.execute()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = [json.loads(row) for row in self.marker.read_text().splitlines()]
        self.assertEqual(len(calls), 1)
        self.assertTrue(Path(calls[0]['path']).is_relative_to(self.runner))
        self.assertEqual(calls[0]['args'][0], 'verify-test-shards')
        self.assertIsNone(calls[0]['token'])
        self.assertIsNone(calls[0]['github_token'])
        provenance = json.loads((self.checkout/'target/nextest/ci/verifier-artifact.json').read_text())
        self.assertEqual((provenance['artifact_id'], provenance['producer_attempt'], provenance['run_attempt']), (100,2,2))
        self.assertIn('/artifacts/100/zip', (self.root/'requests').read_text())

    def test_sparse_verifier_checkout_runs_only_the_group_launcher(self):
        workflow = (ROOT / '.github/workflows/rust-test-shards.yml').read_text()
        job = workflow.split('\n  rust-test-shards-verify:\n', 1)[1]
        checkout = job.split('      - uses:', 2)[1]
        inputs = dict(re.findall(r'^          ([a-z-]+): ([^\n]+)$', checkout, re.MULTILINE))
        paths = re.findall(r'^            (/\S+)$', checkout, re.MULTILINE)
        self.assertEqual(inputs['sparse-checkout'], '|')
        self.assertEqual(inputs['sparse-checkout-cone-mode'], 'false')
        self.assertEqual(inputs['persist-credentials'], 'false')
        (self.bin / 'git').unlink()  # Exercise the workflow's real HEAD lookup.

        def git(*args):
            return subprocess.check_output(['git', *args], cwd=self.checkout, text=True).strip()

        git('init', '--quiet')
        (self.checkout / 'Cargo.lock').write_text('source head\n')
        (self.checkout / 'tools/ci/other.py').write_text('# unrelated tool\n')
        (self.checkout / 'policy').mkdir()
        (self.checkout / 'policy/non-rust-allowlist.toml').write_text('')
        (self.checkout / 'policy/other.toml').write_text('')
        git('add', '.')
        commit = ('-c', 'user.name=fixture', '-c', 'user.email=fixture@example.invalid',
                  'commit', '--quiet', '--no-gpg-sign', '-m')
        git(*commit, 'source')
        source = git('rev-parse', 'HEAD')
        (self.checkout / 'Cargo.lock').write_text('queue composition\n')
        git('add', 'Cargo.lock')
        git(*commit, 'group')
        group = git('rev-parse', 'HEAD')
        git('sparse-checkout', 'set', '--no-cone', '--', *paths)
        materialized = [p for p in git('ls-files').splitlines() if (self.checkout / p).exists()]
        self.assertEqual(materialized, ['policy/non-rust-allowlist.toml', 'tools/ci/shard-verifier-artifact.py'])
        self.assertNotEqual(git('ls-tree', group, 'Cargo.lock'), git('ls-tree', source, 'Cargo.lock'))

        self.run['head_sha'] = group
        self.expected['checkout_sha'] = source
        self.artifact()
        self.refused('executable producer identity mismatch')
        self.artifacts.clear()
        self.expected['checkout_sha'] = group
        self.artifact()
        result = self.execute()
        self.assertEqual(result.returncode, 0, result.stderr)
        provenance = json.loads((self.checkout / 'target/nextest/ci/verifier-artifact.json').read_text())
        self.assertEqual(provenance['checkout_sha'], group)

    def test_earlier_reuse_and_numeric_attempt_order(self):
        self.expected['run_attempt'] = self.run['run_attempt'] = 11
        self.env['GITHUB_RUN_ATTEMPT'] = '11'
        for attempt in [2, 10, 1]: self.artifact(attempt)
        result = self.execute()
        self.assertEqual(result.returncode, 0, result.stderr)
        provenance = json.loads((self.checkout/'target/nextest/ci/verifier-artifact.json').read_text())
        self.assertEqual((provenance['producer_attempt'], provenance['run_attempt']), (10,11))

    def test_shadow_in_candidate_checkout_is_ignored(self):
        self.artifact()
        shadow = self.checkout/'xtask-binary/zz/xtask'
        shadow.parent.mkdir(parents=True)
        shadow.write_text('#!/bin/sh\nexit 99\n')
        self.assertEqual(self.execute().returncode, 0)
        self.assertEqual(shadow.read_text(), '#!/bin/sh\nexit 99\n')

    def test_no_download_cannot_use_preseeded_shadow(self):
        shadow = self.checkout/'xtask-binary/zz/xtask'
        shadow.parent.mkdir(parents=True)
        shadow.write_bytes(self.payload)
        self.refused('no executable artifact')

    def test_future_attempt_refuses(self):
        self.artifact(1)
        self.artifact(3)
        self.refused('future executable artifact')

    def test_noncanonical_suffixes(self):
        for suffix in ['0','01','-1','one','2.0','2-old','2\n']:
            with self.subTest(suffix=suffix):
                self.artifacts.clear()
                self.artifact(name='proof-xtask-'+suffix)
                self.refused('noncanonical positive identity')

    def test_duplicate_attempt_refuses(self):
        self.artifact()
        self.artifact()
        self.refused('ambiguous executable artifact attempt')

    def test_missing_latest_member_never_falls_back(self):
        self.artifact(1)
        self.artifact(2, members=[('identity.json',b'{}',stat.S_IFREG)])
        self.refused('exactly xtask and identity.json')

    def test_member_ambiguity_and_substitution(self):
        valid_receipt = json.dumps(dict(self.expected,schema=1,binary_sha256=hashlib.sha256(self.payload).hexdigest())).encode()
        normal = [('xtask',self.payload,stat.S_IFREG), ('identity.json',valid_receipt,stat.S_IFREG)]
        variants = [normal + [('nested/xtask',self.payload,stat.S_IFREG)], normal + [normal[0]],
                    [('xtask/',b'x',stat.S_IFDIR),normal[1]],
                    [('xtask',self.payload,stat.S_IFLNK),normal[1]],
                    [normal[0],('identity.json',valid_receipt,stat.S_IFLNK)],
                    [('xtask',self.payload,stat.S_IFIFO),normal[1]],
                    [('../xtask',self.payload,stat.S_IFREG),normal[1]]]
        for members in variants:
            with self.subTest(names=[m[0] for m in members]):
                self.artifacts.clear()
                self.artifact(members=members)
                result = self.execute()
                self.assertNotEqual(result.returncode,0)
                self.assertFalse(self.marker.exists())

    def test_wrong_producer_identity(self):
        for key,value in [('repository','wrong/repo'),('run_id',28),('run_attempt',1),('checkout_sha','3'*40),('run_id',True),('binary_sha256','0'*64)]:
            with self.subTest(field=key):
                self.artifacts.clear()
                self.artifact(receipt_patch={key:value})
                result=self.execute()
                self.assertNotEqual(result.returncode,0)
                self.assertFalse(self.marker.exists())

    def test_wrong_run_metadata(self):
        self.artifact()['workflow_run']['head_sha'] = '9'*40
        self.refused('wrong artifact run/source')

    def test_digest_mismatch(self):
        self.artifact()['digest'] = 'sha256:'+'0'*64
        self.refused('artifact digest mismatch')

    def test_missing_digest(self):
        self.artifact()['digest'] = None
        self.refused('missing artifact digest')

    def test_expired_latest_never_falls_back(self):
        self.artifact(1)
        self.artifact(2)['expired'] = True
        self.refused('selected executable artifact expired')

    def test_attempt_superseded_before_launch(self):
        self.artifact()
        self.responses['second_run'] = dict(self.run,run_attempt=3)
        self.refused('run superseded before launch')

    def test_artifact_metadata_changed(self):
        artifact=self.artifact()
        self.responses['repos/owner/repo/actions/artifacts/100'] = dict(artifact, name='different')
        self.refused('artifact metadata changed')

    def test_native_failure_propagates_and_cleans_up(self):
        self.artifact()
        self.env['STUB_EXIT']='42'
        result=self.execute()
        self.assertEqual(result.returncode,42,result.stderr)
        self.assertEqual(len(self.marker.read_text().splitlines()),1)

    def test_unsafe_runner_temp(self):
        self.artifact()
        inside=self.checkout/'temp'; inside.mkdir()
        self.env['RUNNER_TEMP']=str(inside)
        self.refused('runner temp must be outside checkout')
        link=self.root/'linked';link.symlink_to(self.runner,target_is_directory=True)
        self.env['RUNNER_TEMP']=str(link)
        self.refused('invalid runner temporary directory')

    def test_producer_workflow_ignores_restored_target_directory(self):
        source=(ROOT/'.github/workflows/rust-test-shards.yml').read_text()
        step=source.split('      - name: Retain the xtask binary for the verify job\n')[1]
        lines=step.split('        run: |\n')[1].split('\n\n      - name:')[0].splitlines()
        command='\n'.join(line[10:] for line in lines)
        built=self.checkout/'target/debug/xtask';built.parent.mkdir(parents=True);built.write_bytes(self.payload)
        stale=self.checkout/'target/xtask-binary/xtask';stale.parent.mkdir();stale.write_bytes(b'stale cached executable')
        self._stub('strip',f'#!{sys.executable}\nimport sys,shutil\nassert sys.argv[1:3]==["--strip-debug","-o"]\nshutil.copyfile(sys.argv[4],sys.argv[3])\n')
        upload_temp=self.root/'producer-temp';upload_temp.mkdir()
        output=self.root/'producer-output'
        env=dict(self.env,RUNNER_TEMP=str(upload_temp),GITHUB_OUTPUT=str(output))
        for _ in range(2):
            result=subprocess.run(['bash','-e','-o','pipefail','-c',command],cwd=self.checkout,env=env,capture_output=True,text=True,timeout=10)
            self.assertEqual(result.returncode,0,result.stderr)
        paths=[Path(line.removeprefix('path=')) for line in output.read_text().splitlines()]
        self.assertEqual(len(set(paths)),2)
        self.assertTrue(all(path.is_relative_to(upload_temp) for path in paths))
        self.assertEqual(stale.read_bytes(),b'stale cached executable')
        for path in paths:
            self.assertEqual({p.name for p in path.iterdir()},{'xtask','identity.json'})
            self.assertFalse((path.parent/'xtask-stripped').exists())
        self.artifact(members=[(p.name,p.read_bytes(),stat.S_IFREG) for p in paths[0].iterdir()])
        self.assertEqual(self.execute().returncode,0)

    def test_retain_command_then_real_zip_roundtrip(self):
        binary=self.root/'built-xtask'; binary.write_bytes(self.payload)
        destination=self.root/'producer'
        result=subprocess.run([sys.executable,str(SCRIPT),'retain','--repository','owner/repo','--run-id','27',
            '--attempt','2','--sha',SHA,'--binary',str(binary),'--destination',str(destination)],capture_output=True,text=True)
        self.assertEqual(result.returncode,0,result.stderr)
        self.artifact(members=[(p.name,p.read_bytes(),stat.S_IFREG) for p in destination.iterdir()])
        self.assertEqual(self.execute().returncode,0)
        with self.assertRaises(FileExistsError): MODULE.retain(binary,destination,self.expected)
        link=self.root/'link'; link.symlink_to(binary)
        with self.assertRaisesRegex(ValueError,'regular'): MODULE.retain(link,self.root/'other',self.expected)

    def test_extraction_refuses_existing_directory_or_symlink(self):
        artifact=self.artifact()
        archive=self.root/'100.zip'
        directory=self.root/'already'; directory.mkdir()
        link=self.root/'link';link.symlink_to(directory,target_is_directory=True)
        for dest in [directory,link]:
            with self.assertRaises(FileExistsError): MODULE.unpack(archive,dest,artifact,self.expected)
        self.assertEqual(list(directory.iterdir()),[])

    def test_download_errors_do_not_log_signed_urls(self):
        self.artifact()
        self.responses['error_endpoint']='repos/owner/repo/actions/artifacts/100/zip'
        self.responses['error_message']='403 https://storage.invalid/payload?sig=BEARER_SECRET'
        result=self.execute()
        self.assertNotEqual(result.returncode,0)
        self.assertIn('GitHub artifact read failed',result.stderr)
        self.assertNotIn('BEARER_SECRET',result.stderr+result.stdout)
        self.assertNotIn('storage.invalid',result.stderr+result.stdout)
        self.assertFalse(self.marker.exists())

    def test_zip_permission_bits_without_type_are_regular(self):
        receipt=json.dumps(dict(self.expected,schema=1,binary_sha256=hashlib.sha256(self.payload).hexdigest())).encode()
        self.artifact(members=[('xtask',self.payload,0o644),('identity.json',receipt,0o644)])
        self.assertEqual(self.execute().returncode,0)

    def test_digest_streams_multiple_chunks(self):
        payload=bytes(range(256))*1025
        path=self.root/'multi-chunk';path.write_bytes(payload)
        self.assertEqual(MODULE.digest(path),hashlib.sha256(payload).hexdigest())

    def test_inventory_completeness_and_duplicate_ids(self):
        artifact=self.artifact()
        for pages in [[dict(total_count=2,artifacts=[artifact])],
                      [dict(total_count=2,artifacts=[artifact,artifact])]]:
            with self.assertRaises(ValueError): MODULE.select(pages,self.expected,'proof',self.run)


class PackedLink(unittest.TestCase):
    def test_real_build_script_limits_link_arg_to_opted_in_linux_tests(self):
        # Compile just the Cargo build script. No workspace or CLI build.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            driver = root / "build-script"
            subprocess.run(["rustc", "--edition=2024", ROOT / "crates/ripr/build.rs", "-o", driver],
                           check=True, timeout=30)
            env = dict(PATH=os.environ["PATH"], CARGO_MANIFEST_DIR=str(root),
                       TARGET="x86_64-unknown-linux-gnu", PROFILE="debug", RIPR_PACKED_TESTS_ROOT=str(root))

            def flags(**changes):
                out = subprocess.check_output([driver], cwd=root, text=True, env={**env, **changes}, timeout=5)
                self.assertIn("cargo:rerun-if-env-changed=RIPR_PACKED_TESTS_ROOT", out.splitlines())
                return [line for line in out.splitlines() if "rustc-link-arg" in line]

            self.assertEqual(flags(), [])  # package without test targets
            (root / "tests").mkdir()
            self.assertEqual(flags(), [])
            (root / "tests/.ignored.rs").touch()
            self.assertEqual(flags(), [])
            (root / "tests/integration.rs").write_text("#[test] fn present() {}")
            self.assertEqual(flags(), ["cargo:rustc-link-arg-tests=-Wl,-s"])
            self.assertEqual(flags(RIPR_PACKED_TESTS_ROOT=""), [])
            self.assertEqual(flags(RIPR_PACKED_TESTS_ROOT=str(root / "nested")), [])
            self.assertEqual(flags(TARGET="aarch64-apple-darwin"), [])
            self.assertEqual(flags(PROFILE="release"), [])

    def test_shard_link_setting_yields_to_the_test_profile_and_debug_overrides(self):
        import textwrap
        source = (ROOT / ".github/workflows/rust-test-shards.yml").read_text()
        before, marker, rest = source.partition("      - name: Select link settings for the integration tests\n")
        self.assertTrue(marker)
        self.assertIn("      - uses: actions/checkout@", before)
        self.assertIn("      - name: Restore landed dependency seed", rest)
        self.assertEqual(source.count("RIPR_PACKED_TESTS_ROOT"), 1)
        start = "        run: |\n          python3 -I - <<'PY'\n"
        self.assertTrue(rest.startswith(start))
        script = textwrap.dedent(rest[len(start):].split("\n          PY\n", 1)[0])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            out = root / "env"

            def setting(profile="debug=0", **overrides):
                (root / "Cargo.toml").write_text("[profile.test]\n" + profile + "\n")
                out.write_text("existing=1\n")
                env = {k: v for k, v in os.environ.items() if not k.startswith("CARGO_PROFILE_") and k != "RIPR_PACKED_TESTS_ROOT"}
                subprocess.run([sys.executable, "-I", "-"], input=script, cwd=root, text=True, check=True,
                               env={**env, **overrides, "GITHUB_ENV": str(out)}, timeout=10)
                return out.read_text().splitlines()

            self.assertEqual(setting(), ["existing=1", f"RIPR_PACKED_TESTS_ROOT={root / 'crates/ripr'}"])
            for profile in ("", 'debug="line-tables-only"', 'debug=0\nstrip="symbols"', 'debug=0\nstrip="none"'):
                self.assertEqual(setting(profile), ["existing=1"])
            self.assertEqual(setting(CARGO_PROFILE_TEST_DEBUG="line-tables-only"), ["existing=1"])
            self.assertEqual(setting(CARGO_PROFILE_TEST_STRIP="none"), ["existing=1"])
            inherited = str(root / "crates/ripr")
            for key in ("CARGO_PROFILE_TEST_DEBUG", "CARGO_PROFILE_TEST_STRIP"):
                lines = setting(RIPR_PACKED_TESTS_ROOT=inherited, **{key: ""})
                effective = {"RIPR_PACKED_TESTS_ROOT": inherited}
                effective.update(line.split("=", 1) for line in lines)
                self.assertEqual(effective, {"existing": "1", "RIPR_PACKED_TESTS_ROOT": ""})


class PackedProductFixture(unittest.TestCase):
    """Drive the actual adapter. Only the native tools and their output are fixtures."""

    def checkout(self, root):
        self.cwd = root / "checkout"
        target = self.cwd / "target"
        self.prepared = target / "nextest/ci/prepared"
        self.tools = root / "bin"
        self.tools.mkdir()
        cli = target / "debug/ripr"
        cli.parent.mkdir(parents=True)
        tool_test = target / "debug/tool-test"
        for path in (cli, target / "debug/xtask", target / "debug/test", tool_test):
            path.write_bytes(path.name.encode())
            path.chmod(0o755)
        (self.cwd / ".config").mkdir()
        (self.cwd / ".config/nextest.toml").touch()
        (self.cwd / ".gitignore").write_text("/target/\n")
        (self.cwd / "Cargo.lock").touch()
        (self.cwd / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.100.0"\n')
        (self.cwd / "crates/ripr").mkdir(parents=True)
        (self.cwd / "crates/ripr/Cargo.toml").write_text('[package]\nversion = "0.1.0"\n')
        self.env = dict(PATH=f"{self.tools}:{os.defpath}", HOME=str(root), RUNNER_TEMP=str(root),
                        GITHUB_JOB="rust-test-shard", GITHUB_WORKSPACE=str(self.cwd),
                        CARGO_PROFILE_DEV_DEBUG="0", CARGO_PROFILE_DEV_STRIP="symbols",
                        GITHUB_OUTPUT=str(root / "output"), GITHUB_REPOSITORY="fixture/repo",
                        GITHUB_RUN_ID="17", GITHUB_RUN_ATTEMPT="2", RIPR_PLAN_DIGEST="a" * 64,
                        GITHUB_EVENT_NAME="merge_group", GITHUB_EVENT_PATH=str(root / "event"),
                        CARGO_TERM_COLOR="always", RIPR_LIB_TEST_AREAS="",
                        RIPR_PACKED_CRATE_ROOT=str(self.cwd / "crates/ripr"))
        for name in ("tools/ci/run-packed-partitions.sh", "tools/ci/packed-nextest.py",
                     ".github/workflows/rust-gates.yml", ".github/workflows/rust-test-shards.yml"):
            (self.cwd / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, self.cwd / name)
        for args in [["init", "-q"], ["add", "."], ["-c", "user.name=fixture", "-c",
                     "user.email=fixture@localhost", "commit", "-qm", "fixture"]]:
            subprocess.run(["git", *args], cwd=self.cwd, env=self.env, check=True)
        self.env["GITHUB_SHA"] = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=self.cwd, text=True).strip()
        (root / "event").write_text(json.dumps({"merge_group": {"head_sha": self.env["GITHUB_SHA"]}}))
        package_id = "path+" + (self.cwd / "crates/ripr").as_uri() + "#0.1.0"
        graph = dict(workspace_root=str(self.cwd), target_directory=str(target),
                     packages=[dict(id=package_id, name="ripr", manifest_path=str(self.cwd / "crates/ripr/Cargo.toml"))])
        units = [dict(reason="build-script-executed", package_id=package_id, cfgs=[])]
        for kind, path in (("lib", target / "debug/test"), ("bin", cli)):
            units.append(dict(reason="compiler-artifact", package_id=package_id, executable=str(path), filenames=[str(path)], fresh=True,
                              profile=dict(test=kind == "lib"), target=dict(kind=[kind], name="ripr"),
                              features=["default", "lang-python", "lang-rust", "lang-typescript"]))
        bins = {"rust-binaries":{"ripr":{"binary-id":"ripr", "binary-path":str(target / "debug/test"), "package-id":package_id}},
                "rust-build-meta":{"target-directory":str(target), "build-script-out-dirs":{}, "linked-paths":{},
                                   "non-test-binaries":{package_id:[{"kind":"bin-exe", "path":f"debug/{bin}"}
                                                               for bin in ("ripr", "xtask")]}}}
        units[-1]["target"].update(crate_types=["bin"], src_path=str(self.cwd / "crates/ripr/src/main.rs"))
        units[-1]["profile"].update(opt_level="0", debuginfo=0, debug_assertions=True, overflow_checks=True)
        xtask_id = "path+" + (self.cwd / "xtask").as_uri() + "#0.1.0"
        graph["packages"].append(dict(id=xtask_id, name="xtask", manifest_path=str(self.cwd / "xtask/Cargo.toml")))
        (root / "graph").write_text(json.dumps(graph))
        # Same direct CLI features, different dependency resolution and CLI bytes.
        dep = dict(units[1], package_id="dep", executable=None, profile=dict(test=False), features=[],
                   filenames=[str(target / "debug/deps/libdep-123.rlib")])
        package = [units[0], dep, units[-1], dict(reason="build-finished", success=True)]
        tool_image = str(target / "debug/xtask")
        tool = dict(units[-1], package_id=xtask_id, executable=tool_image, filenames=[tool_image],
                    target=dict(units[-1]["target"], name="xtask", src_path=str(self.cwd / "xtask/src/main.rs")),
                    features=default_xtask_features())
        (root / "driver").write_text("".join(json.dumps(u) + "\n" for u in (dep, tool, package[-1])))
        (root / "package").write_text("".join(json.dumps(u) + "\n" for u in package))
        units.append(dict(dep, features=["sibling"]))
        units.append(dict(units[1], package_id="tool", executable=str(tool_test), filenames=[str(tool_test)]))
        bins["rust-binaries"]["xtask::bin/xtask"] = {
            "binary-id":"xtask::bin/xtask", "binary-path":str(tool_test), "package-id":"tool"}
        units.append(package[-1])  # Both streams must end with build-finished.
        (root / "units").write_text("".join(json.dumps(u) + "\n" for u in units))
        (root / "inventory").write_text(json.dumps(bins))
        self.calls = root / "calls"
        self.calls.touch()
        (self.tools / "rustc").write_text("#!/bin/sh\necho rustc 1.100.0 fixture\n")
        (self.tools / "ldd").write_text("#!/bin/sh\nexit 0\n")
        (self.tools / "cargo").write_text('''#!/bin/sh
case "$*" in
  --version) echo cargo-fixture ;;
  metadata|"metadata --locked --offline --no-deps --format-version 1") cat "$HOME/graph" ;;
  build*xtask*)
    echo "$*" >> "$HOME/calls"
    printf '%s\\n' '#!/bin/sh' 'echo "driver|$*|$(cat "$RIPR_BIN")"' > target/debug/xtask
    cat "$HOME/driver" ;;
  build*) echo "$*" >> "$HOME/calls"; printf package > target/debug/ripr; cat "$HOME/package" ;;
  *) echo "$*" >> "$HOME/calls"; printf workspace > target/debug/ripr; cat "$HOME/units" ;;
esac
''')
        (self.tools / "cargo-nextest").write_text('''#!/usr/bin/env bash
set -eu
case "$*" in
  *--version) echo cargo-nextest 0.9.149 ;;
  "nextest --color auto list "*--list-type*)
    "$CARGO" metadata >/dev/null
    "$CARGO" --color=auto test --no-run --message-format json-render-diagnostics --workspace --locked >/dev/null
    cat "$HOME/inventory" ;;
  *) echo "$*" >> "$HOME/calls"; test -x "$RIPR_TEST_BINARY"; test "$(cat "$RIPR_TEST_BINARY")" = package ;;
esac
[[ -n "${STAGE_CASE:-}" ]] || exit 0
case "$*" in
  *" list "*) echo 'bin test' ;;
  *" run "*)
    n=$RIPR_PACKED_TEST_PARTITION
    [[ "$RIPR_PACKED_PARTITION_TMP" == "$PWD/target/ripr-partition-$n."* ]]
    touch "$RIPR_PACKED_PARTITION_TMP/test-owned-file"
    [[ "$*" == *"--partition hash:$n/2 --config target/nextest/ci/packed-partition-$n.toml" ]]
    [[ "$STAGE_CASE:$n" != signal:1 ]] || kill -TERM "$$"
    if [[ "$STAGE_CASE:$n" != missing-junit:1 ]]; then
      echo '<testsuites name="test" tests="1"/>' > target/nextest/ci/junit.xml
    fi
    if [[ "$STAGE_CASE:$n" == mutated-index:1 ]]; then
      echo changed > Cargo.lock
    fi
    if [[ "$STAGE_CASE:$n" == broken-index:1 || "$STAGE_CASE:$n" == mutated-index:1 ]]; then
      printf invalid > .git/index
    fi ;;
esac
''')
        for tool in self.tools.iterdir():
            tool.chmod(0o755)

    def invoke(self, *args, ok=True, **env):
        result = subprocess.run([sys.executable, "-I", str(SCRIPT.with_name("packed-nextest.py")), *args],
                                cwd=self.cwd, env={**self.env, **env}, capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode == 0, ok, result.stderr)
        if ok and args[0] == "read":
            rows = [s.split() for s in result.stderr.splitlines() if s.startswith("packed-sample ")]
            self.assertEqual([s[4] for s in rows if s[1:4] == list(args)], ["start", "hash", "hashed", "exec"])
            self.assertNotIn("packed-sample ", result.stdout)
        return result.stdout

    def reject_environment(self, *args, **changes):
        for key, value in dict(GITHUB_RUN_ATTEMPT="3", RIPR_PLAN_DIGEST="b" * 64, **changes).items():
            with self.subTest(key=key):
                self.invoke(*args, ok=False, **{key: value})

    def refuse_changed(self, path, *args):
        data, stamp = path.read_bytes(), path.stat()
        def write(body):
            path.chmod(stamp.st_mode | stat.S_IWUSR)
            path.write_bytes(body)
            path.chmod(stamp.st_mode)
            os.utime(path, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
        write(data + b"!")
        self.invoke(*args, ok=False)
        write(data)

    def prepare_pair(self, join=True, enable_links=False):
        root = self.calls.parent
        self.invoke("package", GITHUB_JOB="rust-gates", GITHUB_OUTPUT=str(root / "issued"))
        package = root / "ripr-package"
        (package / "ripr").chmod(0o644)  # Artifact downloads do not preserve execute bits.
        if enable_links:
            self.env["RIPR_PACKED_TESTS_ROOT"] = self.env["RIPR_PACKED_CRATE_ROOT"]
        self.invoke("produce", GITHUB_OUTPUT=str(root / "staged"))
        self.env.update(PACKED_WORKSPACE=(root / "staged").read_text().strip().removeprefix("workspace="),
                        PACKAGE_ID="24")
        self.assertFalse((self.prepared / "producer.json").exists())
        if join:
            self.invoke("join-package")
            result = json.loads((self.prepared / "producer.json").read_bytes())["package_cli"]
            issued = (root / "issued").read_text().strip().removeprefix("receipt=")
            self.assertEqual(result["transfer"] + ":" + result["sha256"], "24:" + issued)
            # Result reconstructs the original gate upload from the worker's manifest.
            gate = json.loads((package / "package.json").read_bytes())
            for key in ("driver", "driver_libraries"):
                self.assertEqual(result.pop(key), gate[key])
            del result["transfer"], result["library_paths"]
            self.assertEqual(result, gate["product"])
            self.prepare_readers()

    def prepare_readers(self):
        self.env["PACKED_PRODUCER"] = Path(self.env["GITHUB_OUTPUT"]).read_text().strip().removeprefix("producer=")
        tool = self.calls.parent / "ripr-packed-list-config.toml"
        workflow = (ROOT / ".github/workflows/rust-test-shards.yml").read_text()
        config = workflow.split("<<'NEXTEST_LIST_CONFIG'\n")[1].split("          NEXTEST_LIST_CONFIG")[0]
        tool.write_text("".join(line.removeprefix("          ") for line in config.splitlines(keepends=True)))
        self.env["RIPR_PACKED_LIST_CONFIG"] = str(tool)


class PackedInputs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("packed", SCRIPT.with_name("packed-nextest.py"))
        cls.packed = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.packed)

    def test_digest_includes_the_last_partial_block(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "product"
            for data in (b"", bytes(range(256)) * 4096 + b"tail"):
                path.write_bytes(data)
                self.assertEqual(self.packed.digest(path), hashlib.sha256(data).hexdigest())

    def test_workspace_manifest_names_are_exact(self):
        for name, root in (("ripr", "crates/ripr"), ("xtask", "xtask")):
            manifest = Path.cwd() / root / "Cargo.toml"
            alias = manifest.parent / ".." / manifest.parent.name / manifest.name
            self.assertEqual(alias.resolve(), manifest.resolve())
            graph = {"packages": [{"id": "local", "name": name, "manifest_path": str(alias)}]}
            if name == "ripr":
                with self.assertRaisesRegex(ValueError, "one workspace ripr"):
                    self.packed.workspace_ripr(graph)
            else:
                with self.assertRaisesRegex(ValueError, "one xtask package"):
                    self.packed.check_driver(graph, None, {"driver": {}})


class PackedNextest(PackedProductFixture):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.checkout(Path(scratch.name).resolve())

    def test_evidence_uses_issued_package_without_another_build(self):
        root = self.calls.parent
        self.invoke("package", GITHUB_JOB="rust-gates", GITHUB_OUTPUT=str(root / "issued"))
        payload = root / "ripr-package"
        image = payload / "ripr"
        image.chmod(0o644)
        driver = payload / "xtask"
        self.assertTrue(driver.is_file(), "evidence would rebuild the gate xtask")
        driver.chmod(0o644)
        (self.cwd / "target/debug/xtask").unlink()
        (self.cwd / "target/debug/ripr").unlink()
        before = self.calls.read_bytes()
        issued = (root / "issued").read_text().strip().removeprefix("receipt=")
        env = dict(GITHUB_JOB="pr-evidence", PACKAGE_ID="24", RIPR_LIB_TEST_AREAS="",
                   RIPR_PACKED_CRATE_ROOT=str(self.cwd / "crates/ripr"),
                   RIPR_PLAN_DIGEST=self.env["RIPR_PLAN_DIGEST"])
        self.env = {k: v for k, v in self.env.items() if not k.startswith("RIPR_")}
        self.invoke("evidence-cli", **env)
        output = root / "output"
        self.assertEqual(output.read_text().strip(), "binding=24:" + issued)
        launch = dict(env, RIPR_BIN=str(image), ISSUED_CLI_ID="24", BOUND_CLI="24:" + issued, PARTITIONS="2")
        self.assertEqual(self.invoke("run-evidence", "ripr-pr", "--check", **launch), "driver|ripr-pr --check|package\n")
        self.invoke("run-evidence", "schema-producer-sweep", ok=False, **dict(launch, ISSUED_CLI_ID="25"))
        self.invoke("run-evidence", "other-command", ok=False, **launch)
        self.assertEqual(stat.S_IMODE(driver.stat().st_mode), 0o500)
        driver_bytes = driver.read_bytes()
        driver.chmod(0o700)
        driver.write_bytes(b"#!/bin/sh\ntouch \"$HOME/started\"\n")
        driver.chmod(0o500)
        self.invoke("run-evidence", "ripr-pr", ok=False, **launch)
        self.assertFalse((root / "started").exists())
        self.invoke("evidence-cli", ok=False, **env)
        driver.unlink()
        self.invoke("evidence-cli", ok=False, **env)
        driver.write_bytes(driver_bytes)
        driver.chmod(0o500)
        self.assertEqual(image.read_bytes(), b"package")
        self.assertEqual(stat.S_IMODE(image.stat().st_mode), 0o500)
        output.unlink()
        for bad in (dict(GITHUB_JOB="rust-gates"), dict(GITHUB_RUN_ATTEMPT="3"),
                    dict(RIPR_LIB_TEST_AREAS="partial"), dict(PACKAGE_ID="024"),
                    dict(RIPR_PACKED_CRATE_ROOT=""), dict(RIPR_PACKED_TESTS_ROOT=""),
                    dict(RIPR_PLAN_DIGEST="f" * 64), dict(GITHUB_RUN_ID="18")):
            self.invoke("evidence-cli", ok=False, **{**env, **bad})
        path = payload / "package.json"
        src = path.read_bytes()
        for key, replacement in (("driver", None), ("driver_libraries", {"extra": 1})):
            doc = dict(json.loads(src), **{key: replacement})
            path.write_text(json.dumps(doc))
            self.invoke("evidence-cli", ok=False, **env)
        for key, value in (("cargo_argv", []), ("cargo_exit", False), ("sha256", ""), ("units", [])):
            doc = json.loads(src)
            doc["driver"][key] = value
            path.write_text(json.dumps(doc))
            self.invoke("evidence-cli", ok=False, **env)
        for key, value in (("features", ["default"]), ("package_id", "ripr"), ("executable", str(driver)),
                           ("fresh", None), ("profile", {"test": True})):
            doc = json.loads(src)
            doc["driver"]["units"][-1][key] = value
            path.write_text(json.dumps(doc))
            self.invoke("evidence-cli", ok=False, **env)
        for key in ("cargo_argv", "units", "cargo_exit", "sha256"):
            doc = json.loads(src)
            doc["product"][key] = False
            path.write_text(json.dumps(doc))
            self.invoke("evidence-cli", ok=False, **env)
        for key, value in (("test", 0), ("test", None), ("test", True)):
            doc = json.loads(src)
            doc["product"]["units"][-1]["profile"][key] = value
            path.write_text(json.dumps(doc))
            self.invoke("evidence-cli", ok=False, **env)
        path.write_bytes(src)
        stamp = image.stat()
        image.chmod(0o700)
        image.write_bytes(b"changed")
        os.utime(image, ns=(stamp.st_atime_ns, stamp.st_mtime_ns))
        self.invoke("evidence-cli", ok=False, **env)
        image.unlink()
        self.invoke("evidence-cli", ok=False, **env)
        self.assertFalse(output.exists())
        self.assertEqual(before, self.calls.read_bytes())

    def test_gate_cli_is_required_without_a_second_build(self):
        self.prepare_pair(join=False)
        calls = self.calls.read_bytes()
        folder = self.calls.parent / "ripr-package"
        receipt = folder / "package.json"
        original = receipt.read_bytes()
        doc = json.loads(original)
        subject, product = doc["subject"], doc["product"]
        for row, key, value in (
            (subject, "job", "rust-test-shard"), (subject, "attempt", "3"), (subject, "run", "18"),
            (subject, "plan_digest", "b" * 64), (subject, "repository", "other/repo"),
            (subject["build_settings"], "RIPR_PACKED_TESTS_ROOT", ""),
            (product, "cargo_exit", False), (product, "cargo_exit", 0.0),
            (product["units"][0]["profile"], "test", 0),
        ):
            with self.subTest(key=key, value=value), mock.patch.dict(row, {key: value}):
                receipt.write_text(json.dumps(doc))
                self.invoke("join-package", ok=False)
                self.assertFalse((self.prepared / "producer.json").exists())
                if key == "RIPR_PACKED_TESTS_ROOT":
                    self.assertFalse((self.prepared / "ripr").exists())
                (self.prepared / "ripr").unlink(missing_ok=True)
        receipt.write_bytes(original)
        for key, value in [("PACKAGE_ID", ""), ("PACKAGE_ID", "0"), ("PACKED_WORKSPACE", "a" * 64)]:
            self.invoke("join-package", ok=False, **{key: value})
        binary = folder / "ripr"
        binary.unlink()
        self.invoke("join-package", ok=False)
        binary.write_bytes(b"workspace")
        self.invoke("join-package", ok=False)
        (self.prepared / "ripr").unlink()
        binary.write_bytes(b"package")
        receipt.write_text(json.dumps(dict(doc, libraries={"/other": {}})))
        self.invoke("join-package", ok=False)
        self.assertFalse((self.prepared / "producer.json").exists())
        self.assertEqual(self.calls.read_bytes(), calls)

    def test_crate_identity_and_optional_test_link_setting_are_distinct(self):
        self.env.update(RIPR_PACKED_TESTS_ROOT=self.env["RIPR_PACKED_CRATE_ROOT"])
        self.invoke("package", ok=False, GITHUB_JOB="rust-gates")
        self.invoke("check-source", ok=False, RIPR_PACKED_TESTS_ROOT=str(self.cwd / "foreign"))
        self.invoke("check-source", ok=False, RIPR_PACKED_CRATE_ROOT="")
        self.env.pop("RIPR_PACKED_TESTS_ROOT")
        self.prepare_pair(join=False)
        # The gate CLI does not build test harnesses and has no shard opt-in.
        self.invoke("join-package", ok=False, RIPR_PACKED_TESTS_ROOT="")
        self.invoke("join-package")
        self.prepare_readers()
        self.invoke("verify-product")
        for value in ("", self.env["RIPR_PACKED_CRATE_ROOT"]):
            self.invoke("verify-product", ok=False, RIPR_PACKED_TESTS_ROOT=value)

    def test_gate_transfer_to_a_worker_with_smaller_links(self):
        self.prepare_pair(enable_links=True)
        self.invoke("verify-product")
        self.env.pop("RIPR_PACKED_TESTS_ROOT")
        self.invoke("verify-product", ok=False)

    def test_lookup_requires_one_current_gate_upload(self):
        root = self.calls.parent
        run = dict(id=17, run_attempt=2, event="merge_group", head_sha=self.env["GITHUB_SHA"],
                   repository=dict(id=3, full_name="fixture/repo"), head_repository=dict(id=3))
        item = dict(id=24, name="ripr-package-17-2", expired=False, size_in_bytes=512, digest="sha256:" + "a"*64,
                    workflow_run=dict(id=17, repository_id=3, head_repository_id=3, head_sha=run["head_sha"]))
        gh = self.tools / "gh"
        gh.write_text("""#!/bin/sh
case "$4" in
  repos/fixture/repo/actions/runs/17/artifacts\\?name=ripr-package-17-2\\&per_page=2) cat "$HOME/record" ;;
  repos/fixture/repo/actions/runs/17) cat "$HOME/run" ;;
  *) exit 1 ;;
esac
""")
        gh.chmod(0o755)
        cases = [
            (dict(total_count=True, artifacts=[item]), run),
            (dict(total_count=1, artifacts=[dict(item, size_in_bytes=True)]), run),
            (dict(total_count=1, artifacts=[dict(item, size_in_bytes=1.5)]), run),
            (dict(total_count=1, artifacts=[dict(item, id="24")]), run),
            (dict(total_count=1, artifacts=[dict(item, workflow_run=dict(item["workflow_run"], id=17.0))]), run),
            (dict(total_count=1, artifacts=[item]), dict(run, run_attempt="2")),
        ]
        for number, (record, request) in enumerate(cases):
            with self.subTest(malformed=number):
                (root / "run").write_text(json.dumps(request))
                (root / "record").write_text(json.dumps(record))
                self.invoke("locate", ok=False)
        self.assertFalse((root / "output").exists())
        (root / "run").write_text(json.dumps(run))
        for items in [[item, item], [dict(item, expired=True)], [dict(item, name="wrong")],
                      [dict(item, digest=None)], [dict(item, workflow_run=dict(item["workflow_run"], id=18))],
                      [dict(item, id=2**53)], [item]]:
            (root / "record").write_text(json.dumps(dict(total_count=len(items), artifacts=items)))
            self.invoke("locate", ok=items == [item])
        self.assertEqual((root / "output").read_text(), "id=24\n")
        for wrong in (dict(run_attempt=3), dict(event="workflow_dispatch"), dict(head_sha="f" * 40)):
            (root / "run").write_text(json.dumps(dict(run, **wrong)))
            altered = dict(item, workflow_run=dict(item["workflow_run"], head_sha=wrong.get("head_sha", run["head_sha"])))
            (root / "record").write_text(json.dumps(dict(total_count=1, artifacts=[altered])))
            self.invoke("locate", ok=False)
        # The Actions API names the PR head even when the checkout uses its preview.
        Path(self.env["GITHUB_EVENT_PATH"]).write_text(json.dumps({"pull_request":{"head":{"sha":"d"*40}}}))
        for event, expected in [("workflow_dispatch", run["head_sha"]), ("pull_request", "d"*40)]:
            for sha in (expected, "f"*40):
                (root / "run").write_text(json.dumps(dict(run, event=event, head_sha=sha)))
                artifact = dict(item, workflow_run=dict(item["workflow_run"], head_sha=sha))
                (root / "record").write_text(json.dumps(dict(total_count=1, artifacts=[artifact])))
                self.invoke("locate", GITHUB_EVENT_NAME=event, ok=sha == expected)

    def test_evidence_waits_only_for_this_attempts_gate(self):
        spec = importlib.util.spec_from_file_location("packed_evidence", SCRIPT.with_name("packed-nextest.py"))
        packed = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(packed)
        api = mock.Mock()
        gate = dict(name="Rust / Rust gates", run_id=17, run_attempt=2, head_sha=self.env["GITHUB_SHA"],
                    status="in_progress", conclusion=None)
        step = dict(name="Publish the package CLI for this attempt", conclusion="success")
        for change in (dict(run_attempt=1), dict(run_id="17"), dict(head_sha="a" * 40),
                       dict(status="completed", conclusion="failure"), dict(name="different"),
                       dict(steps=[dict(step, conclusion="skipped")])):
            api.api.return_value = dict(total_count=1, jobs=[dict(gate, **change)])
            with self.assertRaises(ValueError):
                packed.current_gate(api, "17", "2", gate["head_sha"])
        for jobs in ([], [gate, gate]):
            api.api.return_value = dict(total_count=len(jobs), jobs=jobs)
            with self.assertRaises(ValueError):
                packed.current_gate(api, "17", "2", gate["head_sha"])
        for jobs, ready in (([gate], False), ([dict(gate, steps=[step])], True)):
            api.api.return_value = dict(total_count=1, jobs=jobs)
            self.assertIs(packed.current_gate(api, "17", "2", gate["head_sha"]), ready)
        with mock.patch.dict(os.environ, {**self.env, "GITHUB_JOB": "pr-evidence"}, clear=True), \
                mock.patch.object(packed.time, "sleep") as wait, \
                mock.patch.object(packed.runpy, "run_path", return_value={"GitHub": lambda _: api}):
            for changes, sleeps in ((dict(status="completed", conclusion="cancelled"), 0),
                                    (dict(steps=[step]), 6), ({}, 114)):
                api.api.side_effect = lambda url: (dict(total_count=1, jobs=[dict(gate, **changes)])
                    if url == "runs/17/attempts/2/jobs?per_page=100" else dict(total_count=0, artifacts=[]))
                wait.reset_mock()
                with self.assertRaises(ValueError):
                    packed.locate()
                self.assertEqual(wait.call_count, sleeps)
                self.assertFalse((self.calls.parent / "output").exists())

    def test_guide_uses_only_the_exact_locked_offline_package(self):
        self.prepare_pair()
        package = self.prepared / "ripr"
        manifest = self.prepared / "producer.json"
        initial = manifest.read_bytes()
        self.env.update(PACKED_PRODUCER=hashlib.sha256(initial).hexdigest(),
                        RIPR_PACKED_TEST_PARTITION="2", RIPR_TEST_BINARY=str(package),
                        RIPR_PACKED_CLI_SHA256=hashlib.sha256(package.read_bytes()).hexdigest())
        calls = self.calls.read_bytes()
        self.assertEqual(self.invoke("select-guide", LD_LIBRARY_PATH=str(self.cwd / "target/debug")).strip(),
                         str(package))
        self.assertEqual(package.read_bytes(), b"package")
        self.assertEqual((self.cwd / "target/debug/ripr").read_bytes(), b"workspace")
        self.reject_environment("select-guide", RIPR_TEST_BINARY=str(self.cwd / "target/debug/ripr"),
                                RIPR_PACKED_CLI_SHA256="a" * 64, RIPR_PACKED_TEST_PARTITION="", GITHUB_JOB="foreign",
                                GITHUB_REPOSITORY="other/repo", GITHUB_SHA="3" * 40, PACKED_PRODUCER="c" * 64)
        changed = json.loads(initial)
        cli = changed["package_cli"]
        unit = next(u for u in cli["units"] if u["executable"])
        for row, patch in [(cli, dict(cargo_argv=[a for a in cli["cargo_argv"] if a != "--offline"])),
                           (unit["target"], dict(src_path=unit["target"]["src_path"] + ".other")),
                           (unit["profile"], dict(opt_level="3"))]:
            with self.subTest(patch=patch), mock.patch.dict(row, patch):
                manifest.write_text(json.dumps(changed))
                self.invoke("select-guide", ok=False, PACKED_PRODUCER=hashlib.sha256(manifest.read_bytes()).hexdigest())
        manifest.write_bytes(initial)
        (self.tools / "ldd").write_text("#!/bin/sh\necho 'lib.so => /tmp/foreign (0x1)'\n")
        self.invoke("select-guide", ok=False)
        (self.tools / "ldd").write_text("#!/bin/sh\nexit 0\n")
        for path in [self.cwd / "Cargo.lock", self.prepared / "cargo.json", package]:
            self.refuse_changed(path, "select-guide")
        package.unlink()
        self.invoke("select-guide", ok=False)
        self.assertEqual(self.calls.read_bytes(), calls)

    def test_workspace_capture_requires_unique_test_images_and_a_complete_stream(self):
        for case in ("missing", "duplicate", "early", "failed", "repeated image"):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as tmp:
                self.checkout(Path(tmp).resolve())
                records = self.calls.parent / "units"
                *units, done = records.read_text().splitlines(keepends=True)
                changed = {"missing": units, "duplicate": [*units, done, done], "early": [done, *units],
                           "failed": [*units, done.replace("true", "false")], "repeated image": [*units, units[1], done]}
                records.write_text("".join(changed[case]))
                self.invoke("produce", ok=False)

    def test_workspace_requires_compiler_output_identities(self):
        for names in (None, [], [""], [1], ["different"]):
            with self.subTest(names=names), tempfile.TemporaryDirectory() as tmp:
                self.checkout(Path(tmp).resolve())
                records = self.calls.parent / "units"
                stream = [json.loads(line) for line in records.read_text().splitlines()]
                if names is None:
                    del stream[1]["filenames"]
                else:
                    stream[1]["filenames"] = names
                records.write_text("".join(json.dumps(m) + "\n" for m in stream))
                self.invoke("produce", ok=False)
                self.assertFalse((self.prepared / "producer.json").exists())

    def test_refuses_partial_library_even_with_nominally_full_environment(self):
        self.invoke("produce", ok=False, RIPR_LIB_TEST_AREAS="cli")
        self.invoke("produce", ok=False, GITHUB_SHA="0" * 40)
        units = self.calls.parent / "units"
        units.write_text(units.read_text().replace('"cfgs": []', '"cfgs": ["ripr_lib_tests"]'))
        self.invoke("produce", ok=False)
        self.assertFalse((self.prepared / "producer.json").exists())

    def test_foreign_crate_root_refused_before_package_build(self):
        for root in ("", "crates/ripr", str(self.cwd / "foreign/ripr")):
            with self.subTest(root=root):
                self.invoke("produce", ok=False, RIPR_PACKED_CRATE_ROOT=root)
                self.assertFalse(self.prepared.exists())

    def test_package_build_failure_cannot_fall_back_to_workspace_cli(self):
        (self.calls.parent / "package").write_text('{"reason":"build-finished","success":false}\n')
        self.invoke("package", ok=False, GITHUB_JOB="rust-gates")
        self.assertFalse((self.prepared / "producer.json").exists())

    def test_stale_or_aliased_preparation_directory_refuses_before_build(self):
        empty = self.prepared.with_name("empty")
        empty.mkdir(parents=True)
        self.prepared.symlink_to(empty, target_is_directory=True)
        self.invoke("produce", ok=False)
        self.prepared.unlink()
        self.prepared.mkdir()
        (self.prepared / "stale").touch()
        self.invoke("produce", ok=False)
        self.assertFalse(self.calls.read_bytes())

    def test_one_build_per_domain_then_only_pinned_reads(self):
        self.prepared.mkdir(parents=True)  # Restored empty by rust-cache.
        self.prepare_pair()
        self.invoke("verify-product")
        for partition in ("1", "2"):
            tmp = self.cwd / "target" / f"ripr-partition-{partition}.X"
            tmp.mkdir(parents=True)
            self.env["RIPR_PACKED_PARTITION_TMP"] = str(tmp)
            config = self.prepared.parent / f"packed-partition-{partition}.toml"
            config.write_text("[env]\n" + "".join(
                f"{key} = {{value = {json.dumps(str(tmp))}, relative = false, force = true}}\n"
                for key in ("TMPDIR", "TMP", "TEMP")))
            for operation in (["list", "all", "run"] if partition == "1" else ["list", "run"]):
                images = [self.cwd / "target/debug" / name for name in ("test", "tool-test")]
                before = [image.stat().st_ino for image in images]
                self.invoke("read", partition, operation)
                self.assertEqual([ino != image.stat().st_ino for ino, image in zip(before, images)],
                                 [operation == "run"] * len(images))
        calls = self.calls.read_text().splitlines()
        self.assertEqual(len(calls), 8)
        self.assertEqual(calls[0], "build --locked --offline -p ripr --bin ripr --message-format=json-render-diagnostics")
        self.assertEqual(calls[1], "build --locked --offline -p xtask --bin xtask --message-format=json-render-diagnostics")
        self.assertIn("test --no-run", calls[2])
        self.assertTrue(all("--cargo-metadata " in c and "--binaries-metadata " in c for c in calls[3:]))
        self.assertEqual(json.loads((self.prepared / "producer.json").read_bytes())["package_cli"]["units"][0]["features"], [])
        self.assertEqual((self.cwd / "target/debug/ripr").read_bytes(), b"workspace")
        self.reject_environment("read", "2", "run", PACKED_PRODUCER="f" * 64, CARGO_PROFILE_DEV_DEBUG="2",
                                RIPR_PACKED_CRATE_ROOT=str(self.cwd / "elsewhere"), RIPR_LIB_TEST_AREAS="none",
                                RUSTFLAGS="--cfg ripr_lib_tests")
        for rel in ["producer.json", "binaries.json", "compiler-artifacts.json", "cargo.json", "ripr",
                    "../../../debug/xtask", "../../../debug/test", "../../../../Cargo.lock"]:
            with self.subTest(path=rel):
                self.refuse_changed(self.prepared / rel, "read", "2", "run")
        self.invoke("verify-product")
        self.assertEqual(self.calls.read_text().splitlines(), calls)


class PackedPartitionReceipts(PackedProductFixture):
    launcher = (ROOT / "tools/ci/run-packed-partitions.sh").read_text()

    def test_parallel_reader_limit_is_bound_before_environment_handoff(self):
        self.assertEqual([line.strip() for line in self.launcher.splitlines() if "NEXTEST_TEST_THREADS" in line],
                         ["export NEXTEST_TEST_THREADS=3"])
        self.assertLess(self.launcher.index("export NEXTEST_TEST_THREADS"), self.launcher.index("env -0 >"))

    def test_namespace_init_opens_a_visible_session_before_the_worker(self):
        self.assertIn("/usr/bin/env -i /usr/bin/setsid /bin/bash tools/ci/run-packed-partitions.sh enter", self.launcher)
        self.assertLess(self.launcher.index("os.getsid(0) != 1"), self.launcher.index("run-packed-partitions.sh worker"))

    def test_stop_reader_reports_termination_on_message_or_eof(self):
        watcher, = [line for line in self.launcher.splitlines() if "read -r" in line and "$1.stop" in line]
        with tempfile.TemporaryDirectory() as scratch:
            for message in ("stop\n", ""):
                # Replay exactly what read sees on a stop or a closed pipe.
                (Path(scratch) / "1.stop").write_text(message)
                result = subprocess.run(["bash", "-euc", watcher + '\nwait "$!"', "enter", "1"],
                                        env=dict(os.environ, RIPR_READER_SCRATCH=scratch),
                                        timeout=5, capture_output=True)
                self.assertEqual(result.returncode, 143, (message, result.stderr))

    def test_launcher_reaps_cached_reader_statuses(self):
        reap = self.launcher[self.launcher.index("  failed=0"):self.launcher.index("  if [[ $1 == probe ]]")]
        script = """set -euo pipefail
declare -A live
(exit "$1") & live[$!]=1
(exit 0) & live[$!]=2
sleep 0.1
""" + reap + 'exit "$failed"'
        for status in (0, 37, 127):
            result = subprocess.run(["bash", "-c", script, "reap", str(status)], text=True, timeout=5,
                                    capture_output=True, env=dict(os.environ, GITHUB_EVENT_NAME="workflow_dispatch"))
            self.assertEqual(result.returncode, status, result.stderr)
            self.assertCountEqual(result.stdout.splitlines(),
                                  [f"native partition 1 exited {status}", "native partition 2 exited 0"])

    def test_script_stages_each_native_status_and_continues_after_failure(self):
        for case, first_status, expected in [
            ("success", 0, 0), ("signal", 143, 1), ("missing-junit", 0, 1),
            ("broken-index", 0, 1), ("mutated-index", 0, 1)
        ]:
            with self.subTest(case=case), tempfile.TemporaryDirectory() as tmp:
                self.checkout(Path(tmp).resolve())
                (self.tools / "python3").symlink_to(sys.executable)
                self.prepare_pair()
                repo, runner = self.cwd, self.calls.parent
                sibling = repo / "target/ripr-partition-1.unrelated"
                sibling.mkdir()
                (sibling / "keep").touch()
                output = runner / "evidence"
                env = dict(self.env, STAGE_CASE=case, GITHUB_OUTPUT=str(output))
                script = "tools/ci/run-packed-partitions.sh"
                subprocess.run(["bash", script, "prepare"], cwd=repo, env=env, check=True)
                stage = Path(output.read_text().strip().removeprefix("path="))
                self.assertEqual(stage.parent, runner)
                env["PACKED_EVIDENCE"] = str(stage)
                identity_failure = case in {"broken-index", "mutated-index"}
                for partition, code in [(1, expected), (2, 1 if identity_failure else 0)]:
                    result = subprocess.run(["bash", script, str(partition)], cwd=repo,
                                            env=env, capture_output=True, text=True, timeout=20)
                    self.assertEqual(result.returncode, code, result.stdout + result.stderr)
                    if case == "success":
                        self.assertEqual(re.findall(r"packed-total read %s (\w+) wall=" % partition, result.stderr),
                                         ["list", "all", "run"] if partition == 1 else ["list", "run"])
                    self.assertEqual(list(sibling.parent.glob("ripr-partition-*")), [sibling])
                    self.assertTrue((sibling / "keep").is_file())
                if identity_failure:
                    self.assertFalse((stage / "shard-2").exists())
                for shard, status in [(1, first_status), (2, 0)]:
                    if shard == 2 and identity_failure:
                        continue
                    receipts = stage / f"shard-{shard}/nextest/ci"
                    if shard == 1:
                        for member in ("producer.json", "compiler-artifacts.json", "binaries.json", "cargo.json"):
                            self.assertEqual((receipts / "producer" / member).read_bytes(), (self.prepared / member).read_bytes())
                    else:
                        self.assertFalse((receipts / "producer").exists())
                    argv = (receipts / "native-argv-run.bin").read_bytes().decode().split("\0")
                    self.assertEqual(argv[-5:], ["--partition", f"hash:{shard}/2", "--config",
                                                f"target/nextest/ci/packed-partition-{shard}.toml", ""])
                    self.assertEqual((receipts / f"shard-{shard}.status").read_text(), f"{status}\n")
                    self.assertIn(f"nextest_exit={status}\n", (receipts / "run-context.txt").read_text())
                    self.assertEqual((receipts / "junit.xml").exists(), shard == 2 or case not in {"signal", "missing-junit"})


if __name__ == '__main__':
    unittest.main()
