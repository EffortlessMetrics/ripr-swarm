#!/usr/bin/env python3
"""Round 5 (scratch): files held open by other programs, long paths, UNC cwd, read-only files."""
import argparse, json, os, shutil, stat, subprocess, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import probe2 as P
note = P.note


def walk(d):
    for r, _ds, fs in os.walk(d):
        for f in fs:
            yield os.path.join(r, f)


def held(ripr, work, out, env):
    """A reader (virus scanner, pager, another editor) keeps ripr's own files open without delete sharing."""
    repo = os.path.join(work, "held", "first test")
    P.first_test_repo(repo, "\r\n")
    rc, so, se, _ = P.run([ripr, "check", "--format", "json"], cwd=repo, env=env)
    base, _ = P.findings(so)
    rc, so, se, _ = P.run([ripr, "repair"], cwd=repo, env=env)
    cont = [l.split(":", 1)[1].strip() for l in (P.dec(so) + P.dec(se)).splitlines() if l.startswith("Next, after the test edit:")]
    files = list(walk(os.path.join(repo, "target", "ripr")))
    note(step="held-setup", repair_rc=rc, n_files=len(files), sample=[os.path.relpath(f, repo) for f in files[:40]])
    hs = []
    for f in files:
        try:
            hs.append(open(f, "rb"))   # CPython on Windows: no FILE_SHARE_DELETE
        except OSError as ex:
            note(step="held-open-failed", f=os.path.relpath(f, repo), err=str(ex)[:100])
    for label, args in (("check-same", ["check", "--format", "json"]), ("check-human", ["check"]), ("doctor", ["doctor"]),
                        ("cache-status", ["cache", "status"])):
        rc, so, se, dt = P.run([ripr] + args, cwd=repo, env=env)
        P.save(out, "held/%s" % label, rc, so, se)
        row = dict(step="held", label=label, rc=rc, s=round(dt, 1), stderr=P.dec(se)[-500:])
        if label == "check-same":
            f, d = P.findings(so)
            row["same"] = f == base
            row["limits"] = json.dumps((d or {}).get("run_limitations"))[:300]
        note(**row)
    # now a source edit so cached entries must be replaced while held
    lib = os.path.join(repo, "tests", "pricing.rs")
    with open(lib, "a", newline="\r\n", encoding="utf-8") as f:
        f.write("\n#[test]\nfn discounted_total_boundary_discriminator() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n")
    rc, so, se, dt = P.run([ripr, "check", "--base", "HEAD~1", "--format", "json"], cwd=repo, env=env)
    P.save(out, "held/check-after-edit", rc, so, se)
    f, d = P.findings(so)
    note(step="held", label="check-after-edit", rc=rc, findings=f, limits=json.dumps((d or {}).get("run_limitations"))[:300], stderr=P.dec(se)[-500:])
    rc, so, se, dt = P.run([ripr, "continue"], cwd=repo, env=env)
    P.save(out, "held/continue", rc, so, se)
    note(step="held", label="continue-while-held", rc=rc, tail=P.dec(so)[-300:], stderr=P.dec(se)[-700:])
    rc, so, se, dt = P.run([ripr, "repair"], cwd=repo, env=env)
    note(step="held", label="repair-again-while-held", rc=rc, stderr=P.dec(se)[-500:])
    for h in hs:
        h.close()
    rc, so, se, dt = P.run([ripr, "continue"], cwd=repo, env=env)
    P.save(out, "held/continue-released", rc, so, se)
    note(step="held", label="continue-after-release", rc=rc, tail=P.dec(so)[-300:], stderr=P.dec(se)[-500:])
    rc, so, se, dt = P.run([ripr, "check", "--base", "HEAD~1", "--format", "json"], cwd=repo, env=env)
    f, d = P.findings(so)
    note(step="held", label="check-after-release", rc=rc, findings=f)


