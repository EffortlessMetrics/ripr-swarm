#!/usr/bin/env python3
"""Real-repo cross-platform run (scratch, never merged; #17840).

python real.py --bin RIPR --work DIR --out OUT

Clones four pinned real repositories twice (core.autocrlf false and true),
applies one seeded edit each, and runs the commands a user would type from the
repository root and from a foreign directory. Output layout and manifest match
sweep.py so `sweep.py compare` reads it.
"""
import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sweep  # noqa: E402

REPOS = [
    ("semver", "https://github.com/dtolnay/semver", "280ebcb6edac3aa4cdc545dbff8a26c5ac4861fe",
     "src/eval.rs", b"if ver.major != cmp.major {", b"if ver.major == cmp.major {"),
    ("ms", "https://github.com/vercel/ms", "4ff48cec099f0514c3e9bbca18706c9c21122bfb",
     "src/index.ts", b"if (msAbs >= y) {", b"if (msAbs > y) {"),
    ("itsdangerous", "https://github.com/pallets/itsdangerous", "672971d66a2ef9f85151e53283113f33d642dabd",
     "src/itsdangerous/timed.py", b"if age > max_age:", b"if age >= max_age:"),
    ("humanize", "https://github.com/python-humanize/humanize", "8faaddc54607624e0acf3bce59f85b400969db24",
     "src/humanize/filesize.py", b"if abs_bytes < base:", b"if abs_bytes <= base:"),
]
HELP = ["", "check", "repair", "continue", "explain", "context", "doctor", "first-pr", "init", "diff",
        "cache", "receipt", "agent", "mcp", "lsp"]


def sh(args, cwd, check=True):
    env = dict(os.environ, **sweep.GIT_ENV)
    return subprocess.run(args, cwd=cwd, env=env, check=check, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)


def clone(dest, url, sha, crlf):
    dest.parent.mkdir(parents=True, exist_ok=True)
    sh(["git", "-c", "core.autocrlf=" + ("true" if crlf else "false"), "-c", "core.longpaths=true",
        "clone", "--quiet", "--no-checkout", url, str(dest)], dest.parent)
    sh(["git", "config", "core.autocrlf", "true" if crlf else "false"], dest)
    sh(["git", "config", "core.longpaths", "true"], dest)
    # The pinned commit is the default branch a user's feature branch started from.
    sh(["git", "update-ref", "refs/remotes/origin/main", sha], dest)
    sh(["git", "update-ref", "refs/remotes/origin/master", sha], dest)
    sh(["git", "checkout", "--quiet", "-B", "feature", sha], dest)


def listing(root):
    rows = []
    for p in sorted(root.rglob("*")):
        if p.is_file() and ".git" not in p.relative_to(root).parts:
            data = p.read_bytes()
            rows.append("%s\t%s\tcrlf=%d" % (str(p.relative_to(root)).replace("\\", "/"),
                                              hashlib.sha256(data.replace(b"\r\n", b"\n")).hexdigest()[:16],
                                              data.count(b"\r\n")))
    return "\n".join(rows) + "\n"


