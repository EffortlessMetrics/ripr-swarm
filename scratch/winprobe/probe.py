#!/usr/bin/env python3
"""Windows real-repo probe for ripr (scratch; never merged).

Clones real Rust/Python/TS repos under a directory whose name holds spaces
and parentheses, applies one seeded edit each, and runs ripr through many
spellings of the same root. Everything is written under --out for download.
"""
import argparse, json, os, re, shutil, subprocess, sys, time

WIN = os.name == "nt"

REPOS = [
    # name, url, sha, file, old, new, lang
    ("semver", "https://github.com/dtolnay/semver", "280ebcb6edac3aa4cdc545dbff8a26c5ac4861fe",
     "src/eval.rs", "if ver.major != cmp.major {", "if ver.major == cmp.major {", "rust"),
    ("ms", "https://github.com/vercel/ms", "4ff48cec099f0514c3e9bbca18706c9c21122bfb",
     "src/index.ts", "if (msAbs >= y) {", "if (msAbs > y) {", "ts"),
    ("itsdangerous", "https://github.com/pallets/itsdangerous", "672971d66a2ef9f85151e53283113f33d642dabd",
     "src/itsdangerous/timed.py", "if age > max_age:", "if age >= max_age:", "py"),
    ("humanize", "https://github.com/python-humanize/humanize", "8faaddc54607624e0acf3bce59f85b400969db24",
     "src/humanize/filesize.py", "if abs_bytes < base:", "if abs_bytes <= base:", "py"),
]

LOG = []


def note(*a):
    s = " ".join(str(x) for x in a)
    LOG.append(s)
    print(s, flush=True)


def run(argv, cwd=None, timeout=300, env=None, stdin=None, shell=False):
    t = time.time()
    try:
        p = subprocess.run(argv, cwd=cwd, capture_output=True, timeout=timeout, env=env,
                           input=stdin, shell=shell)
        return p.returncode, p.stdout, p.stderr, time.time() - t
    except subprocess.TimeoutExpired as e:
        return "TIMEOUT", e.stdout or b"", e.stderr or b"", time.time() - t
    except OSError as e:
        return "OSERROR", b"", str(e).encode(), time.time() - t


def git(args, cwd):
    rc, o, e, _ = run(["git"] + args, cwd=cwd)
    if rc != 0:
        note("git", args, "failed", rc, e.decode("utf-8", "replace")[-300:])
    return o.decode("utf-8", "replace")


def save(out, name, rc, so, se, dt):
    os.makedirs(os.path.dirname(os.path.join(out, name)), exist_ok=True)
    with open(os.path.join(out, name + ".stdout"), "wb") as f:
        f.write(so)
    with open(os.path.join(out, name + ".stderr"), "wb") as f:
        f.write(se)
    with open(os.path.join(out, name + ".meta"), "w") as f:
        f.write("rc=%s seconds=%.2f\n" % (rc, dt))


def spellings(text, root):
    """Mask every spelling of root in text."""
    forms = set()
    r = os.path.abspath(root)
    reals = {r, os.path.realpath(r)}
    for x in list(reals):
        forms.add(x)
        forms.add(x.replace("\\", "/"))
        forms.add(x.replace("\\", "\\\\"))
        if x.startswith("\\\\?\\"):
            forms.add(x[4:])
    for f in sorted(forms, key=len, reverse=True):
        text = re.sub(re.escape(f), "<ROOT>", text, flags=re.I)
    return text


def projection(js):
    """A path-light view of the findings for comparing variants."""
    rows = []

    def walk(o):
        if isinstance(o, dict):
            if "classification" in o or "exposure" in o:
                rows.append(json.dumps({k: o.get(k) for k in
                                        ("id", "file", "path", "line", "classification", "exposure",
                                         "canonical_gap_id", "kind") if k in o}, sort_keys=True))
            for v in o.values():
                walk(v)
        elif isinstance(o, list):
            for v in o:
                walk(v)
    walk(js)
    return sorted(rows)