def longpaths(ripr, work, out, env):
    repo = os.path.join(work, "lp")
    seg = "a_rather_long_directory_name_for_depth"
    rel_dir = os.path.join("src", *([seg] * 7))
    os.makedirs("\\\\?\\" + os.path.join(repo, rel_dir) if P.WIN else os.path.join(repo, rel_dir))
    def w(rel, text):
        p = os.path.join(repo, rel)
        p = "\\\\?\\" + p if P.WIN else p
        os.makedirs(os.path.dirname(p), exist_ok=True)
        open(p, "w", newline="\r\n", encoding="utf-8").write(text)
    mod = os.path.join(rel_dir, "pricing.py")
    w(mod, "def discounted_total(amount, threshold):\n    if amount > threshold:\n        return amount - 10\n    return amount\n")
    w(os.path.join("src", "__init__.py"), "")
    dotted = ".".join(["src"] + [seg] * 7 + ["pricing"])
    w(os.path.join("tests", "test_pricing.py"), "from %s import discounted_total\n\n\ndef test_below():\n    assert discounted_total(50, 100) == 50\n" % dotted)
    w("pyproject.toml", "[project]\nname = \"lp\"\nversion = \"0\"\n")
    P.git(["init", "-q", "-b", "main"], repo)
    P.git(["config", "core.longpaths", "true"], repo)
    P.git(["add", "-A"], repo)
    P.git(["commit", "-qm", "base"], repo)
    full = os.path.join(repo, mod)
    note(step="longpath-setup", path_len=len(full), status=P.git(["log", "--oneline"], repo).strip())
    w(mod, "def discounted_total(amount, threshold):\n    if amount >= threshold:\n        return amount - 10\n    return amount\n")
    for label, cwd, args in (("check", repo, ["check", "--base", "HEAD", "--format", "json"]),
                             ("check-human", repo, ["check", "--base", "HEAD"]),
                             ("check-foreign-root", work, ["check", "--base", "HEAD", "--format", "json", "--root", repo]),
                             ("explain", repo, ["explain", "--base", "HEAD", mod.replace("\\", "/") + ":2"]),
                             ("doctor", repo, ["doctor"])):
        rc, so, se, dt = P.run([ripr] + args, cwd=cwd, env=env)
        P.save(out, "long/%s" % label, rc, so, se)
        row = dict(step="longpath", label=label, rc=rc, stderr=P.dec(se)[-400:])
        if args[-1] == "json" or "json" in args:
            f, d = P.findings(so)
            row["findings"] = f
            row["limits"] = json.dumps((d or {}).get("run_limitations"))[:400]
        else:
            row["lines"] = [l.strip()[:200] for l in P.dec(so).splitlines() if l.startswith("Summary") or "Limitation" in l or "Related test" in l][:4]
        note(**row)
    # without core.longpaths: what does the user see
    P.git(["config", "core.longpaths", "false"], repo)
    rc, so, se, dt = P.run([ripr, "check", "--base", "HEAD"], cwd=repo, env=env)
    P.save(out, "long/check-no-longpaths", rc, so, se)
    note(step="longpath", label="check-core.longpaths-false", rc=rc, lines=[l.strip()[:300] for l in P.dec(so).splitlines() if l.startswith("Summary") or "Limitation" in l][:3], stderr=P.dec(se)[-500:])


def unc_cwd(ripr, src, out, env):
    repo = os.path.join(src, "humanize")
    d, rest = os.path.splitdrive(repo)
    unc = "\\\\localhost\\" + d[0] + "$" + rest
    base, _ = P.findings(P.run([ripr, "check", "--base", "HEAD", "--format", "json"], cwd=repo, env=env)[1])
    for label, cwd, args in (("check", unc, ["check", "--base", "HEAD", "--format", "json"]),
                             ("check-subdir", unc + "\\src\\humanize", ["check", "--base", "HEAD", "--format", "json"]),
                             ("explain", unc, ["explain", "--base", "HEAD", "src/humanize/filesize.py:97"]),
                             ("doctor", unc, ["doctor"])):
        rc, so, se, dt = P.run([ripr] + args, cwd=cwd, env=env)
        P.save(out, "unc/%s" % label, rc, so, se)
        row = dict(step="unc-cwd", label=label, rc=rc, stderr=P.dec(se)[-400:], out_bytes=len(so))
        if "json" in args:
            f, _d = P.findings(so)
            row["same"] = f == base
        note(**row)
    rc, so, se, dt = P.run(["pwsh", "-NoProfile", "-Command", "ripr check --base HEAD | Select-String 'ripr (explain|context)' | ForEach-Object { $_.Line.Trim() }"], cwd=unc, env=env)
    cmds = [l.strip() for l in P.dec(so).splitlines() if l.strip().startswith("ripr ")]
    note(step="unc-cwd", label="printed", cmds=cmds[:2])
    for c in cmds[:2]:
        for sh in ("pwsh", "cmd"):
            rc, so, se, _ = P.shell(sh, c, os.path.dirname(src), env)
            note(step="unc-paste", shell=sh, rc=rc, stderr=P.dec(se)[-300:])


def readonly(ripr, work, out, env):
    repo = os.path.join(work, "ro", "first test")
    P.first_test_repo(repo, "\r\n")
    for f in walk(repo):
        if os.sep + ".git" + os.sep not in f:
            os.chmod(f, stat.S_IREAD)
    for label, args in (("check", ["check"]), ("init", ["init"]), ("repair", ["repair"]),
                        ("stub-write", ["agent", "stub", "--at", "src/lib.rs:2", "--kind", "predicate", "--write"])):
        rc, so, se, dt = P.run([ripr] + args, cwd=repo, env=env)
        P.save(out, "ro/%s" % label, rc, so, se)
        note(step="readonly", label=label, rc=rc, tail=P.dec(so)[-200:], stderr=P.dec(se)[-500:])
    note(step="readonly", label="status", status=P.git(["status", "--short"], repo))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True); ap.add_argument("--work", required=True); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    ripr = os.path.abspath(a.bin); out = os.path.abspath(a.out); os.makedirs(out, exist_ok=True)
    src = os.path.join(os.path.abspath(a.work), "My Projects (ripr) é")
    work = os.path.join(os.path.abspath(a.work), "r5"); shutil.rmtree(work, ignore_errors=True); os.makedirs(work)
    env = dict(os.environ); env.update(P.GENV); env["PATH"] = os.path.dirname(ripr) + os.pathsep + env.get("PATH", "")
    steps = [lambda: held(ripr, work, out, env), lambda: longpaths(ripr, work, out, env), lambda: readonly(ripr, work, out, env)]
    if P.WIN:
        steps.append(lambda: unc_cwd(ripr, src, out, env))
    for fn in steps:
        try:
            fn()
        except Exception:
            import traceback
            note(step="harness_error", tb=traceback.format_exc()[-900:])
    json.dump(P.ROWS, open(os.path.join(out, "summary5.json"), "w", encoding="utf-8"), indent=1, ensure_ascii=False)


if __name__ == "__main__":
    main()
