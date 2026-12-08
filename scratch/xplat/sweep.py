#!/usr/bin/env python3
"""Cross-platform output determinism sweep (scratch, never merged; #14230).

run:     python sweep.py run --repo REPO --bin RIPR --work DIR --out OUT
compare: python sweep.py compare --report REPORT_DIR OUT_LINUX OUT_MACOS OUT_WINDOWS

Every fixture under fixtures/ with input/ and diff.patch is copied (minus
expected/) into one git workspace, laid out exactly as in the checkout, and run
from that workspace's root with relative --root/--diff text, as goldens do.
Raw stdout bytes are kept; comparison masks only the workspace's absolute
directory (every host spelling), so a separator difference inside a relative
path stays visible.
"""
import argparse
import concurrent.futures as cf
import difflib
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

PIN = "unix_ms:1765000000000"
ALL_FORMATS = [
    "human", "human-full", "json", "json-compact", "json-terse", "sarif",
    "sarif-compact", "agent", "github", "missed-txt", "check-findings-json",
]
REPO_FORMATS = ["repo-exposure-json", "repo-sarif", "repo-seams-md", "repo-exposure-md"]
IS_WIN = os.name == "nt"
GIT_ENV = {
    "GIT_AUTHOR_NAME": "ripr-fixture", "GIT_AUTHOR_EMAIL": "ripr-fixture@example.invalid",
    "GIT_COMMITTER_NAME": "ripr-fixture", "GIT_COMMITTER_EMAIL": "ripr-fixture@example.invalid",
    "GIT_AUTHOR_DATE": "2025-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2025-01-01T00:00:00Z",
}


def git(cwd, *args):
    env = dict(os.environ, **GIT_ENV)
    for k in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"):
        env.pop(k, None)
    subprocess.run(["git", "-c", "commit.gpgsign=false", *args], cwd=cwd, env=env, check=True,
                   stdout=subprocess.DEVNULL)


def fixtures(repo):
    out = []
    for d in sorted((repo / "fixtures").iterdir()):
        if (d / "input").is_dir() and (d / "diff.patch").is_file():
            out.append(d.name)
    return out


def to_crlf(path):
    for p in path.rglob("*"):
        if not p.is_file():
            continue
        data = p.read_bytes()
        if b"\0" in data:
            continue
        try:
            data.decode("utf-8")
        except UnicodeDecodeError:
            continue
        new = data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")
        if new != data:
            p.write_bytes(new)


def stage(repo, ws, names, crlf):
    if ws.exists():
        shutil.rmtree(ws)
    ws.mkdir(parents=True)
    ignore = shutil.ignore_patterns("expected", "target")
    for n in names:
        shutil.copytree(repo / "fixtures" / n, ws / "fixtures" / n, ignore=ignore)
        if crlf:
            to_crlf(ws / "fixtures" / n / "input")
    shutil.copy(repo / "Cargo.toml", ws / "Cargo.toml")
    git(ws, "init", "--quiet", "--initial-branch=main")
    # LF checkouts everywhere; the CRLF copy is what core.autocrlf=true
    # gives a Windows user: LF in the index, CRLF in the working tree.
    git(ws, "config", "core.autocrlf", "true" if crlf else "false")
    git(ws, "add", "--all")
    git(ws, "commit", "--quiet", "--no-verify", "--message", "fixture")


def spellings(p):
    p = str(p)
    s = {p, p.replace("\\", "/"), p.replace("\\", "\\\\")}
    try:
        r = os.path.realpath(p)
        s |= {r, r.replace("\\", "/"), r.replace("\\", "\\\\")}
    except OSError:
        pass
    if IS_WIN and len(p) > 1 and p[1] == ":":
        for x in list(s):
            s.add(x[0].lower() + x[1:])
            s.add(x[0].upper() + x[1:])
            s.add("\\\\?\\" + x)
            s.add("//?/" + x.replace("\\", "/"))
    return sorted(s, key=len, reverse=True)


