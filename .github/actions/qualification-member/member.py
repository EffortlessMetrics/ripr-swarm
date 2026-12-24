"""Observe one native RIPR queue member; authentication and product proof have separate owners."""
from fnmatch import fnmatchcase
import json
import os
from pathlib import Path
import re
import subprocess
import sys

REPO = "EffortlessMetrics/ripr-swarm"
REPO_ID = 1243918801
ROOT = ".github/workflows/ripr-qualification.yml"
SHA = re.compile(r"[0-9a-f]{40}")
QUEUE = re.compile(r"refs/heads/gh-readonly-queue/main/pr-([1-9][0-9]*)-([0-9a-f]{40})")
THREADS = """query($pr:Int!, $after:String) {
  repository(owner:"EffortlessMetrics",name:"ripr-swarm") {
    databaseId pullRequest(number:$pr) {
      id headRefOid reviewDecision mergeQueueEntry{id}
      reviewThreads(first:100,after:$after) { nodes{isResolved} pageInfo{hasNextPage endCursor} }
    }
  }
}"""


def require(ok, message):
    if not ok:
        raise ValueError(message)


def command(*args):
    return subprocess.check_output(args, text=True, timeout=60).strip()


def api(*args):
    return json.loads(command("gh", "api", *args))


def git(*args):
    return command("git", *args)


def identity(sha):
    require(isinstance(sha, str) and SHA.fullmatch(sha), "invalid Git identity")
    return sha


def natural(value):
    return type(value) is int and value > 0


def sha_ref(ref):
    doc = api(f"repos/{REPO}/git/ref/{ref.removeprefix('refs/')}")
    require(doc["ref"] == ref and doc["object"]["type"] == "commit", "wrong native ref")
    return identity(doc["object"]["sha"])


def check_run(event_name, run, attempt, run_head):
    doc = api(f"repos/{REPO}/actions/runs/{run}")
    workflow = doc["workflow_id"]
    number = doc["run_number"]
    def row_ok(row):
        return (row["event"] == event_name and row["head_sha"] == run_head
                and row["repository"]["id"] == REPO_ID and row["workflow_id"] == workflow
                and natural(row["id"]) and natural(row["run_attempt"]) and natural(row["run_number"]))
    require(natural(workflow) and row_ok(doc) and doc["id"] == run and doc["run_attempt"] == attempt
            and doc["path"].split("@", 1)[0] == ROOT, "wrong current workflow or attempt")
    seen = set()
    total = None
    found = False
    for page in range(1, 11):
        frame = api(f"repos/{REPO}/actions/workflows/{workflow}/runs?head_sha={run_head}&event={event_name}&per_page=100&page={page}")
        if total is None:
            total = frame["total_count"]
        rows = frame["workflow_runs"]
        require(natural(total) and total == frame["total_count"] and isinstance(rows, list) and rows,
                "incomplete workflow history")
        for row in rows:
            require(row_ok(row) and row["id"] not in seen, "foreign or duplicate run")
            seen.add(row["id"])
            if row["id"] == run:
                require((row["run_attempt"], row["run_number"]) == (attempt, number), "replaced attempt")
                found = True
            else:
                require(row["run_number"] < number, "superseded run")
        if len(seen) == total:
            require(found, "current run absent from history")
            return
        require(len(seen) < total, "run count mismatch")
    raise ValueError("run history incomplete")


def integration_paths(base, subject):
    raw = subprocess.check_output(
        ["git", "diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--name-only", "-z",
         base, subject, "--"], timeout=60)
    require(raw.endswith(b"\0"), "missing or incomplete integrated diff")
    return set(raw[:-1].decode("utf-8").split("\0"))


