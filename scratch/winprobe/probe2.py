#!/usr/bin/env python3
"""Windows-only probes, round 2 (scratch; never merged)."""
import argparse, ctypes, json, os, re, shutil, subprocess, sys, time

WIN = os.name == "nt"
GITBASH = r"C:\Program Files\Git\bin\bash.exe"
ROWS = []


def note(**kw):
    ROWS.append(kw)
    print(json.dumps(kw, ensure_ascii=False)[:1500], flush=True)


def run(argv, cwd=None, timeout=600, env=None, stdin=None):
    t = time.time()
    try:
        p = subprocess.run(argv, cwd=cwd, capture_output=True, timeout=timeout, env=env, input=stdin)
        return p.returncode, p.stdout, p.stderr, time.time() - t
    except subprocess.TimeoutExpired as e:
        return "TIMEOUT", e.stdout or b"", e.stderr or b"", time.time() - t
    except OSError as e:
        return "OSERROR", b"", str(e).encode(), time.time() - t


def shell(sh, line, cwd, env):
    """Run one typed line in a real shell, with no extra quoting layer."""
    if sh == "cmd":
        return run('cmd /d /s /c "%s"' % line, cwd=cwd, env=env)
    if sh == "pwsh":
        return run(["pwsh", "-NoProfile", "-Command", line], cwd=cwd, env=env)
    if sh == "powershell51":
        return run(["powershell", "-NoProfile", "-Command", line], cwd=cwd, env=env)
    if sh == "gitbash":
        return run([GITBASH if WIN else "bash", "-c", line], cwd=cwd, env=env)
    raise ValueError(sh)


def dec(b):
    return b.decode("utf-8", "replace")


def save(out, name, rc, so, se):
    p = os.path.join(out, name)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    open(p + ".txt", "wb").write(b"rc=%s\n--- stdout\n" % str(rc).encode() + so + b"\n--- stderr\n" + se)


GENV = {"GIT_AUTHOR_NAME": "p", "GIT_AUTHOR_EMAIL": "p@example.invalid",
        "GIT_COMMITTER_NAME": "p", "GIT_COMMITTER_EMAIL": "p@example.invalid"}


def git(args, cwd):
    e2 = dict(os.environ); e2.update(GENV)
    rc, o, e, _ = run(["git"] + args, cwd=cwd, env=e2)
    if rc != 0:
        print("git", args, rc, dec(e)[-300:], flush=True)
    return dec(o)


def findings(so):
    try:
        d = json.loads(dec(so).lstrip("\ufeff"))
        return [(f.get("classification"), f.get("id")) for f in d.get("findings", [])], d
    except Exception as ex:
        return "NOJSON:%s" % str(ex)[:80], None


def first_test_repo(path, eol):
    os.makedirs(os.path.join(path, "src"))
    os.makedirs(os.path.join(path, "tests"))
    def w(rel, text):
        with open(os.path.join(path, rel), "w", newline=eol, encoding="utf-8") as f:
            f.write(text)
    w("Cargo.toml", '[package]\nname = "ripr-first-test"\nversion = "0.1.0"\nedition = "2024"\n\n[workspace]\n')
    w(".gitignore", "/target/\n")
    lib = ("pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n"
           "    if amount > discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n")
    w("src/lib.rs", lib)
    w("tests/pricing.rs", "use ripr_first_test::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n"
      "    assert_eq!(discounted_total(50, 100), 50);\n}\n\n#[test]\nfn far_above_threshold_discounts() {\n"
      "    assert_eq!(discounted_total(10_000, 100), 9_990);\n}\n")
    git(["init", "-q", "-b", "main"], path)
    git(["config", "core.autocrlf", "true" if eol == "\r\n" else "false"], path)
    git(["add", "-A"], path)
    git(["commit", "-qm", "base"], path)
    w("src/lib.rs", lib.replace("amount > discount", "amount >= discount"))
    git(["commit", "-qam", "change"], path)