def check_args(fmt, root, diff):
    a = ["check", "--root", root, "--diff", diff, "--mode", "fast"]
    if fmt == "human":
        a.append("--legend")
    else:
        a += ["--format", fmt]
    return a


def main_run(ns):
    repo = Path(ns.repo).resolve()
    work = Path(ns.work).resolve()
    out = Path(ns.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    binp = str(Path(ns.bin).resolve())
    names = fixtures(repo)
    if ns.limit:
        names = names[: ns.limit]
    ws, wsc = work / "ws", work / "wscrlf"
    stage(repo, ws, names, False)
    stage(repo, wsc, names, True)
    cache = work / "cache"
    if cache.exists():
        shutil.rmtree(cache)
    sep = "\\" if IS_WIN else "/"

    base_env = dict(os.environ)
    for k in list(base_env):
        if k.startswith("RIPR_") or k in ("RAYON_NUM_THREADS", "LC_ALL", "LANG", "TZ"):
            base_env.pop(k)
    base_env.update({"RIPR_GENERATED_AT": PIN, "NO_COLOR": "1"})
    if ns.toolchain:
        base_env["RUSTUP_TOOLCHAIN"] = ns.toolchain

    def rel(n, what):
        return f"fixtures/{n}/{what}"

    variants = {}
    variants["base"] = dict(cwd=ws, formats=ALL_FORMATS, env={"RAYON_NUM_THREADS": "1"},
                            cache="base", paths=lambda n: (rel(n, "input"), rel(n, "diff.patch")))
    variants["warm4"] = dict(cwd=ws, formats=["json", "human", "sarif"], env={"RAYON_NUM_THREADS": "4"},
                             cache="base", paths=variants["base"]["paths"])
    variants["locale"] = dict(cwd=ws, formats=["json", "human", "sarif"],
                              env={"LC_ALL": "tr_TR.UTF-8", "LANG": "tr_TR.UTF-8", "TZ": "Pacific/Chatham"},
                              cache="locale", paths=variants["base"]["paths"])
    variants["dotsep"] = dict(cwd=ws, formats=["json", "human", "sarif", "github"], env={}, cache="dotsep",
                              paths=lambda n: (f".{sep}fixtures{sep}{n}{sep}input{sep}",
                                               f".{sep}fixtures{sep}{n}{sep}diff.patch"))
    absws = str(ws).replace("\\", "/") if IS_WIN else str(ws)
    variants["abs"] = dict(cwd=ws, formats=["json", "human", "sarif", "github"], env={}, cache="abs",
                           paths=lambda n: (f"{absws}/fixtures/{n}/input", f"{absws}/fixtures/{n}/diff.patch"))
    variants["crlf"] = dict(cwd=wsc, formats=["json", "human", "agent", "sarif"], env={}, cache="crlf",
                            paths=variants["base"]["paths"])

    order = ["base", "warm4", "locale", "dotsep", "abs", "crlf"]
    if ns.variants:
        order = [v for v in order if v in ns.variants.split(",")]
    manifest = []

    def one(variant, n, fmt, args, cwd, env, outfile):
        t = time.monotonic()
        try:
            p = subprocess.run([binp, *args], cwd=cwd, env=env, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, timeout=600)
            code, so, se = p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired as e:
            code, so, se = "timeout", e.stdout or b"", e.stderr or b""
        outfile.parent.mkdir(parents=True, exist_ok=True)
        outfile.write_bytes(so)
        outfile.with_suffix(".err").write_bytes(se)
        argv = dict(zip(args[::1], args[1:]))
        return dict(variant=variant, fixture=n, format=fmt, exit=code,
                    root=argv.get("--root"), diff=argv.get("--diff"),
                    ms=int((time.monotonic() - t) * 1000), bytes=len(so))

    workers = os.cpu_count() or 2
    for v in order:
        spec = variants[v]
        t0 = time.monotonic()
        jobs = []
        with cf.ThreadPoolExecutor(max_workers=workers) as ex:
            for n in names:
                env = dict(base_env, **spec["env"])
                env["RIPR_CACHE_DIR"] = str(cache / spec["cache"] / n)
                root, diff = spec["paths"](n)
                for fmt in spec["formats"]:
                    jobs.append(ex.submit(one, v, n, fmt, check_args(fmt, root, diff), spec["cwd"], env,
                                          out / v / n / f"{fmt}.out"))
            for j in jobs:
                manifest.append(j.result())
        print(f"variant {v}: {len(jobs)} runs in {time.monotonic() - t0:.0f}s", flush=True)

    # Drill-in commands (explain/context) on each fixture's first finding.
    if not ns.variants or "drill" in ns.variants.split(","):
        t0 = time.monotonic()
        with cf.ThreadPoolExecutor(max_workers=workers) as ex:
            jobs = []
            for n in names:
                fid = first_finding(out / "base" / n / "json.out")
                if not fid:
                    continue
                env = dict(base_env, RAYON_NUM_THREADS="1", RIPR_CACHE_DIR=str(cache / "base" / n))
                common = ["--root", rel(n, "input"), "--diff", rel(n, "diff.patch"), "--mode", "fast"]
                for fmt, args in (("explain", ["explain", *common, fid]),
                                  ("explain-agent", ["explain", *common, "--format", "agent", fid]),
                                  ("context", ["context", *common, "--at", fid])):
                    jobs.append(ex.submit(one, "drill", n, fmt, args, ws, env, out / "drill" / n / f"{fmt}.out"))
            for j in jobs:
                manifest.append(j.result())
        print(f"variant drill: {len(jobs)} runs in {time.monotonic() - t0:.0f}s", flush=True)

    # Repo-scoped formats and receipts on a sample.
    sample = names[:: max(1, len(names) // ns.sample)] if ns.sample else []
    if not ns.variants or "repo" in ns.variants.split(","):
        t0 = time.monotonic()
        with cf.ThreadPoolExecutor(max_workers=workers) as ex:
            jobs = []
            for n in sample:
                env = dict(base_env, RIPR_CACHE_DIR=str(cache / "repo" / n))
                for fmt in REPO_FORMATS:
                    args = ["check", "--root", rel(n, "input"), "--format", fmt]
                    jobs.append(ex.submit(one, "repo", n, fmt, args, ws, env, out / "repo" / n / f"{fmt}.out"))
            for j in jobs:
                manifest.append(j.result())
        print(f"variant repo: {len(jobs)} runs in {time.monotonic() - t0:.0f}s", flush=True)
    if not ns.variants or "receipt" in ns.variants.split(","):
        rcount = 0
        for n in sample:
            data = (out / "base" / n / "json.out")
            if not data.exists():
                continue
            try:
                doc = json.loads(data.read_bytes())
            except ValueError:
                continue
            gid = find_gap(doc)
            if not gid:
                continue
            env = dict(base_env, RIPR_CACHE_DIR=str(cache / "receipt" / n))
            rdir = work / "receipts" / n
            if rdir.exists():
                shutil.rmtree(rdir)
            rdir.mkdir(parents=True)
            (rdir / "README.md").write_bytes(b"receipt sweep\n")
            git(rdir, "init", "--quiet", "--initial-branch=main")
            git(rdir, "config", "core.autocrlf", "false")
            git(rdir, "add", "--all")
            git(rdir, "commit", "--quiet", "--no-verify", "--message", "receipt")
            args = ["receipt", "write", "--gap", gid, "--verify-command", "cargo test",
                    "--status", "passed", "--json"]
            manifest.append(one("receipt", n, "write-default", args, rdir, env,
                                out / "receipt" / n / "write-default.out"))
            listing = sorted(str(p.relative_to(rdir)).replace("\\", "/") + "\t" +
                             hashlib.sha256(p.read_bytes()).hexdigest()
                             for p in rdir.rglob("*") if p.is_file() and ".git" not in p.relative_to(rdir).parts)
            (out / "receipt" / n / "written-files.out").write_text("\n".join(listing) + "\n", encoding="utf-8")
            manifest.append(one("receipt", n, "write-out", args + ["--out", "r.json"], rdir, env,
                                out / "receipt" / n / "write-out.out"))
            rfile = rdir / "r.json"
            (out / "receipt" / n / "r.json.out").write_bytes(rfile.read_bytes() if rfile.exists() else b"")
            manifest.append(one("receipt", n, "check", ["receipt", "check", "--path", "r.json", "--json"], rdir,
                                env, out / "receipt" / n / "check.out"))
            rcount += 1
        print(f"receipts: {rcount} fixtures", flush=True)

    ver = subprocess.run([binp, "--version"], stdout=subprocess.PIPE).stdout.decode(errors="replace").strip()
    meta = dict(os=platform.system(), machine=platform.machine(), python=sys.version.split()[0],
                version=ver, fixtures=len(names),
                masks={"<WS>": spellings(ws) + spellings(wsc), "<WORK>": spellings(work),
                       "<BIN>": spellings(binp)},
                ws=str(ws), wscrlf=str(wsc))
    (out / "meta.json").write_text(json.dumps(meta, indent=1), encoding="utf-8")
    with open(out / "manifest.jsonl", "w", encoding="utf-8") as f:
        for m in manifest:
            f.write(json.dumps(m) + "\n")


def first_finding(path):
    try:
        doc = json.loads(path.read_bytes())
    except (OSError, ValueError):
        return None
    for f in doc.get("findings") or []:
        if isinstance(f, dict) and isinstance(f.get("id"), str):
            return f["id"]
    return None


def find_gap(doc):
    stack = [doc]
    while stack:
        x = stack.pop()
        if isinstance(x, dict):
            cg = x.get("canonical_gap")
            if isinstance(cg, dict) and isinstance(cg.get("id"), str):
                return cg["id"]
            if isinstance(x.get("canonical_gap_id"), str):
                return x["canonical_gap_id"]
            stack.extend(x.values())
        elif isinstance(x, list):
            stack.extend(x)
    return None


# Documented location-bound values (OUTPUT_SCHEMA: workspace_manifests_hash is
# "bound to the checkout path"; the envelope digest covers repository.root).
BY_DESIGN = [
    (re.compile(r'"content_sha256": ?"sha256:[0-9a-f]{64}"'), '"content_sha256":"<DIGEST>"'),
    (re.compile(r'"workspace_manifests_hash": ?"[0-9a-f]+"'), '"workspace_manifests_hash":"<LOCATION_BOUND>"'),
]


def mask(data, meta):
    text = data.decode("utf-8", errors="surrogateescape")
    for rx, rep in BY_DESIGN:
        text = rx.sub(rep, text)
    for token, forms in meta["masks"].items():
        for f in sorted(forms, key=len, reverse=True):
            if len(f) > 3:
                text = text.replace(f, token)
    return text


def main_compare(ns):
    outs = [Path(p) for p in ns.outs]
    metas = [json.loads((o / "meta.json").read_text(encoding="utf-8")) for o in outs]
    labels = [m["os"] for m in metas]
    mans = []
    for o in outs:
        d = {}
        for line in (o / "manifest.jsonl").read_text(encoding="utf-8").splitlines():
            m = json.loads(line)
            d[(m["variant"], m["fixture"], m["format"])] = m
        mans.append(d)
    rep = Path(ns.report)
    rep.mkdir(parents=True, exist_ok=True)
    keys = sorted(set().union(*[set(m) for m in mans]))
    cross = {}
    intra = {}
    exitdiff = []
    missing = []
    samples = []

    def outfile(o, k):
        v, n, f = k
        return o / v / n / f"{f}.out"

    for k in keys:
        present = [k in m for m in mans]
        if not all(present):
            missing.append((k, present))
            continue
        exits = [m[k]["exit"] for m in mans]
        if len(set(map(str, exits))) > 1:
            exitdiff.append((k, exits))
        texts = [mask(outfile(o, k).read_bytes(), meta) for o, meta in zip(outs, metas)]
        if len(set(texts)) > 1:
            cross.setdefault((k[0], k[2]), []).append(k[1])
            if len(samples) < ns.max_samples:
                samples.append((k, texts))
    # Intra-OS: each variant against base for the same fixture/format.
    for o, meta, man, label in zip(outs, metas, mans, labels):
        for k in man:
            v, n, f = k
            if v in ("base", "repo", "receipt", "drill"):
                continue
            b = ("base", n, f)
            if b not in man:
                continue
            a = mask(outfile(o, k).read_bytes(), meta)
            for arg in ("root", "diff"):
                frm, to = man[k].get(arg), man[b].get(arg)
                if frm and to and frm != to:
                    for f2, t2 in ((frm.replace("\\", "\\\\"), to), (frm, to)):
                        f2 = mask(f2.encode(), meta)
                        a = re.sub(r"(?<!--root )(?<!--diff )" + re.escape(f2), lambda _m: t2, a)
            c = mask(outfile(o, b).read_bytes(), meta)
            if a != c:
                intra.setdefault((label, v, f), []).append(n)
                if len(samples) < ns.max_samples * 2:
                    samples.append(((f"{label}:{v}-vs-base", n, f), [c, a]))

    lines = ["# Cross-platform determinism sweep", ""]
    for m in metas:
        lines.append(f"- {m['os']} {m['machine']}: `{m['version']}`, {m['fixtures']} fixtures")
    total = len(keys)
    ndiff = sum(len(v) for v in cross.values())
    lines += ["", f"Compared {total} (variant, fixture, format) outputs; {ndiff} differ across OS after masking "
              f"the workspace directory; {len(exitdiff)} differ in exit code; {len(missing)} missing on some OS.", ""]
    lines += ["## Cross-OS differences by variant and format", "", "| variant | format | fixtures | examples |",
              "| --- | --- | ---: | --- |"]
    for (v, f), ns_ in sorted(cross.items()):
        lines.append(f"| {v} | {f} | {len(ns_)} | {', '.join(ns_[:6])} |")
    lines += ["", "## Same-OS variant vs base", "", "| os | variant | format | fixtures | examples |",
              "| --- | --- | --- | ---: | --- |"]
    for (l, v, f), ns_ in sorted(intra.items()):
        lines.append(f"| {l} | {v} | {f} | {len(ns_)} | {', '.join(ns_[:6])} |")
    lines += ["", "## Exit code differences", ""]
    for k, e in exitdiff[:200]:
        lines.append(f"- {k}: {dict(zip(labels, e))}")
    lines += ["", "## Missing", ""]
    for k, p in missing[:100]:
        lines.append(f"- {k}: {dict(zip(labels, p))}")
    (rep / "report.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    with open(rep / "samples.diff", "w", encoding="utf-8", errors="surrogateescape") as fh:
        for k, texts in samples:
            names = labels if len(texts) == len(labels) else ["base", "variant"]
            for i in range(1, len(texts)):
                if texts[i] != texts[0]:
                    fh.write(f"===== {k} {names[0]} vs {names[i]}\n")
                    fh.writelines(list(difflib.unified_diff(texts[0].splitlines(True), texts[i].splitlines(True),
                                                            names[0], names[i], n=1))[:80])
    full = {"cross": {f"{v}|{f}": n for (v, f), n in cross.items()},
            "intra": {f"{l}|{v}|{f}": n for (l, v, f), n in intra.items()},
            "exit": [[list(k), e] for k, e in exitdiff]}
    (rep / "full.json").write_text(json.dumps(full, indent=1), encoding="utf-8")
    print("\n".join(lines[:80]))


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("--repo", required=True)
    r.add_argument("--bin", required=True)
    r.add_argument("--work", required=True)
    r.add_argument("--out", required=True)
    r.add_argument("--limit", type=int, default=0)
    r.add_argument("--sample", type=int, default=60)
    r.add_argument("--variants", default="")
    r.add_argument("--toolchain", default="")
    c = sub.add_parser("compare")
    c.add_argument("--report", required=True)
    c.add_argument("--max-samples", type=int, default=60)
    c.add_argument("outs", nargs="+")
    ns = ap.parse_args()
    main_run(ns) if ns.cmd == "run" else main_compare(ns)
