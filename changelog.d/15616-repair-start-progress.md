<!-- section: Fixed -->
- `ripr repair` with no readable change (for example `--base HEAD` on a clean
  branch) classifies the whole repository, which took about 100 s on
  `rust-lang/regex` with nothing on stderr. It now prints the same
  `ripr progress:` stage and count lines as `ripr pilot` while that inventory
  runs;
  `--quiet`, `RIPR_QUIET` and `--json` on a pipe keep them off. A repair for a
  changed line was already scoped to the changed files and stays at check
  speed (about 2 s on the same repository) (#15616).
