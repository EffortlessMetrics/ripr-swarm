#!/usr/bin/env python3
"""Drive `ripr lsp --stdio` on a seeded repo with several URI spellings (scratch)."""
import argparse, json, os, subprocess, sys, threading, time
from urllib.parse import quote

WIN = os.name == "nt"


def uri_variants(path):
    p = os.path.abspath(path)
    if not WIN:
        return {"plain": "file://" + quote(p)}
    drive, rest = os.path.splitdrive(p)
    rest = rest.replace("\\", "/")
    return {
        # what VS Code sends: lower-case drive, %3A
        "vscode": "file:///" + drive[0].lower() + "%3A" + quote(rest),
        # what many other clients send (Neovim, Helix, Zed)
        "upper-colon": "file:///" + drive[0].upper() + ":" + quote(rest),
        "lower-colon": "file:///" + drive[0].lower() + ":" + quote(rest),
        "upper-encoded": "file:///" + drive[0].upper() + "%3A" + quote(rest),
        # unencoded space and parentheses, as some clients leave them
        "upper-colon-rawparens": "file:///" + drive[0].upper() + ":" + quote(rest, safe="/()"),
    }


class Client:
    def __init__(self, ripr, cwd, logf):
        self.p = subprocess.Popen([ripr, "lsp", "--stdio"], cwd=cwd, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.msgs = []
        self.logf = logf
        self.id = 0
        self.lock = threading.Lock()
        threading.Thread(target=self.reader, daemon=True).start()
        threading.Thread(target=self.err, daemon=True).start()
        self.stderr = b""

    def err(self):
        for line in self.p.stderr:
            self.stderr += line

    def reader(self):
        f = self.p.stdout
        while True:
            n = None
            while True:
                line = f.readline()
                if not line:
                    return
                line = line.strip()
                if not line:
                    break
                if line.lower().startswith(b"content-length:"):
                    n = int(line.split(b":")[1])
            if n is None:
                return
            body = f.read(n)
            m = json.loads(body.decode("utf-8"))
            with self.lock:
                self.msgs.append(m)
            self.logf.write("<< " + json.dumps(m) + "\n")
            # answer server->client requests
            if "id" in m and "method" in m:
                if m["method"] == "workspace/configuration":
                    self.send({"jsonrpc": "2.0", "id": m["id"], "result": [None for _ in m["params"]["items"]]})
                else:
                    self.send({"jsonrpc": "2.0", "id": m["id"], "result": None})

    def send(self, m):
        b = json.dumps(m).encode("utf-8")
        self.logf.write(">> " + json.dumps(m) + "\n")
        try:
            self.p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(b) + b)
            self.p.stdin.flush()
        except OSError as e:
            self.logf.write("!! send failed %s\n" % e)

    def request(self, method, params, wait=60):
        self.id += 1
        i = self.id
        self.send({"jsonrpc": "2.0", "id": i, "method": method, "params": params})
        t = time.time()
        while time.time() - t < wait:
            with self.lock:
                for m in self.msgs:
                    if m.get("id") == i and "method" not in m:
                        return m
            time.sleep(0.05)
        return {"timeout": method}

    def notify(self, method, params):
        self.send({"jsonrpc": "2.0", "method": method, "params": params})


def session(ripr, repo, rel, label, root_uri, file_uri, out, settle):
    os.makedirs(out, exist_ok=True)
    logf = open(os.path.join(out, "lsp-%s.log" % label), "w", encoding="utf-8")
    c = Client(ripr, repo, logf)
    init = c.request("initialize", {
        "processId": os.getpid(), "rootUri": root_uri,
        "workspaceFolders": [{"uri": root_uri, "name": "probe"}],
        "capabilities": {"textDocument": {"publishDiagnostics": {}, "hover": {}, "codeAction": {}},
                         "workspace": {"configuration": True, "workspaceFolders": True}},
        "initializationOptions": {"baseRef": "HEAD", "diagnosticProfile": "full"},
    })
    c.notify("initialized", {})
    text = open(os.path.join(repo, *rel.split("/")), "rb").read().decode("utf-8")
    lang = {"rs": "rust", "ts": "typescript", "py": "python"}[rel.rsplit(".", 1)[1]]
    c.notify("textDocument/didOpen", {"textDocument": {"uri": file_uri, "languageId": lang, "version": 1, "text": text}})
    t = time.time()
    last = 0
    while time.time() - t < settle:
        time.sleep(0.5)
        with c.lock:
            n = len(c.msgs)
        if n != last:
            last = n
            t2 = time.time()
        elif n and time.time() - t2 > 8 and time.time() - t > 12:
            break
    with c.lock:
        msgs = list(c.msgs)
    diags = [m for m in msgs if m.get("method") == "textDocument/publishDiagnostics"]
    by_uri = {}
    for d in diags:
        by_uri[d["params"]["uri"]] = d["params"]["diagnostics"]
    # hover and code action at the first diagnostic of the opened file, if any
    hov = act = None
    mine = by_uri.get(file_uri)
    target_uri = file_uri
    if not mine:
        for u, ds in by_uri.items():
            if ds:
                mine, target_uri = ds, u
                break
    if mine:
        rng = mine[0]["range"]
        hov = c.request("textDocument/hover", {"textDocument": {"uri": file_uri}, "position": rng["start"]})
        act = c.request("textDocument/codeAction", {"textDocument": {"uri": file_uri}, "range": rng,
                                                    "context": {"diagnostics": mine[:1]}})
    status = c.request("workspace/executeCommand", {"command": "ripr.collectWorkspaceStatus", "arguments": []})
    c.request("shutdown", None, wait=10)
    c.notify("exit", None)
    try:
        rc = c.p.wait(10)
    except subprocess.TimeoutExpired:
        c.p.kill()
        rc = "KILLED"
    logf.write("stderr: " + c.stderr.decode("utf-8", "replace") + "\n")
    logf.close()
    row = {
        "label": label, "file_uri_sent": file_uri, "init_ok": "result" in init, "exit": rc,
        "published": {u: len(ds) for u, ds in by_uri.items()},
        "opened_uri_has_diagnostics": bool(by_uri.get(file_uri)),
        "hover": bool(hov and hov.get("result")),
        "hover_err": (hov or {}).get("error"),
        "actions": len((act or {}).get("result") or []) if act else None,
        "status_err": status.get("error") or status.get("timeout"),
        "stderr_tail": c.stderr.decode("utf-8", "replace")[-300:],
    }
    print(json.dumps(row), flush=True)
    return row


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--file", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--settle", type=float, default=90)
    a = ap.parse_args()
    repo = os.path.abspath(a.repo)
    roots = uri_variants(repo)
    files = uri_variants(os.path.join(repo, *a.file.split("/")))
    rows = []
    for label in roots:
        rows.append(session(os.path.abspath(a.bin), repo, a.file, label, roots[label], files[label], a.out, a.settle))
    if WIN:
        # mixed: VS Code style root, other-style document, and a case-shifted path
        rows.append(session(os.path.abspath(a.bin), repo, a.file, "root-vscode-file-upper", roots["vscode"], files["upper-colon"], a.out, a.settle))
        up = uri_variants(os.path.join(repo.upper(), *a.file.split("/")))
        rows.append(session(os.path.abspath(a.bin), repo, a.file, "root-vscode-file-uppercased-path", roots["vscode"], up["vscode"], a.out, a.settle))
    with open(os.path.join(a.out, "lsp-summary.json"), "w") as f:
        json.dump(rows, f, indent=1)


if __name__ == "__main__":
    sys.exit(main())
