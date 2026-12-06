<!-- section: Changed -->
- Git calls that cannot run a filter driver (`rev-parse`, `merge-base`,
  `config`, `ls-tree`, `check-ignore` and index-only `ls-files`) no longer
  start the repository filter-driver listing first. A one-commit `check` on a
  small crate spawns 35 git processes instead of 58, and its wall time drops
  from about 215 ms to about 137 ms on a 4-vCPU Linux container. Calls that can
  run a filter (`status`, `diff`, `hash-object`, `ls-files -m`) still list and
  pin on every call (#14242).
