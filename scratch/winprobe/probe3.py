#!/usr/bin/env python3
"""Round 3 (scratch): selectors, parallel cold-cache runs, MCP walk."""
import argparse, json, os, shutil, subprocess, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import probe2 as P

ROWS = P.ROWS
note = P.note


def selectors(ripr, repo, rel, line, out, env):
    ab = os.path.join(repo, *rel.split("/"))
    forms = {"rel-fwd": rel, "rel-back": rel.replace("/", "\\"), "dot-back": ".\\" + rel.replace("/", "\\"),
             "abs-back": ab, "abs-fwd": ab.replace("\\", "/"), "abs-lower-drive": ab[0].lower() + ab[1:],
             "rel-upper": rel.upper(), "abs-verbatim": "\\\\?\\" + ab}
    for label, f in forms.items():
        sel = "%s:%d" % (f, line)
        for cmd in (["explain", "--base", "HEAD", sel], ["context", "--base", "HEAD", "--at", sel]):
            rc, so, se, _ = P.run([ripr] + cmd, cwd=repo, env=env)
            note(step="selector", repo=os.path.basename(repo), cmd=cmd[0], label=label, rc=rc, out_bytes=len(so), stderr=P.dec(se)[:200])
    # from a subdirectory with a cwd-relative selector
    sub = os.path.dirname(ab)
    rc, so, se, _ = P.run([ripr, "explain", "--base", "HEAD", "%s:%d" % (os.path.basename(ab), line)], cwd=sub, env=env)
    note(step="selector", repo=os.path.basename(repo), cmd="explain", label="subdir-cwd-relative", rc=rc, out_bytes=len(so), stderr=P.dec(se)[:200])


def parallel(ripr, repo, out, env, n=8, rounds=4):
    base = None
    for r in range(rounds):
        for d in ("target/ripr", ".ripr/cache"):
            shutil.rmtree(os.path.join(repo, *d.split("/")), ignore_errors=True)
        res = [None] * n

        def one(i):
            res[i] = P.run([ripr, "check", "--base", "HEAD", "--format", "json"], cwd=repo, env=env, timeout=300)
        ts = [threading.Thread(target=one, args=(i,)) for i in range(n)]
        [t.start() for t in ts]
        [t.join() for t in ts]
        bad = []
        for i, (rc, so, se, dt) in enumerate(res):
            f, d = P.findings(so)
            lim = (d or {}).get("run_limitations")
            key = json.dumps([f, lim], sort_keys=True)
            if base is None:
                base = key
            if rc != 0 or key != base:
                bad.append({"i": i, "rc": rc, "stderr": P.dec(se)[-300:], "key": key[:300]})
                P.save(out, "parallel/%s-r%d-%d" % (os.path.basename(repo), r, i), rc, so, se)
        note(step="parallel", repo=os.path.basename(repo), round=r, n=n, bad=bad, max_s=round(max(x[3] for x in res), 1))


def mcp(ripr, repo, out, env):
    p = subprocess.Popen([ripr, "mcp", "--stdio"], cwd=repo, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    lines = []

    def rd():
        for l in p.stdout:
            lines.append(l)
    threading.Thread(target=rd, daemon=True).start()
    n = [0]

    def call(method, params=None, wait=120):
        n[0] += 1
        i = n[0]
        m = {"jsonrpc": "2.0", "id": i, "method": method}
        if params is not None:
            m["params"] = params
        p.stdin.write((json.dumps(m) + "\n").encode()); p.stdin.flush()
        t = time.time()
        while time.time() - t < wait:
            for l in list(lines):
                try:
                    d = json.loads(l)
                except Exception:
                    continue
                if d.get("id") == i:
                    return d
            time.sleep(0.05)
        return {"timeout": method}

    def tool(name, args):
        d = call("tools/call", {"name": name, "arguments": args})
        r = d.get("result", d)
        txt = ""
        for c in (r.get("content") or []):
            txt += c.get("text", "")
        open(os.path.join(out, "mcp-%s-%s.json" % (os.path.basename(repo), name)), "w", encoding="utf-8").write(json.dumps(d, indent=1, ensure_ascii=False))
        try:
            js = json.loads(txt)
        except Exception:
            js = None
        note(step="mcp", repo=os.path.basename(repo), tool=name, isError=r.get("isError"), err=d.get("error") or d.get("timeout"), text=txt[:260] if (js is None or r.get("isError")) else None,
             backslashes=txt.count("\\\\"))
        return js, r

    os.makedirs(out, exist_ok=True)
    call("initialize", {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "p", "version": "0"}})
    p.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n'); p.stdin.flush()
    tool("ripr_workspace_status", {})
    tool("ripr_refresh", {"base": "HEAD~1"})
    gaps, _ = tool("ripr_list_gaps", {})
    cid = None

    def find(o):
        nonlocal cid
        if isinstance(o, dict):
            if cid is None and isinstance(o.get("canonical_id"), str):
                cid = o["canonical_id"]
            for v in o.values():
                find(v)
        elif isinstance(o, list):
            for v in o:
                find(v)
    find(gaps)
    note(step="mcp-gap", canonical_id=cid)
    if cid:
        for t in ("ripr_get_gap", "ripr_get_repair_card", "ripr_get_top_limitation", "ripr_prepare_repair"):
            tool(t, {"canonical_id": cid})
    tool("ripr_list_repair_attempts", {})
    tool("ripr_workspace_status", {})
    p.stdin.close()
    try:
        rc = p.wait(15)
    except subprocess.TimeoutExpired:
        p.kill(); rc = "KILLED"
    note(step="mcp-exit", rc=rc, stderr=P.dec(p.stderr.read())[-300:])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True); ap.add_argument("--work", required=True); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    ripr = os.path.abspath(a.bin); out = os.path.abspath(a.out)
    src = os.path.join(os.path.abspath(a.work), "My Projects (ripr) é")
    work = os.path.join(os.path.abspath(a.work), "r3"); shutil.rmtree(work, ignore_errors=True); os.makedirs(work); os.makedirs(out, exist_ok=True)
    env = dict(os.environ); env.update(P.GENV); env["PATH"] = os.path.dirname(ripr) + os.pathsep + env.get("PATH", "")
    steps = [
        lambda: selectors(ripr, os.path.join(src, "humanize"), "src/humanize/filesize.py", 97, out, env),
        lambda: selectors(ripr, os.path.join(src, "semver"), "src/eval.rs", 43, out, env),
        lambda: [parallel(ripr, os.path.join(src, n), out, env) for n in ("semver", "humanize", "ms")],
    ]
    def mcp_step():
        repo = os.path.join(work, "mcp é", "first test")
        P.first_test_repo(repo, "\r\n")
        mcp(ripr, repo, out, env)
    steps.append(mcp_step)
    for fn in steps:
        try:
            fn()
        except Exception:
            import traceback
            note(step="harness_error", tb=traceback.format_exc()[-800:])
    json.dump(ROWS, open(os.path.join(out, "summary3.json"), "w", encoding="utf-8"), indent=1, ensure_ascii=False)


if __name__ == "__main__":
    main()
