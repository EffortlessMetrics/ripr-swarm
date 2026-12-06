<!-- section: Changed -->
- A small `ripr check` asks Git fewer repeated questions. The cache-trust
  probe (does Git track files under the cache directory?) reuses its answer
  while the Git index checksum is unchanged, instead of asking once per
  seam-cache build. The seam-start commit step reads HEAD and its dirty
  inventory once for both of its checks. A one-line diff on a small crate
  runs 28 Git processes instead of 35 (follow-up to #17121).
