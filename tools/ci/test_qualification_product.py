"""Offline, native-shaped controls. Supply a C-built qualification-shards executable to test its exact contract."""
import argparse
import copy
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

spec = importlib.util.spec_from_file_location("qualification_product", Path(__file__).with_name("qualification_product.py"))
q = importlib.util.module_from_spec(spec)
spec.loader.exec_module(q)
SOURCES = ["Cargo.lock",".config/nextest.toml",".github/workflows/rust-gates.yml",".github/workflows/rust-test-shards.yml"]
HEADER = "input_blobs (Cargo.lock, nextest.toml, rust-gates.yml, rust-test-shards.yml):"
CONFIG = """[scripts.wrapper."@tool:ripr-ci:list-deadline"]
command = { command-line = ["target/debug/xtask", "native-libtest", "nextest-list", "--"], relative-to = "workspace-root" }
target-runner = "within-wrapper"

[[profile.ci.scripts]]
platform = { host = 'cfg(target_os = "linux")', target = 'cfg(target_os = "linux")' }
filter = 'all()'
list-wrapper = "@tool:ripr-ci:list-deadline"
"""

def j(value):
    return json.dumps(value,sort_keys=True).encode()

def digest(data):
    return hashlib.sha256(data).hexdigest()

def argv(phase, n):
    values = ["cargo-nextest","nextest","--tool-config-file","ripr-ci:/scratch/native.toml",
              "run" if phase == "run" else "list","--cargo-metadata","target/nextest/ci/prepared/cargo.json",
              "--binaries-metadata","target/nextest/ci/prepared/binaries.json","--profile","ci"]
    if phase != "full":
        values += ["--partition",f"hash:{n}/2"]
    values += ["--config",f"target/nextest/ci/packed-partition-{n}.toml"]
    if phase != "run":
        values += ["--color","never","--message-format","oneline"]
    return ("\0".join(values)+"\0").encode()

def inputs(args):
    blob_ids=[q.git(args.subject_repo,"rev-parse",f"{args.group}:{p}") for p in SOURCES]
    test_path="/workspace/build/target/debug/deps/test-b"
    units=j([{"profile":{"test":True},"executable":test_path,"package_id":"pkg","fresh":False,
              "features":[],"target":{"kind":["test"],"name":"b"}}])
    supervisor="/workspace/build/target/debug/xtask"
    bins=j({"rust-build-meta":{"target-directory":"/workspace/build/target",
                               "non-test-binaries":{"xtask":[{"path":"debug/xtask"}]}},"rust-binaries":{"b":{"binary-id":"b","package-id":"pkg","binary-path":test_path}}})
    compile_sha = digest(units)
    binaries_sha = digest(bins)
    workspace = "/workspace/build"
    files = {supervisor:{"sha256":"2"*64,"mode":0o755,"resolved":supervisor},
             test_path:{"sha256":"1"*64}, "target/nextest/ci/prepared/binaries.json":{"sha256":binaries_sha}}
    configs = {}
    for relative in ["Cargo.lock", ".config/nextest.toml", ".cargo/config", ".cargo/config.toml"]:
        if not q.git(args.subject_repo,"ls-tree",args.group,"--",relative):
            continue
        content=subprocess.check_output(["git","-C",str(args.subject_repo),"cat-file","blob",args.group+":"+relative])
        if relative.startswith(".cargo/"):
            configs[workspace+"/"+relative]=digest(content)
        else:
            files[relative]={"sha256":digest(content)}
    manifest=j({"subject":{"repository":q.REPO,"checkout":args.group,"run":str(args.run_id),"attempt":str(args.attempt),
                           "event":"merge_group","workspace":workspace,"build_settings":{"CARGO_PROFILE_DEV_DEBUG":"0"},
                           "cargo_configs":configs,"rustc":"rustc 1.100.0 (fixture)\nhost: x86_64-unknown-linux-gnu\nrelease: 1.100.0"},
                "workspace_preparation":{"schema":"ripr-workspace-preparation-v1",
                           "cargo_argv":["--color=auto","test","--no-run","--message-format","json-render-diagnostics","--workspace","--locked"],
                           "compiler_artifacts_sha256":compile_sha,"binaries_sha256":binaries_sha,
                           "rebuilt_units":1,"fresh_units":0,"cargo_exit":0,"nextest_exit":0},
                "compiler_artifacts_sha256":compile_sha,"files":files})
    args.producer=digest(manifest)
    shards=[]
    for n, case in [(1,"one"),(2,"two")]:
        ctx = [f"repository={q.REPO}",f"checkout_sha={args.group}",f"run_id={args.run_id}",f"run_attempt={args.attempt}",
               "profile=ci",f"shard={n}/2",f"producer_sha256={args.producer}",
               f"command=cargo nextest run --workspace --profile ci --partition hash:{n}/2",
               "command_semantics=normalized-test-selection","native_list_supervision=native-list-v1",
               "cargo-nextest 0.9.149","rustc 1.100.0","cargo 1.100.0",HEADER,*blob_ids,"nextest_exit=0"]
        files={"run-context.txt":("\n".join(ctx)+"\n").encode(), f"list-{n}.txt":f"b {case}\n".encode(),
               f"shard-{n}.status":b"0\n", "junit.xml":f'<testsuites tests="1" failures="0" errors="0"><testsuite name="b" tests="1"><testcase classname="b" name="{case}"/></testsuite></testsuites>'.encode(),
               "nextest-list-tool-config.toml":CONFIG.encode(),"native-argv-partition.bin":argv("partition",n),"native-argv-run.bin":argv("run",n)}
        if n==1:
            files.update({"producer.json":manifest,"compiler-artifacts.json":units,"binaries.json":bins,
                          "native-argv-full.bin":argv("full",1),"list-all.txt":b"b one\nb two\n"})
        shards.append(files)
    return shards

