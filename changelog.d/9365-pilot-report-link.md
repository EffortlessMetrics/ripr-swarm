<!-- section: Fixed -->
- `ripr pilot` no longer writes its default reports through a linked `target` or
  `target/ripr` directory that leaves the workspace when `RIPR_CACHE_DIR` is
  set. The variable moves only the cache; pass `--out` to write the reports
  elsewhere (#9365).