def changed_scope(endpoint, count, base, subject):
    # The incumbent "Resolve queued PR" classifier considers both sides of renames.
    require(natural(count) and count <= 3000, "missing or truncated changed paths")
    rows = []
    for page in range(1, (count + 99) // 100 + 1):
        batch = api(f"{endpoint}/files?per_page=100&page={page}")
        require(isinstance(batch, list) and len(batch) == min(100, count - len(rows)),
                "incomplete changed paths")
        rows.extend(batch)
    seen = set()
    paths = []
    for row in rows:
        path = row["filename"]
        require(isinstance(path, str) and path and path not in seen, "duplicate or missing changed path")
        seen.add(path)
        paths.append(path)
        previous = row.get("previous_filename")
        if row["status"] == "renamed" or previous is not None:
            require(isinstance(previous, str) and previous, "missing previous filename")
            paths.append(previous)
    # A destination-side rename can retarget a source edit. Route only if the
    # complete native PR roster (both rename sides) also describes the actual tree.
    require(set(paths) == integration_paths(base, subject), "changed paths differ on integration tree")
    excluded = ("CHANGELOG.md", "Cargo.toml", "Cargo.lock", "crates/ripr/Cargo.toml",
                "docs/OUTPUT_SCHEMA.md", "docs/ci/PRODUCT_GATE_PLAN.md",
                ".agents/skills/*", ".claude/skills/*", "docs/agent-context/*")
    included = ("docs/specs/*", "docs/handoffs/*", "docs/spec-index.d/*", "policy/doc-artifacts.d/*",
                ".ripr/traceability.d/*", "changelog.d/*", "fixtures/*-verdict-corpus/spec-scopes/*", "*.md")
    docs = all(not any(fnmatchcase(path, pat) for pat in excluded)
               and any(fnmatchcase(path, pat) for pat in included) for path in paths)
    return str(docs).lower(), str('docs/CI.md' in paths).lower()


def native_labels(pr):
    names = [row['name'] for row in pr['labels']]
    require(all(isinstance(name,str) and name and not any(x in name for x in (',','\n','\r')) for name in names)
            and len(set(names)) == len(names), 'ambiguous label set')
    return sorted(names)


def eligibility(pr, number, base, head, event_name):
    require(pr["number"] == number and pr["state"] == "open" and pr["draft"] is False,
            "member closed, moved or draft")
    require(pr["head"]["sha"] == head and pr["base"]["sha"] == base and pr["base"]["ref"] == "main",
            "head or base changed")
    for side in ("head", "base"):
        repo = pr[side]["repo"]
        require(repo["id"] == REPO_ID and repo["full_name"] == REPO, "foreign repository")
    if event_name == "pull_request":
        require(any(label["name"] == "merge-ready" for label in pr["labels"]), "head admission withdrawn")
    node = pr["node_id"]
    require(isinstance(node, str) and re.fullmatch(r"[A-Za-z0-9_=-]+", node), "invalid PR node")
    return node


def read_entry(number, node, head, queued):
    after = None
    cursors = set()
    previous_entry = None
    for index in range(100):
        args = ["graphql", "-f", "query=" + THREADS, "-F", f"pr={number}"]
        if after is not None:
            args.extend(["-f", "after=" + after])
        frame = api(*args)
        require(not frame.get("errors"), "native review unavailable")
        repository = frame["data"]["repository"]
        pr = repository["pullRequest"]
        require(repository["databaseId"] == REPO_ID and pr["id"] == node and pr["headRefOid"] == head
                and pr["reviewDecision"] in (None,"APPROVED","REVIEW_REQUIRED"),
                "review rejected or member replaced")
        entry = None
        if queued:
            queue_entry = pr["mergeQueueEntry"]
            require(isinstance(queue_entry, dict), "member withdrawn")
            entry = queue_entry["id"]
            require(isinstance(entry,str) and entry and (index == 0 or entry == previous_entry),
                    "missing or replaced queue entry")
        previous_entry = entry
        threads = pr["reviewThreads"]
        nodes = threads["nodes"]
        require(isinstance(nodes,list) and all(thread["isResolved"] is True for thread in nodes),
                "unresolved or unavailable review threads")
        page = threads["pageInfo"]
        if page["hasNextPage"] is False:
            return entry
        after = page["endCursor"]
        require(page["hasNextPage"] is True and isinstance(after,str) and after and after not in cursors,
                "incomplete review pagination")
        cursors.add(after)
    raise ValueError("unbounded review pagination")


def observe(env):
    event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text())
    repo = event["repository"]
    require(repo["id"] == REPO_ID and repo["full_name"] == env["GITHUB_REPOSITORY"] == REPO
            and env["GITHUB_REPOSITORY_ID"] == str(REPO_ID), "wrong repository")
    generation = identity(env["GENERATION"])
    require(generation == env["GITHUB_WORKFLOW_SHA"] == git("-C","control","rev-parse","HEAD"),
            "control generation changed")
    event_name = env["GITHUB_EVENT_NAME"]
    subject = identity(env["GITHUB_SHA"])
    require(git("rev-parse","HEAD") == subject, "wrong subject checkout")
    tree = identity(git("rev-parse","HEAD^{tree}"))
    parents = git("show","-s","--format=%P",subject).split()
    queued = event_name == "merge_group"
    if queued:
        group = event["merge_group"]
        ref = group["head_ref"]
        match = QUEUE.fullmatch(ref)
        require(match and ref == env["GITHUB_REF"] and event["action"] == "checks_requested"
                and group["base_ref"] == "refs/heads/main" and subject == group["head_sha"], "wrong native group")
        number = int(match[1])
        base = identity(group["base_sha"])
        require(parents == [base] and sha_ref(ref) == subject, "unsupported prefix or replaced group")
    else:
        action = event["action"]
        require(event_name == "pull_request" and (
            action in ("opened", "synchronize", "reopened", "ready_for_review")
            or (action == "labeled" and event["label"]["name"] == "merge-ready")),
            "unsupported admission event")
        number = event["number"]
        ep = event["pull_request"]
        base = identity(ep["base"]["sha"])
        require(natural(number) and env["GITHUB_REF"] == f"refs/pull/{number}/merge"
                and ep["number"] == number and parents == [base, identity(ep["head"]["sha"])],
                "wrong PR preview")
    endpoint = f"repos/{REPO}/pulls/{number}"
    pr = api(endpoint)
    head = identity(pr["head"]["sha"])
    node = eligibility(pr, number, base, head, event_name)
    if queued:
        require(match[2] in (head,base) and git("show","-s","--format=%s",subject).endswith(f"(#{number})"),
                "group ref or subject names another member")
        pull_ref = f"refs/pull/{number}/head"
        git("fetch","--quiet","--no-tags","origin",pull_ref)
        require(git("rev-parse","FETCH_HEAD") == head, "fetched PR head changed")
    else:
        require(ep["head"]["sha"] == head and ep["node_id"] == node, "event head or node changed")
    docs_only, embedded = changed_scope(endpoint, pr["changed_files"], base, subject)
    labels = native_labels(pr)
    entry = read_entry(number, node, head, queued)
    require(not git("diff","--name-only",generation,base,"--",".github/actions/pr-candidate-admission",
                    ".github/actions/verify-merge-group-subject",".github/workflows/routed-rust.yml"),
            "accepted control and destination policy have diverged")
    require(git("rev-parse",base+":policy/release-hard-cut-admission.json")
            == git("hash-object","--no-filters","policy/release-hard-cut-admission.json"),
            "protected admission policy unavailable")
    require(sha_ref("refs/heads/main") == base, "protected destination moved")
    latest_pr = api(endpoint)
    require(eligibility(latest_pr, number, base, head, event_name) == node
            and native_labels(latest_pr) == labels and latest_pr["changed_files"] == pr["changed_files"],
            "PR changed during eligibility")
    run,attempt = (int(env[k]) for k in ("GITHUB_RUN_ID","GITHUB_RUN_ATTEMPT"))
    require(natural(run) and natural(attempt), "invalid run attempt")
    check_run(event_name,run,attempt,subject if queued else head)
    member = dict(repository=REPO_ID,pr=number,node=node,base=base,head=head,subject=subject,tree=tree,
                  generation=generation,queue_entry=entry,run=run,attempt=attempt,event=event_name,docs_only=docs_only,embedded_contract=embedded,labels=labels)
    members = [dict(pr=number,head=head,queue_entry=entry)] if queued else []
    return {"observed":member, "members":members, "pr":number, "node":node, "base":base, "head":head,
            "tree":tree, "docs-only":docs_only,"embedded-contract":embedded,"labels":",".join(labels)}