def create(args, directory, alter=None, rebind=False):
    shards=inputs(args)
    rows=[]
    job={"id":101,"runner_name":"GitHub Actions fixture","runner_id":14,"runner_group_name":"GitHub Actions","runner_group_id":0,"labels":["ubuntu-latest"],"name":q.PACKED_JOB,"run_id":args.run_id,"run_attempt":args.attempt,"head_sha":args.group,
         "status":"completed","conclusion":"success","started_at":"2026-12-13T00:01:00Z","completed_at":"2026-12-13T00:02:00Z",
         "steps":[{"name":name,"status":"completed","conclusion":"success","number":i} for i,name in enumerate(q.REQUIRED_STEPS,1)]}
    run={"status":"in_progress","conclusion":None,"id":args.run_id,"run_attempt":args.attempt,"head_sha":args.group,"event":"merge_group","path":q.ROOT_WORKFLOW,
         "repository":{"id":q.REPO_ID,"full_name":q.REPO},"head_repository":{"id":q.REPO_ID}}
    if alter:
        alter(shards, job, run)
    if rebind:
        # Re-sign the deliberately malformed test payload so a failure must come
        # from the validity check, independently of the outer upload/producer hashes.
        new_digest=digest(shards[0]["producer.json"])
        for files in shards:
            files["run-context.txt"]=files["run-context.txt"].replace(args.producer.encode(),new_digest.encode())
        args.producer=new_digest
    args.evidence_dir=directory/"zips";args.evidence_dir.mkdir()
    for n, files in enumerate(shards,1):
        aid=[args.shard_1_id,args.shard_2_id][n-1]
        path=args.evidence_dir/f"{aid}.zip"
        with zipfile.ZipFile(path,"w") as out:
            for filename,data in files.items():
                out.writestr(filename,data)
        rows.append({"id":aid,"name":f"{args.prefix}-nextest-shard-{n}-{args.attempt}","expired":False,
                     "digest":"sha256:"+digest(path.read_bytes()),"size_in_bytes":path.stat().st_size,
                     "workflow_run":{"id":args.run_id,"head_sha":args.group,"repository_id":q.REPO_ID,"head_repository_id":q.REPO_ID}})
    for artifact_id, prefix in [(84,"rust-dag-controller"),(83,"rust-dag-policy-preflight")]:
        rows.append({"id":artifact_id,"name":f"{prefix}-{args.run_id}-{args.attempt}","expired":False,
                     "digest":"sha256:"+digest(b"fixture native transfer"),"size_in_bytes":23,
                     "workflow_run":{"id":args.run_id,"head_sha":args.group,"repository_id":q.REPO_ID,"head_repository_id":q.REPO_ID}})
    args.jobs_json=directory/"jobs";args.artifacts_json=directory/"artifacts";args.run_json=directory/"run"
    args.jobs_json.write_bytes(j({"total_count":1,"jobs":[job]}))
    args.artifacts_json.write_bytes(j([{"total_count":len(rows),"artifacts":[row]} for row in rows]))
    args.run_json.write_bytes(j(run))

