<!-- section: Security -->
- ripr no longer writes through a link committed below its cache or into
  `.ripr/`. A repository could check in `target/ripr/cache/repo-file-facts`
  (or another cache layer) as a link, and ripr wrote cache entries wherever
  it pointed; a committed `.ripr` link redirected `ripr baseline create`'s
  default `.ripr/gate-baseline.json` and the `--out-jsonl` ledgers. Those
  writes now refuse with the link named, and an untouched cache layer keeps
  working as before (#17514).
