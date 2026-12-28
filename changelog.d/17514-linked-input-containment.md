<!-- section: Security -->
- A link committed in a repository no longer makes `reports ci-summary` or
  `gate evaluate` read a file outside the project through the inputs below, or
  `init` create one there. `reports ci-summary` does not read or list a report
  that is a link or resolves outside the root, and names it with the reason;
  this also holds for a `target` linked outside the project when
  `RIPR_CACHE_DIR` is set. `pr-comments summary` warns when it does not read a
  linked gate decision. `gate evaluate` does not read a relative input path
  (`--pr-guidance`, `--gap-ledger`, `--baseline`, the policy and ledger files,
  the other JSON inputs and the default canonical delta) that stays inside the
  root as written but resolves outside it; absolute paths and paths that climb
  out with `..` are still read. A TOML ledger parse error gives the message,
  line and column without the source line excerpt. `init` refuses, writing
  nothing, when a target's parent directory resolves outside the root. Links
  that stay inside the project keep working for `init` and gate inputs (#17514).