def first_id(path):
    try:
        doc = json.loads(path.read_bytes().split(b"\n=====STDERR=====\n")[0])
    except (OSError, ValueError):
        return None
    for f in doc.get("findings") or []:
        if isinstance(f, dict) and isinstance(f.get("id"), str):
            return f["id"]
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", required=True)
    ns = ap.parse_args()
    binp = str(Path(ns.bin).resolve())
    work = Path(ns.work).resolve()
    out = Path(ns.out).resolve()
    if work.exists():
        shutil.rmtree(work, ignore_errors=True)
    out.mkdir(parents=True, exist_ok=True)
    foreign = work / "elsewhere"
    foreign.mkdir(parents=True)
    base_env = dict(os.environ)
    for k in list(base_env):
        if k.startswith("RIPR_") or k in ("RAYON_NUM_THREADS", "LC_ALL", "LANG", "TZ"):
            base_env.pop(k)
    base_env.update({"RIPR_GENERATED_AT": sweep.PIN, "NO_COLOR": "1", "RAYON_NUM_THREADS": "2"})
    manifest = []
    roots = []

    def one(variant, n, fmt, args, cwd, cache):
        env = dict(base_env, RIPR_CACHE_DIR=str(work / "cache" / cache))
        outfile = out / variant / n / f"{fmt}.out"
        t = time.monotonic()
        try:
            p = subprocess.run([binp, *args], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=900)
            code, so, se = p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired as e:
            code, so, se = "timeout", e.stdout or b"", e.stderr or b""
        outfile.parent.mkdir(parents=True, exist_ok=True)
        # stderr is user-facing too: keep both streams in the compared file.
        outfile.write_bytes(so + b"\n=====STDERR=====\n" + se)
        m = dict(variant=variant, fixture=n, format=fmt, exit=code,
                 ms=int((time.monotonic() - t) * 1000), bytes=len(so))
        manifest.append(m)
        return m

    for i, name in enumerate(HELP):
        args = ["--help"] if not name else [name, "--help"]
        one("help", "cli", name or "top", args, foreign, "help")
    one("help", "cli", "version", ["--version"], foreign, "help")

    for name, url, sha, file, old, new in REPOS:
        for crlf in (False, True):
            v = "real-crlf" if crlf else "real-lf"
            # A parent with a space and parentheses, as a Windows user's profile often has.
            repo = work / ("My Projects (%s)" % v) / name
            try:
                clone(repo, url, sha, crlf)
            except subprocess.CalledProcessError as e:
                print("clone failed", name, e.stdout[-400:], flush=True)
                continue
            target = repo / file
            data = target.read_bytes()
            if old not in data:
                print("seed text missing", name, flush=True)
                continue
            target.write_bytes(data.replace(old, new, 1))
            roots.append(repo)
            t0 = time.monotonic()
            for fmt, args in (
                ("human", ["check"]),
                ("human-legend", ["check", "--legend"]),
                ("human-full", ["check", "--format", "human-full"]),
                ("json", ["check", "--format", "json"]),
                ("agent", ["check", "--format", "agent"]),
                ("sarif", ["check", "--format", "sarif"]),
                ("github", ["check", "--format", "github"]),
                ("repair", ["repair"]),
                ("first-pr", ["first-pr"]),
                ("doctor", ["doctor"]),
            ):
                one(v, name, fmt, args, repo, f"{v}-{name}")
            fid = first_id(out / v / name / "json.out")
            if fid:
                one(v, name, "explain", ["explain", fid], repo, f"{v}-{name}")
                one(v, name, "context", ["context", "--at", fid], repo, f"{v}-{name}")
            # The same from another directory, root spelled the native way.
            for fmt, args in (
                ("foreign-human", ["check", "--root", str(repo)]),
                ("foreign-json", ["check", "--root", str(repo), "--format", "json"]),
                ("foreign-repair", ["repair", "--root", str(repo)]),
            ):
                one(v, name, fmt, args, foreign, f"{v}-{name}-foreign")
            # A piped diff file.
            diff = sh(["git", "diff"], repo).stdout
            (work / f"{v}-{name}.diff").write_bytes(diff)
            one(v, name, "diff-file-human", ["check", "--diff", str(work / f"{v}-{name}.diff")], repo,
                f"{v}-{name}-diff")
            # init writes files: keep their names, content hash and line endings.
            if not crlf:
                scratch = work / "init" / name
                shutil.copytree(repo, scratch, ignore=shutil.ignore_patterns(".git"))
                sh(["git", "init", "--quiet", "--initial-branch=main"], scratch)
                sh(["git", "add", "--all"], scratch)
                sh(["git", "-c", "commit.gpgsign=false", "commit", "--quiet", "--no-verify", "-m", "x"], scratch)
                before = listing(scratch)
                one("init", name, "init", ["init"], scratch, f"init-{name}")
                one("init", name, "init-ci", ["init", "--ci", "github"], scratch, f"init-{name}")
                after = listing(scratch)
                added = [l for l in after.splitlines() if l not in set(before.splitlines())]
                d = out / "init" / name
                d.mkdir(parents=True, exist_ok=True)
                (d / "written-files.out").write_text("\n".join(added) + "\n", encoding="utf-8")
                manifest.append(dict(variant="init", fixture=name, format="written-files", exit=0, bytes=0, ms=0))
                roots.append(scratch)
            print(f"{v} {name}: {time.monotonic() - t0:.0f}s", flush=True)

    ver = subprocess.run([binp, "--version"], stdout=subprocess.PIPE).stdout.decode(errors="replace").strip()
    ws = []
    for r in roots:
        ws += sweep.spellings(r)
    meta = dict(os=platform.system(), machine=platform.machine(), python=sys.version.split()[0], version=ver,
                fixtures=len(REPOS), masks={"<WS>": ws, "<WORK>": sweep.spellings(work),
                                            "<BIN>": sweep.spellings(binp)})
    (out / "meta.json").write_text(json.dumps(meta, indent=1), encoding="utf-8")
    with open(out / "manifest.jsonl", "w", encoding="utf-8") as f:
        for m in manifest:
            f.write(json.dumps(m) + "\n")


if __name__ == "__main__":
    main()