def seal(env):
    member = json.loads(env["OBSERVED"])
    reason = env["ADMISSION_REASON"]
    require(env["ADMISSION_STATUS"] == env["CUT_STATUS"] == "admitted"
            and env["ADMISSION_GENERATION"] == "native-h-admission-v1"
            and reason == "candidate_current_unique_bounded"
            and env["HISTORY_SYNC_STATUS"] == "not_requested", "unsupported admission disposition")
    member["reason"] = reason
    expected = env.get("EXPECTED_MEMBER","")
    require((env["PHASE"] == "initial" and not expected) or
            (env["PHASE"] == "final" and json.loads(expected) == member), "missing, changed or stale admission")
    return {"member":member, "reason":reason}


if __name__ == "__main__":
    try:
        outputs = seal(os.environ) if sys.argv[1:] == ["seal"] else observe(os.environ)
        with open(os.environ["GITHUB_OUTPUT"],"a",encoding="utf-8") as out:
            for name,value in outputs.items():
                text = value if isinstance(value,str) else json.dumps(value,sort_keys=True,separators=(",",":"))
                require("\r" not in text and "\n" not in text, "invalid native output")
                print(f"{name}={text}",file=out)
    except (ValueError,KeyError,TypeError,OSError,subprocess.SubprocessError) as exc:
        print(f"qualification member refused ({type(exc).__name__})",file=sys.stderr)
        sys.exit(1)