def loop(ripr, work, out, env):
    """check -> repair -> new test -> printed test command -> continue, typed into each shell."""
    parent = os.path.join(work, "Dev & Test's 100% (x86) é")
    for sh in ("pwsh", "powershell51", "cmd", "gitbash"):
        repo = os.path.join(parent, sh, "first test")
        first_test_repo(repo, "\r\n")
        foreign = work
        rc, so, se, _ = run([ripr, "check"], cwd=repo, env=env)
        save(out, "loop/%s-1-check" % sh, rc, so, se)
        text = dec(so)
        cmds = [l.strip() for l in text.splitlines() if l.strip().startswith("ripr ")]
        rep = [c for c in cmds if c.startswith("ripr repair")]
        stub = [c for c in cmds if c.startswith("ripr agent stub")]
        expl = [c for c in cmds if c.startswith(("ripr explain", "ripr context"))]
        note(step="loop-check", shell=sh, rc=rc, repair_cmd=rep[:1], stub_cmd=stub[:1], n_cmds=len(cmds))
        for i, c in enumerate(expl + stub):
            rc, so, se, _ = shell(sh, c, foreign, env)
            save(out, "loop/%s-2-paste-%d" % (sh, i), rc, so, se)
            note(step="loop-paste", shell=sh, cmd=c, rc=rc, stdout_bytes=len(so), stderr_tail=dec(se)[-300:])
        if not rep:
            continue
        rc, so, se, _ = shell(sh, rep[0], foreign, env)
        save(out, "loop/%s-3-repair" % sh, rc, so, se)
        text = dec(so) + "\n" + dec(se)
        note(step="loop-repair", shell=sh, rc=rc, stderr_tail=dec(se)[-300:])
        runline = [l.split(":", 1)[1].strip() for l in text.splitlines() if l.startswith("Run the new test:")]
        cont = [l.split(":", 1)[1].strip() for l in text.splitlines() if l.startswith("Next, after the test edit:")]
        with open(os.path.join(repo, "tests", "pricing.rs"), "a", newline="\r\n", encoding="utf-8") as f:
            f.write("\n#[test]\nfn discounted_total_boundary_discriminator() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n")
        if runline:
            rc, so, se, dt = shell(sh, runline[0], repo, env)
            save(out, "loop/%s-4-run-test" % sh, rc, so, se)
            note(step="loop-run-test", shell=sh, cmd=runline[0], rc=rc, s=round(dt, 1), tail=dec(so)[-200:], stderr_tail=dec(se)[-200:])
        else:
            note(step="loop-run-test", shell=sh, missing=True)
        if cont:
            rc, so, se, dt = shell(sh, cont[0], foreign, env)
            save(out, "loop/%s-5-continue" % sh, rc, so, se)
            note(step="loop-continue", shell=sh, cmd=cont[0], rc=rc, s=round(dt, 1), tail=dec(so)[-600:], stderr_tail=dec(se)[-400:])
        else:
            note(step="loop-continue", shell=sh, missing=True)
        rc, so, se, _ = run([ripr, "check"], cwd=repo, env=env)
        save(out, "loop/%s-6-check-after" % sh, rc, so, se)
        note(step="loop-check-after", shell=sh, rc=rc, summary=[l for l in dec(so).splitlines() if l.startswith("Summary")][:1])
        note(step="loop-git-status", shell=sh, status=git(["status", "--short"], repo))


def seeded(src_parent, name, dst):
    shutil.copytree(os.path.join(src_parent, name), dst, symlinks=True)
    return dst