def root_variants(repo, work, name):
    """(label, cwd, root-arg-or-None)."""
    repo = os.path.abspath(repo)
    foreign = work
    v = [
        ("cwd-root", repo, None),
        ("abs", foreign, repo),
        ("cwd-subdir", os.path.join(repo, "src"), None),
        ("relative", os.path.dirname(repo), os.path.join(".", name)),
        ("dot", repo, "."),
        ("trailing-sep", foreign, repo + os.sep),
    ]
    if not WIN:
        return v
    drive, rest = os.path.splitdrive(repo)
    v += [
        ("fwd-slash", foreign, repo.replace("\\", "/")),
        ("lower-drive", foreign, drive.lower() + rest),
        ("upper-all", foreign, repo.upper()),
        ("lower-all", foreign, repo.lower()),
        ("verbatim", foreign, "\\\\?\\" + repo),
        ("unc-admin-share", foreign, "\\\\localhost\\" + drive[0] + "$" + rest),
        ("mixed-sep", foreign, drive + rest.replace("\\", "/", 1)),
        ("drive-relative", repo, drive),  # "D:" means cwd on D:
        ("dotdot", foreign, os.path.join(repo, "src", "..")),
    ]
    # junction, dir symlink, subst
    j = os.path.join(work, "jn-" + name)
    s = os.path.join(work, "sl-" + name)
    for kind, path in (("/J", j), ("/D", s)):
        if not os.path.exists(path):
            rc, o, e, _ = run(["cmd", "/c", "mklink", kind, path, repo])
            note("mklink", kind, name, rc, (o + e).decode("utf-8", "replace").strip())
    if os.path.isdir(j):
        v.append(("junction", foreign, j))
        v.append(("junction-cwd", j, None))
    if os.path.isdir(s):
        v.append(("dir-symlink", foreign, s))
        v.append(("dir-symlink-cwd", s, None))
    letter = {"semver": "S", "ms": "T", "itsdangerous": "U", "humanize": "V"}.get(name)
    if letter:
        rc, o, e, _ = run(["subst", letter + ":", repo])
        note("subst", letter, rc, (o + e).decode("utf-8", "replace").strip())
        if os.path.isdir(letter + ":\\"):
            v.append(("subst-root", foreign, letter + ":\\"))
            v.append(("subst-cwd", letter + ":\\", None))
    # 8.3 short name of the spaced parent
    try:
        import ctypes
        buf = ctypes.create_unicode_buffer(1024)
        n = ctypes.windll.kernel32.GetShortPathNameW(repo, buf, 1024)
        if n and buf.value.lower() != repo.lower():
            v.append(("short-8.3", foreign, buf.value))
        else:
            note("8.3 short names not available for", repo)
    except Exception as ex:  # noqa
        note("short name probe failed", ex)
    return v


