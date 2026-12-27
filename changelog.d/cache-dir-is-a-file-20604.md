<!-- section: Fixed -->
- `RIPR_CACHE_DIR` naming a file now gets one plain note from `ripr check`: the cache location is a file, nothing was cached, point the variable at a directory. The run used to advise git-ignoring a dozen paths under the file and explain the failed write with `Not a directory (os error 20)`. Results were and are unaffected. (#20604)
