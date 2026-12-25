<!-- section: Fixed -->
- `ripr pilot` no longer writes reports under `target/ripr` through a linked
  directory that leaves the workspace when `RIPR_CACHE_DIR` is set, whether the
  directory is the default or an `--out` spelled there. The variable moves only
  the cache; set it and pass an `--out` outside `target/` to write both
  elsewhere. A linked `target/ripr/cache` also refuses such a run, although the
  cache has moved. `ripr doctor` no longer recommends pilot where it would refuse
  (#9365).