def path_filters(ripr, semver, out, env):
    base, _ = findings(run([ripr, "check", "--base", "HEAD", "--format", "json"], cwd=semver, env=env)[1])
    note(step="filter-base", findings=len(base) if isinstance(base, list) else base)
    ab = os.path.join(semver, "src", "eval.rs")
    for label, extra in [
        ("fwd", ["src/eval.rs"]), ("back", ["src\\eval.rs"]), ("dot-back", [".\\src\\eval.rs"]),
        ("upper", ["SRC\\EVAL.RS"]), ("upper-fwd", ["SRC/EVAL.RS"]), ("abs-back", [ab]),
        ("abs-fwd", [ab.replace("\\", "/")]), ("abs-lower-drive", [ab[0].lower() + ab[1:]]),
        ("opt-path-back", ["--path", "src\\eval.rs"]), ("opt-path-upper", ["--path", "Src/Eval.rs"]),
        ("exclude-back", ["--exclude", "src\\**"]), ("exclude-fwd", ["--exclude", "src/**"]),
        ("exclude-upper", ["--exclude", "SRC/**"]),
        ("other-file", ["src\\lib.rs"]),
    ]:
        rc, so, se, _ = run([ripr, "check", "--base", "HEAD", "--format", "json"] + extra, cwd=semver, env=env)
        f, _d = findings(so)
        save(out, "filter/%s" % label, rc, so, se)
        note(step="filter", label=label, args=extra, rc=rc, findings=len(f) if isinstance(f, list) else f, stderr_tail=dec(se)[-300:])
    # from a subdirectory, a cwd-relative path
    rc, so, se, _ = run([ripr, "check", "--base", "HEAD", "--format", "json", "eval.rs"], cwd=os.path.join(semver, "src"), env=env)
    f, _d = findings(so)
    note(step="filter", label="subdir-cwd-relative", rc=rc, findings=len(f) if isinstance(f, list) else f, stderr_tail=dec(se)[-300:])


def locked(ripr, repo, rels, out, env):
    k32 = ctypes.windll.kernel32
    k32.CreateFileW.restype = ctypes.c_void_p
    for rel in rels:
        p = os.path.join(repo, *rel.split("/"))
        h = k32.CreateFileW(p, 0x80000000, 0, None, 3, 0x80, None)  # GENERIC_READ, share none
        ok = h not in (None, ctypes.c_void_p(-1).value)
        for fmt in ("human", "json"):
            rc, so, se, dt = run([ripr, "check", "--base", "HEAD", "--format", fmt], cwd=repo, env=env, timeout=300)
            save(out, "locked/%s-%s" % (rel.replace("/", "_"), fmt), rc, so, se)
            lim = [l.strip()[:400] for l in dec(so).splitlines() if "Limitation" in l or l.startswith("Summary")]
            note(step="locked", file=rel, held=ok, fmt=fmt, rc=rc, s=round(dt, 1), lines=lim[:4] if fmt == "human" else None,
                 stderr_tail=dec(se)[-400:])
        if ok:
            k32.CloseHandle(ctypes.c_void_p(h))


def cross_drive(ripr, semver, out, env):
    dst = r"C:\wp c\semver"
    if os.path.exists(dst):
        shutil.rmtree(dst, ignore_errors=True)
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copytree(semver, dst)
    base, _ = findings(run([ripr, "check", "--base", "HEAD", "--format", "json"], cwd=dst, env=env)[1])
    d = run(["git", "diff"], cwd=dst)[1]
    dp = os.path.join(os.path.dirname(semver), "cross.diff")
    open(dp, "wb").write(d)
    for label, cwd, args in [
        ("root-on-C-cwd-on-D", os.path.dirname(semver), ["--root", dst]),
        ("root-on-C-cwd-on-D-fwd", os.path.dirname(semver), ["--root", dst.replace("\\", "/")]),
        ("cwd-on-C-diff-on-D", dst, ["--diff", dp]),
        ("root-C-drive-relative", os.path.dirname(semver), ["--root", "C:wp c\\semver"]),
    ]:
        rc, so, se, _ = run([ripr, "check", "--base", "HEAD", "--format", "json"] + args, cwd=cwd, env=env)
        f, _d = findings(so)
        save(out, "cross/%s" % label, rc, so, se)
        note(step="cross-drive", label=label, rc=rc, same=(f == base), findings=len(f) if isinstance(f, list) else f, stderr_tail=dec(se)[-300:])
    rc, so, se, _ = run([ripr, "check", "--base", "HEAD", "--root", dst], cwd=os.path.dirname(semver), env=env)
    save(out, "cross/human", rc, so, se)
    for c in [l.strip() for l in dec(so).splitlines() if l.strip().startswith("ripr ")][:2]:
        for sh in ("pwsh", "cmd"):
            rc2, so2, se2, _ = shell(sh, c, os.path.dirname(semver), env)
            note(step="cross-paste", shell=sh, cmd=c, rc=rc2, stderr_tail=dec(se2)[-300:])