def test(cli):
    with tempfile.TemporaryDirectory(prefix="packed-controls-",dir=os.environ.get("RUNNER_TEMP")) as tmp:
        root=Path(tmp);repo=root/"subject";repo.mkdir()
        q.git(repo,"init","-q")
        for path in SOURCES:
            output=repo/path;output.parent.mkdir(parents=True,exist_ok=True);output.write_text(f"{path}\n")
        (repo/"rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.100.0"\n')
        (repo/".cargo").mkdir()
        (repo/".cargo/config.toml").write_text('[build]\njobs = 1\n')
        q.git(repo,"add",".")
        q.git(repo,"-c","user.name=Fixture","-c","user.email=fixture@invalid","commit","-qm","accepted fixture")
        group=q.git(repo,"rev-parse","HEAD");tree=q.git(repo,"rev-parse","HEAD^{tree}")
        original=argparse.Namespace(group=group,generation=group,tree=tree,repository=q.REPO,subject_identity="f"*64,
                                    run_id=71,attempt=1,shard_1_id=81,shard_2_id=82,prefix="packed",control=repo,
                                    subject_repo=repo,job_name=q.PACKED_JOB)
        def judge(label, good=False, alter=None, after=None, rebind=False):
            work=root/label;work.mkdir();args=copy.copy(original)
            create(args,work,alter,rebind)
            if after: after(args)
            try:
                q.subject(args)
                q.native_job(args)
                evidence=q.stage_artifacts(args,work)
                q.verify_shards(args,work,evidence,cli.native_binary,{"PATH":os.environ["PATH"]})
            except (ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
                if good: raise
                print(f"refused {label}: {error}",flush=True)
            else:
                if not good: raise ValueError(f"unexpected acceptance: {label}")
                print(f"accepted {label}",flush=True)
        judge("two-partition",good=True)
        def manifest_change(fn):
            def change(shards, job, run):
                doc=json.loads(shards[0]["producer.json"])
                fn(doc)
                shards[0]["producer.json"]=j(doc)
            return change
        for step, result in [("Build the test binaries one memory-heavy crate at a time","skipped"),
                             ("Isolate policy configuration outputs","skipped"),
                             ("Repository policy preflight","failure"),("Repository policy preflight","skipped"),
                             ("Verify transferred native policy preflight","cancelled"),("Restore native policy preflight","skipped")]:
            def deny_step(shards, job, run, name=step, conclusion=result):
                next(v for v in job["steps"] if v["name"]==name)["conclusion"]=conclusion
            judge("native-"+step.replace(" ","-")+"-"+result,alter=deny_step)
        def reorder(shards,job,run):
            steps={s["name"]:s for s in job["steps"]}
            first=steps["Repository policy preflight"]; second=steps["Execute first native partition"]
            first["number"],second["number"]=second["number"],first["number"]
        judge("policy-after-first-reader",alter=reorder)
        for key,val in [("schema","old"),("cargo_argv",q.WORKSPACE_ARGV+["--tests"]),("cargo_exit",1),
                        ("nextest_exit",False),("fresh_units",True),("rebuilt_units",0),
                        ("binaries_sha256","e"*64),("compiler_artifacts_sha256","e"*64)]:
            judge("preparation-"+key,alter=manifest_change(lambda doc,k=key,v=val:doc["workspace_preparation"].update({k:v})),rebind=True)
        judge("missing-supervisor",alter=manifest_change(lambda doc:doc["files"].pop("/workspace/build/target/debug/xtask")),rebind=True)
        judge("non-executable-supervisor",alter=manifest_change(lambda doc:doc["files"]["/workspace/build/target/debug/xtask"].update(mode=0o644)),rebind=True)
        judge("changed-supervisor-target",alter=manifest_change(lambda doc:doc["files"]["/workspace/build/target/debug/xtask"].update(resolved="/other")),rebind=True)
        judge("missing-workspace-receipt",alter=manifest_change(lambda doc:doc.pop("workspace_preparation")),rebind=True)
        judge("preparation-stale-subject",alter=manifest_change(lambda doc:doc["subject"].update(attempt="7")),rebind=True)
        judge("preparation-wrong-profile",alter=manifest_change(lambda doc:doc["subject"]["build_settings"].update(CARGO_PROFILE_DEV_DEBUG="2")),rebind=True)
        judge("preparation-wrong-compiler",alter=manifest_change(lambda doc:doc["subject"].update(rustc="rustc unknown")),rebind=True)
        judge("preparation-changed-lock",alter=manifest_change(lambda doc:doc["files"]["Cargo.lock"].update(sha256="1"*64)),rebind=True)
        judge("preparation-changed-cargo-config",alter=manifest_change(lambda doc:doc["subject"].update(cargo_configs={})),rebind=True)
        def invalid_unit(shards,job,run):
            units=json.loads(shards[0]["compiler-artifacts.json"]);units[0].pop("features")
            raw=j(units);shards[0]["compiler-artifacts.json"]=raw
            manifest=json.loads(shards[0]["producer.json"]);manifest["compiler_artifacts_sha256"]=digest(raw)
            manifest["workspace_preparation"]["compiler_artifacts_sha256"]=digest(raw);shards[0]["producer.json"]=j(manifest)
        judge("preparation-missing-unit-feature-context",alter=invalid_unit,rebind=True)
        def all_fresh(shards,job,run):
            units=json.loads(shards[0]["compiler-artifacts.json"])
            for unit in units:
                unit["fresh"]=True
            raw=j(units);shards[0]["compiler-artifacts.json"]=raw
            doc=json.loads(shards[0]["producer.json"])
            doc["compiler_artifacts_sha256"]=digest(raw)
            doc["workspace_preparation"].update(fresh_units=len(units),rebuilt_units=0,compiler_artifacts_sha256=digest(raw))
            shards[0]["producer.json"]=j(doc)
        judge("all-units-fresh",good=True,alter=all_fresh,rebind=True)
        def stale_controller(args):
            pages=json.loads(args.artifacts_json.read_text())
            ctrl=next(row for page in pages for row in page["artifacts"] if "dag-controller" in row["name"])
            ctrl["workflow_run"]["head_sha"]="d"*40
            args.artifacts_json.write_bytes(j(pages))
        judge("foreign-controller-artifact",after=stale_controller)
        def change_transfer(args):
            api=json.loads(args.artifacts_json.read_text())
            api[-1]["artifacts"][0]["name"]="rust-dag-policy-preflight-71-0"
            args.artifacts_json.write_bytes(j(api))
        judge("stale-native-policy-transfer",after=change_transfer)
        judge("missing-runner",alter=lambda s,j,r:j.update(runner_name=""))
        judge("boolean-runner-group-id",alter=lambda s,j,r:j.update(runner_group_id=False))
        judge("foreign-runner",alter=lambda s,j,r:j.update(runner_group_name="Default",runner_group_id=1))
        judge("cancelled-job",alter=lambda s,j,r:j.update(conclusion="cancelled"))
        judge("stale-attempt",alter=lambda s,j,r:j.update(run_attempt=7))
        judge("cancelled-run",alter=lambda s,j,r:r.update(status="completed",conclusion="cancelled"))
        judge("old-run",alter=lambda s,j,r:r.update(id=79))
        judge("missing-step",alter=lambda s,j,r:j["steps"].pop())
        judge("skipped-perl",alter=lambda s,j,r:next(x for x in j["steps"] if x["name"].startswith("Perl adapter")).update(conclusion="skipped"))
        judge("failed-producer",alter=lambda s,j,r:j["steps"][7].update(conclusion="failure"))
        judge("incorrect-artifact-id",after=lambda a:setattr(a,"shard_1_id",8081))
        judge("repeated-id",after=lambda a:setattr(a,"shard_1_id",a.shard_2_id))
        judge("bad-zip-digest",after=lambda a:(a.evidence_dir/f"{a.shard_1_id}.zip").write_bytes(b"bad"))
        judge("producer-missing",alter=lambda s,j,r:s[0].pop("producer.json"))
        judge("producer-mismatch",after=lambda a:setattr(a,"producer","0"*64))
        judge("compiler-changed",alter=lambda s,j,r:s[0].update({"compiler-artifacts.json":b"[]"}))
        judge("binaries-changed",alter=lambda s,j,r:s[0].update({"binaries.json":b"{}"}))
        judge("changed-selection",alter=lambda s,j,r:s[1].update({"native-argv-run.bin":argv("run",1)}))
        judge("truncated-full",alter=lambda s,j,r:s[0].update({"list-all.txt":b"b one\n"}))
        judge("missing-case",alter=lambda s,j,r:s[1].update({"junit.xml":s[0]["junit.xml"]}))
        judge("duplicate-rows",alter=lambda s,j,r:s[1].update({"list-2.txt":b"b one\n"}))
        judge("source-changed",alter=lambda s,j,r:s[1].update({"run-context.txt":s[1]["run-context.txt"].replace(group.encode(),b"a"*40)}))
        judge("foreign-protected-ref",alter=lambda s,j,r:r.update(head_sha="e"*40))
        if cli.historical_dir:
            for row in json.loads((cli.historical_dir/"artifact-index.json").read_text()):
                if "-shard-1-" in row["name"]:
                    historical=cli.historical_dir/f"{row['id']}.zip"
                    try:q.stage_archive(historical,row["digest"],row["size_in_bytes"],1,root)
                    except ValueError as e:
                        assert "missing native files:" in str(e) and "producer.json" in str(e),e
                        print(f"historical artifact {row['id']} bound by GitHub size and digest, refused: {e}")
                    else: raise AssertionError("historical untracked producer accepted")
                    break
            else:raise ValueError("historical control missing")

def full_entry(cli):
    # This lane only writes Git objects and refs in a new fixture repository.
    # A shared object store preserves complete historical trees without recopying C.
    control=cli.full_control.resolve()
    output=cli.fixture_output.resolve()
    output.mkdir(parents=True,exist_ok=False)
    repo=output/"subject"
    repo.mkdir()
    q.git(repo,"init","-q")
    objects=q.git(control,"rev-parse","--path-format=absolute","--git-path","objects")
    if "\n" in objects or not Path(objects).is_dir():raise ValueError("invalid control object store")
    (repo/".git/objects/info/alternates").write_text(objects+"\n")
    base=q.git(control,"rev-parse","HEAD")
    path="crates/ripr/src/lib.rs"
    def read(*cmd):
        return subprocess.check_output(["git","-C",str(repo),*cmd])
    def write(data,*cmd):
        return subprocess.check_output(["git","-C",str(repo),*cmd],input=data).decode().strip()
    original=read("cat-file","blob",base+":"+path)
    new_blob=write(original+b"\n// Local qualification fixture.\nconst _: () = ();\n","hash-object","-w","--stdin")
    # Rebuild four tree objects. Unchanged entries still name the complete C tree.
    oid=new_blob
    for part in [Path(path),*list(Path(path).parents)[:-1]]:
        parent=part.parent.as_posix()
        old_tree=base+"^{tree}" if parent=="." else base+":"+parent
        entries=read("ls-tree","-z",old_tree).split(b"\0")
        rows=[];found=False
        for row in entries:
            if not row:continue
            meta, name=row.split(b"\t",1)
            if name==part.name.encode():
                mode,kind,old=meta.split()
                meta=b" ".join([mode,kind,oid.encode()]);found=True
            rows.append(meta+b"\t"+name+b"\0")
        if not found:raise ValueError("fixture path outside accepted tree")
        oid=write(b"".join(rows),"mktree","-z")
    tree=oid
    def commit(msg):
        return q.git(repo,"-c","user.name=Fixture","-c","user.email=fixture@invalid",
                     "commit-tree",tree,"-p",base,"-m",msg)
    head=commit("Independent reviewed fixture source"); group=commit("Native-shaped fixture (#1)")
    q.git(repo,"update-ref","refs/heads/reviewed-fixture",head)
    q.git(repo,"update-ref","refs/heads/composed-fixture",group)
    if cli.checkout_subject:
        q.git(repo,"checkout","--quiet","--detach",group)
    ref=f"refs/heads/gh-readonly-queue/main/pr-1-{base}"
    remote=output/"native.git"
    subprocess.run(["git","init","--bare","-q",str(remote)],check=True)
    (remote/"objects/info/alternates").write_text(str(repo/".git/objects")+"\n")
    for name,value in [("refs/heads/main",base),("refs/pull/1/head",head),(ref,group)]:
        q.git(remote,"update-ref",name,value)
    q.git(repo,"remote","add","origin",str(remote))
    q.git(repo,"update-ref","refs/remotes/origin/main",base)
    native={"action":"checks_requested","repository":{"full_name":q.REPO,"id":q.REPO_ID,"node_id":"R_fixture"},
            "merge_group":{"head_sha":group,"base_sha":base,"head_ref":ref,"base_ref":"refs/heads/main"}}
    subject={"version":3,"kind":"merge-group","repository":q.REPO,"repository_id":"R_fixture",
             "destination_repository_id":"R_fixture","destination_ref":"refs/heads/main","head_ref":ref,"pr_number":1,
             "head":head,"base":base,"merge":group,"tree":tree,"parents":[base],"workflow_generation":base,
             "request_id":"71-1","run_id":"71","run_attempt":"1","pr_id":"PR_fixture"}
    compact=json.dumps(subject,sort_keys=True,separators=(",",":"))
    identity=digest(compact.encode())
    args=argparse.Namespace(control=control,subject_repo=repo,generation=base,group=group,tree=tree,subject_identity=identity,
                            prefix="packed",repository=q.REPO,run_id=71,attempt=1,shard_1_id=81,shard_2_id=82,
                            job_name=q.PACKED_JOB,out=output/"product-receipt.json")
    create(args,output)
    (output/"event.json").write_bytes(j(native))
    (output/"subject.json").write_text(compact+"\n")
    (output/"members.json").write_bytes(j([{"pr":1,"head":head,"queue_entry":"MQ_fixture"}]))
    (output/"fixture.json").write_bytes(j({"fixture":True,"generation":base,"base":base,"head":head,"group":group,
                                            "tree":tree,"subject_identity":identity,"repository":q.REPO,
                                            "run_id":"71","run_attempt":"1"}))
    # Execute the public runner CLI as it will be called from the trusted job.
    argv=[sys.executable,"-I",str(Path(__file__).resolve().with_name("qualification_product.py"))]
    for key,val in vars(args).items():
        argv+=["--"+key.replace("_","-"),str(val)]
    (output/"argv.json").write_bytes(j(argv))
    if cli.prepare_only:
        print("Prepared complete inputs without executing native qualification:",output)
        return
    subprocess.run(argv,check=True)
    result=json.loads(args.out.read_text())
    assert result["subject_identity"]==identity and result["group"]==group and result["generation"]==base
    assert result["schema"]=="ripr-packed-qualification-v2"
    assert result["workspace_preparation"]==result["ci_policy"]=="success"
    print("Public verifier entry accepted matched B/H/G fixture:",output)

if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    mode=parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--native-binary",type=Path)
    mode.add_argument("--full-control",type=Path)
    parser.add_argument("--historical-dir",type=Path)
    parser.add_argument("--fixture-output",type=Path)
    parser.add_argument("--checkout-subject",action="store_true")
    parser.add_argument("--prepare-only",action="store_true")
    options=parser.parse_args()
    if options.full_control:
        if not options.fixture_output:parser.error("--full-control requires --fixture-output")
        full_entry(options)
    else:
        test(options)