def paste_printed(ripr, repo, work, out, name, summary):
    """Run every `ripr ...` command the human output prints, in each shell, from a foreign cwd."""
    cmds = []
    for fmt in ("human", "human-full"):
        rc, so, se, dt = run([ripr, "check", "--base", "HEAD", "--format", fmt], cwd=repo)
        for line in so.decode("utf-8", "replace").splitlines():
            t = line.strip()
            if t.startswith("ripr ") and not t.startswith("ripr static") and t not in cmds:
                cmds.append(t)
    env = dict(os.environ)
    env["PATH"] = os.path.dirname(ripr) + os.pathsep + env.get("PATH", "")
    if WIN:
        shells = {"pwsh": ["pwsh", "-NoProfile", "-Command"],
                  "powershell51": ["powershell", "-NoProfile", "-Command"],
                  "cmd": None,
                  "gitbash": [r"C:\Program Files\Git\bin\bash.exe", "-c"]}
    else:
        shells = {"bash": ["bash", "-c"]}
    for i, c in enumerate(cmds[:12]):
        for sh, pre in shells.items():
            rc, so, se, dt = run(pre + [c] if pre else 'cmd /d /s /c "%s"' % c, cwd=work, env=env, timeout=180)
            save(out, "%s/paste-%02d-%s" % (name, i, sh), rc, so, se, dt)
            row = {"repo": name, "paste": c[:160], "shell": sh, "rc": rc, "s": round(dt, 1),
                   "stdout_bytes": len(so), "stderr_tail": se.decode("utf-8", "replace")[-300:]}
            if rc != 0:
                row["json_error"] = "nonzero paste"
            summary.append(row)
            note(json.dumps(row))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--autocrlf", default="true")
    ap.add_argument("--only", default="")
    ap.add_argument("--seed-only", action="store_true")
    a = ap.parse_args()
    ripr = os.path.abspath(a.bin)
    out = os.path.abspath(a.out)
    work = os.path.join(os.path.abspath(a.work), "My Projects (ripr) é")
    os.makedirs(work, exist_ok=True)
    os.makedirs(out, exist_ok=True)
    rc, o, e, _ = run([ripr, "--version"])
    note("ripr --version:", rc, o.decode().strip())
    summary = []
    for name, url, sha, rel, old, new, lang in REPOS:
        if a.only and name not in a.only.split(","):
            continue
        repo = os.path.join(work, name)
        if not os.path.isdir(repo):
            os.makedirs(repo)
            git(["init", "-q"], repo)
            git(["config", "core.autocrlf", a.autocrlf], repo)
            git(["remote", "add", "origin", url], repo)
            rc, o, e, _ = run(["git", "fetch", "-q", "--depth", "1", "origin", sha], cwd=repo, timeout=600)
            git(["checkout", "-q", "FETCH_HEAD"], repo)
        path = os.path.join(repo, *rel.split("/"))
        raw = open(path, "rb").read()
        crlf = raw.count(b"\r\n")
        note("== %s: %s has %d CRLF of %d LF" % (name, rel, crlf, raw.count(b"\n")))
        if old.encode() not in raw and new.encode() not in raw:
            note("SEED MISSING in", name)
            continue
        if old.encode() in raw:
            open(path, "wb").write(raw.replace(old.encode(), new.encode(), 1))
        note(git(["status", "--short"], repo).strip())
        if a.seed_only:
            continue

        base_proj = None
        base_text = None
        run([ripr, "check", "--base", "HEAD"], cwd=repo)  # warm-up: first-run legend prints once
        for label, cwd, root in root_variants(repo, work, name):
            for fmt in ("json", "human"):
                argv = [ripr, "check", "--base", "HEAD"]
                if root is not None:
                    argv += ["--root", root]
                argv += ["--format", fmt]
                rc, so, se, dt = run(argv, cwd=cwd)
                save(out, "%s/root-%s.%s" % (name, label, fmt), rc, so, se, dt)
                row = {"repo": name, "variant": label, "fmt": fmt, "rc": rc, "s": round(dt, 1)}
                if fmt == "json":
                    try:
                        js = json.loads(so.decode("utf-8"))
                        proj = projection(js)
                        row["findings"] = len(proj)
                        if base_proj is None:
                            base_proj = proj
                        row["same_as_base"] = proj == base_proj
                    except Exception as ex:
                        row["json_error"] = str(ex)[:120]
                        row["stderr"] = se.decode("utf-8", "replace")[-400:]
                else:
                    text = spellings(so.decode("utf-8", "replace"), os.path.join(cwd, root) if root else repo)
                    text = spellings(text, repo)
                    if base_text is None:
                        base_text = text
                    row["same_as_base"] = text == base_text
                    if not row["same_as_base"]:
                        import difflib
                        d = list(difflib.unified_diff(base_text.splitlines(), text.splitlines(), "base", label, lineterm="", n=0))
                        with open(os.path.join(out, name, "root-%s.human.diff" % label), "w", encoding="utf-8") as f:
                            f.write("\n".join(d))
                        row["diff_lines"] = len(d)
                summary.append(row)
                note(json.dumps(row))

        # other formats and commands from the repo root
        for label, argv in [
            ("sarif", ["check", "--base", "HEAD", "--format", "sarif"]),
            ("github", ["check", "--base", "HEAD", "--format", "github"]),
            ("human-full", ["check", "--base", "HEAD", "--format", "human-full"]),
            ("agent", ["check", "--base", "HEAD", "--format", "agent"]),
            ("doctor", ["doctor"]),
            ("first-pr", ["first-pr", "--base", "HEAD"]),
            ("pilot", ["pilot", "--root", "."]),
            ("init-dry", ["init", "--help"]),
        ]:
            rc, so, se, dt = run([ripr] + argv, cwd=repo)
            save(out, "%s/cmd-%s" % (name, label), rc, so, se, dt)
            note(json.dumps({"repo": name, "cmd": label, "rc": rc, "s": round(dt, 1),
                             "stderr_tail": se.decode("utf-8", "replace")[-200:]}))

        # diff files the way Windows shells write them
        diff_dir = os.path.join(work, "diffs " + name)
        os.makedirs(diff_dir, exist_ok=True)
        d_bytes = run(["git", "diff"], cwd=repo)[1]
        variants = {"lf.diff": d_bytes.replace(b"\r\n", b"\n"),
                    "crlf.diff": d_bytes.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"),
                    "utf8bom.diff": b"\xef\xbb\xbf" + d_bytes,
                    "utf16le-bom-crlf.diff": b"\xff\xfe" + d_bytes.decode("utf-8", "replace").replace("\r\n", "\n").replace("\n", "\r\n").encode("utf-16-le")}
        for fn, data in variants.items():
            p = os.path.join(diff_dir, fn)
            open(p, "wb").write(data)
            rc, so, se, dt = run([ripr, "check", "--base", "HEAD", "--diff", p, "--format", "json"], cwd=repo)
            save(out, "%s/diff-%s" % (name, fn), rc, so, se, dt)
            row = {"repo": name, "diff": fn, "rc": rc}
            try:
                proj = projection(json.loads(so.decode("utf-8")))
                row["findings"] = len(proj)
                row["same_as_base"] = proj == base_proj
            except Exception as ex:
                row["json_error"] = str(ex)[:100]
            row["stderr_tail"] = se.decode("utf-8", "replace")[-300:]
            summary.append(row)
            note(json.dumps(row))
        if WIN:
            # real shells writing the diff and piping it
            shells = {
                "pwsh": ["pwsh", "-NoProfile", "-Command"],
                "powershell51": ["powershell", "-NoProfile", "-Command"],
                "cmd": None,
            }
            for sh, pre in shells.items():
                p = os.path.join(diff_dir, "shell-%s.diff" % sh)
                if sh == "cmd":
                    c1 = 'git diff > "%s"' % p
                    c2 = 'git diff | "%s" check --base HEAD --diff - --format json' % ripr
                else:
                    c1 = "git diff > '%s'" % p
                    c2 = "git diff | & '%s' check --diff - --format json" % ripr
                rc, so, se, dt = run(pre + [c1] if pre else 'cmd /d /s /c "%s"' % c1, cwd=repo)
                head = open(p, "rb").read(8) if os.path.exists(p) else b""
                rc, so, se, dt = run([ripr, "check", "--base", "HEAD", "--diff", p, "--format", "json"], cwd=repo)
                save(out, "%s/shelldiff-%s" % (name, sh), rc, so, se, dt)
                row = {"repo": name, "shell_redirect_diff": sh, "rc": rc, "file_head": head.hex()}
                try:
                    proj = projection(json.loads(so.decode("utf-8")))
                    row["findings"] = len(proj)
                    row["same_as_base"] = proj == base_proj
                except Exception as ex:
                    row["json_error"] = str(ex)[:100]
                row["stderr_tail"] = se.decode("utf-8", "replace")[-300:]
                note(json.dumps(row))
                summary.append(row)
                rc, so, se, dt = run(pre + [c2] if pre else 'cmd /d /s /c "%s"' % c2, cwd=repo)
                save(out, "%s/shellpipe-%s" % (name, sh), rc, so, se, dt)
                row = {"repo": name, "shell_pipe_diff": sh, "rc": rc}
                try:
                    proj = projection(json.loads(so.decode("utf-8", "replace").lstrip("﻿")))
                    row["findings"] = len(proj)
                    row["same_as_base"] = proj == base_proj
                except Exception as ex:
                    row["json_error"] = str(ex)[:100]
                row["stderr_tail"] = se.decode("utf-8", "replace")[-300:]
                note(json.dumps(row))
                summary.append(row)
                # human output redirected to a file by the shell
                p2 = os.path.join(diff_dir, "human-%s.txt" % sh)
                if sh == "cmd":
                    c3 = '"%s" check --base HEAD > "%s" 2>&1' % (ripr, p2)
                else:
                    c3 = "& '%s' check --base HEAD > '%s' 2>&1" % (ripr, p2)
                rc, so, se, dt = run(pre + [c3] if pre else 'cmd /d /s /c "%s"' % c3, cwd=repo)
                if os.path.exists(p2):
                    shutil.copy(p2, os.path.join(out, name, "redirect-human-%s.txt" % sh))
                    note(json.dumps({"repo": name, "redirect_human": sh, "rc": rc,
                                     "head": open(p2, "rb").read(16).hex()}))

        paste_printed(ripr, repo, work, out, name, summary)

    with open(os.path.join(out, "summary.json"), "w") as f:
        json.dump(summary, f, indent=1)
    with open(os.path.join(out, "log.txt"), "w", encoding="utf-8") as f:
        f.write("\n".join(LOG))
    bad = [r for r in summary if r.get("same_as_base") is False or "json_error" in r or r.get("rc") in ("TIMEOUT", "OSERROR")]
    note("=== %d rows, %d suspicious" % (len(summary), len(bad)))
    for r in bad:
        note("SUSPICIOUS", json.dumps(r))


if __name__ == "__main__":
    sys.exit(main())
