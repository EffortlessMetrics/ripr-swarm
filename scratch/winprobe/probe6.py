#!/usr/bin/env python3
"""Round 6 (scratch): #17912 proof with the real binary: a brief and a lasting hold on attempt.json."""
import argparse, json, os, shutil, sys, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import probe2 as P
note = P.note


def attempt_file(repo):
    for r, _d, fs in os.walk(os.path.join(repo, "target", "ripr", "repair-attempts")):
        if "attempt.json" in fs:
            return os.path.join(r, "attempt.json")


def one(ripr, work, out, env, label, hold_seconds):
    repo = os.path.join(work, label, "first test")
    P.first_test_repo(repo, "\r\n")
    rc, so, se, _ = P.run([ripr, "repair"], cwd=repo, env=env)
    with open(os.path.join(repo, "tests", "pricing.rs"), "a", newline="\r\n", encoding="utf-8") as f:
        f.write("\n#[test]\nfn discounted_total_boundary_discriminator() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n")
    p = attempt_file(repo)
    stop = threading.Event()
    opened = [0]

    def scanner():
        # like a scanner or indexer: open for reading (no delete sharing), hold, let go, repeat
        while not stop.is_set():
            try:
                h = open(p, "rb")
                opened[0] += 1
                time.sleep(hold_seconds)
                h.close()
            except OSError:
                pass
            time.sleep(0.05)

    h = None
    t = None
    if hold_seconds is None:
        h = open(p, "rb")
    elif hold_seconds > 0:
        t = threading.Thread(target=scanner, daemon=True); t.start()
    t0 = time.time()
    rc, so, se, _ = P.run([ripr, "continue"], cwd=repo, env=env)
    dt = time.time() - t0
    stop.set()
    if t:
        t.join()
    if h:
        h.close()
    P.save(out, "r6/%s" % label, rc, so, se)
    note(step="hold", label=label, opens=opened[0], rc=rc, s=round(dt, 2), stderr=P.dec(se)[-700:], tail=P.dec(so)[-160:])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True); ap.add_argument("--work", required=True); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    ripr = os.path.abspath(a.bin); out = os.path.abspath(a.out); os.makedirs(out, exist_ok=True)
    work = os.path.join(os.path.abspath(a.work), "r6"); shutil.rmtree(work, ignore_errors=True); os.makedirs(work)
    env = dict(os.environ); env.update(P.GENV)
    note(step="version", v=P.dec(P.run([ripr, "--version"])[1]).strip())
    one(ripr, work, out, env, "not-held", 0.0)
    for i in range(6):
        one(ripr, work, out, env, "scanner-150ms-%d" % i, 0.15)
    one(ripr, work, out, env, "held-throughout", None)
    json.dump(P.ROWS, open(os.path.join(out, "summary6.json"), "w", encoding="utf-8"), indent=1, ensure_ascii=False)


if __name__ == "__main__":
    main()
