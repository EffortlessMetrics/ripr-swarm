<!-- section: Changed -->
- `ripr check` on a large Rust workspace no longer scans every candidate file
  twice for macro bindings when it writes a finding's repair route. The stored
  scan now records which package names it asked about instead of depending on
  the whole package list, which differs between the indexes one check builds.
  The route pass also builds its workspace tables on the worker pool. Findings
  are unchanged (#13738).