def symlink_text(ripr, humanize_src, work, out, env):
    for mode in ("false", "true"):
        src = os.path.join(work, "symsrc-" + mode)
        shutil.copytree(humanize_src, src)
        git(["checkout", "-q", "."], src)
        # commit two git symlinks without needing the privilege
        for link, target in (("src/humanize/alias.py", "filesize.py"), ("tests/test_alias.py", "test_filesize.py")):
            blob = dec(run(["git", "hash-object", "-w", "--stdin"], cwd=src, stdin=target.encode())[1]).strip()
            git(["update-index", "--add", "--cacheinfo", "120000," + blob + "," + link], src)
        run(["git", "commit", "-qm", "links"], cwd=src, env=env)
        git(["config", "core.symlinks", mode], src)
        git(["checkout", "-q", "--", "."], src)
        git(["reset", "-q", "--hard"], src)
        p = os.path.join(src, "src", "humanize", "alias.py")
        kind = "symlink" if os.path.islink(p) else ("file:%r" % open(p, "rb").read()[:40] if os.path.exists(p) else "missing")
        fp = os.path.join(src, "src", "humanize", "filesize.py")
        raw = open(fp, "rb").read()
        open(fp, "wb").write(raw.replace(b"if abs_bytes < base:", b"if abs_bytes <= base:", 1))
        for fmt in ("human", "json"):
            rc, so, se, _ = run([ripr, "check", "--base", "HEAD", "--format", fmt], cwd=src, env=env)
            save(out, "symlink/%s-%s" % (mode, fmt), rc, so, se)
            if fmt == "json":
                f, _d = findings(so)
                note(step="symlink-as-text", core_symlinks=mode, link_is=kind, rc=rc, findings=f, stderr_tail=dec(se)[-300:])
            else:
                note(step="symlink-as-text-human", core_symlinks=mode, lines=[l.strip()[:300] for l in dec(so).splitlines() if "Limitation" in l or l.startswith("Summary") or "Related test" in l][:5])


def init_probe(ripr, src_parent, work, out, env):
    for name in ("ms", "semver", "humanize"):
        dst = seeded(src_parent, name, os.path.join(work, "init-" + name))
        for label, args in (("init", ["init"]), ("init-ci", ["init", "--ci", "github"]), ("init-agents", ["init", "--agents", "all"]),
                            ("doctor", ["doctor"]), ("check", ["check", "--base", "HEAD"])):
            rc, so, se, dt = run([ripr] + args, cwd=dst, env=env)
            save(out, "init/%s-%s" % (name, label), rc, so, se)
            note(step="init", repo=name, cmd=label, rc=rc, s=round(dt, 1), stderr_tail=dec(se)[-300:])
        st = git(["status", "--short", "--untracked-files=all"], dst)
        files = []
        for line in st.splitlines():
            rel = line[3:].strip().strip('"')
            p = os.path.join(dst, *rel.split("/"))
            if os.path.isfile(p):
                raw = open(p, "rb").read()
                files.append({"f": line[:2] + rel, "crlf": raw.count(b"\r\n"), "lf": raw.count(b"\n"), "backslash": raw.count(b"\\"), "bom": raw[:3] == b"\xef\xbb\xbf"})
                d = os.path.join(out, "init", name + "-files", rel.replace("/", "__"))
                os.makedirs(os.path.dirname(d), exist_ok=True)
                shutil.copy(p, d)
        note(step="init-files", repo=name, files=files)


