#!/usr/bin/env python3
"""Scratch (never merged): hosted Windows proof for #17936 and #17951."""
import argparse, json, os, shutil, subprocess, sys, threading, time

ROWS = []
GENV = {"GIT_AUTHOR_NAME": "p", "GIT_AUTHOR_EMAIL": "p@example.invalid",
        "GIT_COMMITTER_NAME": "p", "GIT_COMMITTER_EMAIL": "p@example.invalid"}
FAILED = []


def run(argv, cwd, env):
    t = time.time()
    p = subprocess.run(argv, cwd=cwd, capture_output=True, timeout=600, env=env)
    return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace"), time.time() - t


def git(args, cwd, env):
    rc, o, e, _ = run(["git"] + args, cwd, env)
    if rc != 0:
        print("git", args, rc, e[-300:], flush=True)
    return o.strip()


def repo_at(path, env):
    os.makedirs(os.path.join(path, "src"))
    os.makedirs(os.path.join(path, "tests"))
    def w(rel, text):
        with open(os.path.join(path, rel), "w", newline="\n", encoding="utf-8") as f:
            f.write(text)
    w("Cargo.toml", '[package]\nname = "ripr-first-test"\nversion = "0.1.0"\nedition = "2024"\n\n[workspace]\n')
    w(".gitignore", "/target/\n")
    lib = ("pub fn discounted_total(amount: i32, discount_threshold: i32) -> i32 {\n"
           "    if amount > discount_threshold {\n        amount - 10\n    } else {\n        amount\n    }\n}\n")
    w("src/lib.rs", lib)
    w("src/other.rs", "pub fn two(x: i32) -> bool {\n    x >= 2\n}\n")
    w("tests/pricing.rs", "use ripr_first_test::discounted_total;\n\n#[test]\nfn below_threshold_has_no_discount() {\n"
      "    assert_eq!(discounted_total(50, 100), 50);\n}\n")
    git(["init", "-q", "-b", "main"], path, env)
    git(["config", "core.autocrlf", "false"], path, env)
    git(["add", "-A"], path, env)
    git(["commit", "-qm", "base"], path, env)
    w("src/lib.rs", lib.replace("amount > discount", "amount >= discount"))
    w("src/other.rs", "pub fn two(x: i32) -> bool {\n    x > 2\n}\n")
    git(["commit", "-qam", "change"], path, env)


def case(label, ripr, args, cwd, env, want_rc, want_err=None, expect=False):
    rc, so, se, dt = run([ripr] + args, cwd, env)
    ok = rc == want_rc and (want_err is None or want_err in se)
    row = dict(label=label, args=args, cwd=cwd, rc=rc, want_rc=want_rc, want_err=want_err, ok=ok,
               s=round(dt, 2), stderr=se[-900:], stdout_head=so[:160])
    ROWS.append(row)
    print(json.dumps(row, ensure_ascii=False)[:1600], flush=True)
    if expect and not ok:
        FAILED.append(label)


