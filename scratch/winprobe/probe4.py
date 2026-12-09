#!/usr/bin/env python3
"""Round 4 (scratch): a current directory spelled in the wrong letter case, as `cd d:\\work\\myrepo` leaves it."""
import argparse, json, os, shutil, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import probe2 as P
note = P.note


def flip(p):
    d, rest = os.path.splitdrive(p)
    return d.lower() + rest.swapcase()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True); ap.add_argument("--work", required=True); ap.add_argument("--out", required=True)
    ap.add_argument("--make-first-test", default="")
    a = ap.parse_args()
    if a.make_first_test:
        P.first_test_repo(a.make_first_test, "\r\n")
        return
    ripr = os.path.abspath(a.bin); out = os.path.abspath(a.out); os.makedirs(out, exist_ok=True)
    src = os.path.join(os.path.abspath(a.work), "My Projects (ripr) é")
    env = dict(os.environ); env.update(P.GENV); env["PATH"] = os.path.dirname(ripr) + os.pathsep + env.get("PATH", "")
    for name, rel, line in (("semver", "src/eval.rs", 43), ("humanize", "src/humanize/filesize.py", 97), ("ms", "src/index.ts", 165)):
        repo = os.path.join(src, name)
        sub = os.path.dirname(os.path.join(repo, *rel.split("/")))
        ab = os.path.join(repo, *rel.split("/"))
        base, _ = P.findings(P.run([ripr, "check", "--base", "HEAD", "--format", "json"], cwd=repo, env=env)[1])
        cases = [
            ("check cwd=root-flipped", flip(repo), ["check", "--base", "HEAD", "--format", "json"]),
            ("check cwd=subdir-flipped", flip(sub), ["check", "--base", "HEAD", "--format", "json"]),
            ("check cwd=subdir-flipped --root-right", flip(sub), ["check", "--base", "HEAD", "--format", "json", "--root", repo]),
            ("check cwd=root --root-flipped PATH", repo, ["check", "--base", "HEAD", "--format", "json", "--root", flip(repo), rel]),
            ("explain cwd=root-flipped rel", flip(repo), ["explain", "--base", "HEAD", "%s:%d" % (rel, line)]),
            ("explain cwd=subdir-flipped basename", flip(sub), ["explain", "--base", "HEAD", "%s:%d" % (os.path.basename(rel), line)]),
            ("explain cwd=subdir-right basename", sub, ["explain", "--base", "HEAD", "%s:%d" % (os.path.basename(rel), line)]),
            ("explain abs prefix-flipped tail-right", repo, ["explain", "--base", "HEAD", "%s:%d" % (os.path.join(flip(repo), *rel.split("/")), line)]),
            ("explain abs all-lower", repo, ["explain", "--base", "HEAD", "%s:%d" % (ab.lower(), line)]),
            ("context cwd=root-flipped rel-back", flip(repo), ["context", "--base", "HEAD", "--at", "%s:%d" % (rel.replace("/", "\\"), line)]),
            ("doctor cwd=root-flipped", flip(repo), ["doctor"]),
            ("first-pr cwd=root-flipped", flip(repo), ["first-pr", "--base", "HEAD"]),
        ]
        for label, cwd, args in cases:
            rc, so, se, dt = P.run([ripr] + args, cwd=cwd, env=env)
            P.save(out, "case/%s-%s" % (name, label.replace(" ", "_").replace("=", "-")), rc, so, se)
            row = dict(step="case", repo=name, label=label, rc=rc, out_bytes=len(so), stderr=P.dec(se)[-260:] if rc != 0 else "")
            if args[0] == "check":
                f, _d = P.findings(so)
                row["same"] = f == base
                row["findings"] = len(f) if isinstance(f, list) else f
            note(**row)
        # the repair loop from a wrong-case cwd
    repo = os.path.join(os.path.abspath(a.work), "r4", "Case Repo", "first test")
    shutil.rmtree(os.path.dirname(os.path.dirname(repo)), ignore_errors=True)
    P.first_test_repo(repo, "\r\n")
    fl = flip(repo)
    rc, so, se, _ = P.run([ripr, "check"], cwd=fl, env=env)
    P.save(out, "case/loop-check", rc, so, se)
    text = P.dec(so)
    note(step="case-loop-check", rc=rc, summary=[l for l in text.splitlines() if l.startswith("Summary")][:1], roots=sorted({l.split("--root")[1].strip()[:80] for l in text.splitlines() if "--root" in l})[:3])
    rc, so, se, _ = P.run([ripr, "repair"], cwd=fl, env=env)
    P.save(out, "case/loop-repair", rc, so, se)
    t2 = P.dec(so) + P.dec(se)
    cont = [l.split(":", 1)[1].strip() for l in t2.splitlines() if l.startswith("Next, after the test edit:")]
    note(step="case-loop-repair", rc=rc, cont=cont[:1], stderr=P.dec(se)[-300:] if rc != 0 else "")
    with open(os.path.join(repo, "tests", "pricing.rs"), "a", newline="\r\n", encoding="utf-8") as f:
        f.write("\n#[test]\nfn discounted_total_boundary_discriminator() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n")
    rc, so, se, _ = P.run([ripr, "continue"], cwd=fl, env=env)
    P.save(out, "case/loop-continue", rc, so, se)
    note(step="case-loop-continue", rc=rc, tail=P.dec(so)[-300:], stderr=P.dec(se)[-400:])
    json.dump(P.ROWS, open(os.path.join(out, "summary4.json"), "w", encoding="utf-8"), indent=1, ensure_ascii=False)


if __name__ == "__main__":
    main()