def codepages(ripr, humanize, work, out, env):
    for cp in ("437", "1252", "65001", "932"):
        p = os.path.join(work, "cp-%s.txt" % cp)
        rc, so, se, _ = run('cmd /d /s /c "chcp %s >nul & "%s" check --base HEAD > "%s" 2>&1"' % (cp, ripr, p), cwd=humanize, env=env)
        raw = open(p, "rb").read() if os.path.exists(p) else b""
        try:
            raw.decode("utf-8")
            utf8 = True
        except UnicodeDecodeError:
            utf8 = False
        note(step="codepage-redirect", cp=cp, rc=rc, bytes=len(raw), valid_utf8=utf8)
        rc, so, se, _ = run('cmd /d /s /c "chcp %s >nul & "%s" check --base HEAD | findstr /c:"Evidence:""' % (cp, ripr), cwd=humanize, env=env)
        note(step="codepage-pipe-findstr", cp=cp, rc=rc, stdout_hex=so[:120].hex(), text=dec(so)[:160])
        for sh, exe in (("pwsh", "pwsh"), ("powershell51", "powershell")):
            line = "chcp %s | Out-Null; $l = & '%s' check --base HEAD | Select-String 'Evidence:'; $l.Line" % (cp, ripr)
            rc, so, se, _ = run([exe, "-NoProfile", "-Command", line], cwd=humanize, env=env)
            note(step="codepage-capture", shell=sh, cp=cp, rc=rc, text=dec(so)[:160], hex=so[:60].hex())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True)
    ap.add_argument("--work", required=True)   # holds round-1 repos under "My Projects (ripr) é"
    ap.add_argument("--out", required=True)
    ap.add_argument("--only", default="")
    a = ap.parse_args()
    ripr = os.path.abspath(a.bin)
    out = os.path.abspath(a.out)
    src_parent = os.path.join(os.path.abspath(a.work), "My Projects (ripr) é")
    work = os.path.join(os.path.abspath(a.work), "r2")
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    env = dict(os.environ)
    env.update(GENV)
    env["PATH"] = os.path.dirname(ripr) + os.pathsep + env.get("PATH", "")
    steps = {
        "loop": lambda: loop(ripr, work, out, env),
        "filters": lambda: path_filters(ripr, os.path.join(src_parent, "semver"), out, env),
        "locked": lambda: [locked(ripr, os.path.join(src_parent, "semver"), ["src/eval.rs", "tests/test_version.rs", "Cargo.toml"], out, env),
                           locked(ripr, os.path.join(src_parent, "humanize"), ["src/humanize/filesize.py", "tests/test_filesize.py"], out, env),
                           locked(ripr, os.path.join(src_parent, "ms"), ["src/index.ts", "src/index.test.ts", "package.json"], out, env)],
        "cross": lambda: cross_drive(ripr, os.path.join(src_parent, "semver"), out, env),
        "symlink": lambda: symlink_text(ripr, os.path.join(src_parent, "humanize"), work, out, env),
        "init": lambda: init_probe(ripr, src_parent, work, out, env),
        "codepages": lambda: codepages(ripr, os.path.join(src_parent, "humanize"), work, out, env),
    }
    for name, fn in steps.items():
        if a.only and name not in a.only.split(","):
            continue
        if not WIN and name in ("locked", "cross", "codepages"):
            continue
        print("##", name, flush=True)
        try:
            fn()
        except Exception as ex:  # keep going; a broken probe is not a finding
            import traceback
            note(step=name, harness_error=traceback.format_exc()[-800:])
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "summary2.json"), "w", encoding="utf-8") as f:
        json.dump(ROWS, f, indent=1, ensure_ascii=False)


if __name__ == "__main__":
    sys.exit(main())