def paths(ripr, work, env, expect):
    repo = os.path.join(work, "Paths", "repo")
    repo_at(repo, env)
    other = os.path.join(work, "Paths", "elsewhere")
    os.makedirs(other)
    open(os.path.join(other, "x.rs"), "w").write("pub fn x() {}\n")
    src = os.path.join(repo, "src")
    b = ["check", "--base", "HEAD~1"]
    absf = os.path.join(repo, "src", "lib.rs")
    drive, rest = os.path.splitdrive(absf)
    CASE = "differs only in letter case from src/lib.rs"
    c = lambda *a, **k: case(*a, expect=expect, **k)
    c("control-exact", ripr, b + ["src\\lib.rs"], repo, env, 0)
    c("wrong-case-positional", ripr, b + ["SRC\\LIB.RS"], repo, env, 2, CASE)
    c("wrong-case-path-flag", ripr, b + ["--path", "Src/Lib.rs"], repo, env, 2, CASE)
    c("wrong-case-dir", ripr, b + ["--path", "SRC"], repo, env, 2, "differs only in letter case from src/")
    c("wrong-case-exclude", ripr, b + ["--exclude", "SRC/**"], repo, env, 0, "`--exclude SRC/**` differs only in letter case")
    c("control-exclude-exact", ripr, b + ["--exclude", "src/other.rs"], repo, env, 0)
    c("unrelated-miss", ripr, b + ["nowhere.rs"], repo, env, 2, "scope_filter_matched_nothing")
    c("abs", ripr, b + [absf], repo, env, 0)
    c("abs-forward-slash", ripr, b + [absf.replace("\\", "/")], repo, env, 0)
    c("abs-other-drive-case", ripr, b + [drive.swapcase() + rest], repo, env, 0)
    c("abs-wrong-case-dirs", ripr, b + [os.path.dirname(absf).upper() + "\\lib.rs"], repo, env, 0)
    c("abs-verbatim", ripr, b + ["\\\\?\\" + absf], repo, env, 0)
    c("abs-wrong-case-leaf", ripr, b + [os.path.join(repo, "src", "LIB.RS")], repo, env, 2, CASE)
    c("abs-dir", ripr, b + [src], repo, env, 0)
    c("abs-outside", ripr, b + [os.path.join(other, "x.rs")], repo, env, 2, "is outside the analysis root")
    c("abs-explicit-root", ripr, ["check", "--root", repo, "--base", "HEAD~1", absf], work, env, 0)
    c("subdir-relative", ripr, b + ["lib.rs"], src, env, 0)
    c("subdir-dot-relative", ripr, b + [".\\lib.rs"], src, env, 0)
    c("subdir-parent-relative", ripr, b + ["..\\src\\other.rs"], src, env, 0)
    c("subdir-root-relative-still-works", ripr, b + ["src\\lib.rs"], src, env, 0)
    c("subdir-wrong-case-cwd", ripr, b + ["lib.rs"], os.path.join(repo, "SRC"), env, 0)
    # The scope each accepted spelling bound: the JSON must hold findings in src/lib.rs only.
    for label, args, cwd in (("json-abs", [absf], repo), ("json-subdir", ["lib.rs"], src)):
        rc, so, se, _ = run([ripr] + b + ["--format", "json"] + args, cwd, env)
        try:
            files = sorted({f["probe"]["file"].replace("\\", "/").removeprefix("./") for f in json.loads(so)["findings"]})
        except Exception as ex:
            files = "NOJSON %s" % str(ex)[:80]
        ok = files == ["src/lib.rs"]
        row = dict(label=label, rc=rc, finding_files=files, ok=ok, stderr=se[-300:])
        ROWS.append(row); print(json.dumps(row), flush=True)
        if expect and not ok:
            FAILED.append(label)


def receipt(ripr, work, env, expect):
    for label, hold in [("not-held", 0.0)] + [("scanner-150ms-%d" % i, 0.15) for i in range(6)] + [("held-throughout", None)]:
        repo = os.path.join(work, "Receipt", label)
        repo_at(repo, env)
        args = ["review-comments", "--root", ".", "--base", "HEAD~1", "--head", "HEAD"]
        rc0, _so, se0, _ = run([ripr] + args, repo, env)
        p = os.path.join(repo, "target", "ripr", "review", "run-receipt.json")
        if not os.path.isfile(p):
            ROWS.append(dict(label="receipt-" + label, setup_rc=rc0, error="no receipt after first run", stderr=se0[-400:]))
            print(json.dumps(ROWS[-1]), flush=True)
            if expect:
                FAILED.append("receipt-" + label)
            continue
        stop = threading.Event(); opened = [0]

        def scanner():
            # like a scanner or indexer: open for reading (no delete sharing), hold, let go, repeat
            while not stop.is_set():
                try:
                    h = open(p, "rb"); opened[0] += 1; time.sleep(hold); h.close()
                except OSError:
                    pass
                time.sleep(0.05)

        h = None; t = None
        if hold is None:
            h = open(p, "rb")
        elif hold > 0:
            t = threading.Thread(target=scanner, daemon=True); t.start()
        rc, so, se, dt = run([ripr] + args, repo, env)
        stop.set()
        if t: t.join()
        if h: h.close()
        if hold is None:
            ok = rc != 0 and "held open by another program" in se
        else:
            ok = rc == 0
        row = dict(label="receipt-" + label, setup_rc=rc0, opens=opened[0], rc=rc, s=round(dt, 2), ok=ok, stderr=se[-700:])
        ROWS.append(row); print(json.dumps(row, ensure_ascii=False), flush=True)
        if expect and not ok:
            FAILED.append("receipt-" + label)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True); ap.add_argument("--work", required=True); ap.add_argument("--out", required=True)
    ap.add_argument("--expect-fixed", action="store_true")
    a = ap.parse_args()
    ripr = os.path.abspath(a.bin); out = os.path.abspath(a.out); os.makedirs(out, exist_ok=True)
    work = os.path.abspath(a.work); shutil.rmtree(work, ignore_errors=True); os.makedirs(work)
    env = dict(os.environ); env.update(GENV)
    print(run([ripr, "--version"], work, env)[1].strip(), flush=True)
    try:
        paths(ripr, work, env, a.expect_fixed)
        receipt(ripr, work, env, a.expect_fixed)
    finally:
        json.dump(ROWS, open(os.path.join(out, "summary.json"), "w", encoding="utf-8"), indent=1, ensure_ascii=False)
    print("FAILED:", FAILED, flush=True)
    sys.exit(1 if FAILED else 0)


if __name__ == "__main__":
    main()
