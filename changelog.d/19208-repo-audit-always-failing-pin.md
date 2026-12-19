<!-- section: Fixed -->
- The full-repo audit (`--format repo-exposure-json` and the reports built on
  it) no longer grades a seam `strongly_gripped` from a pin in a test that
  also holds a top-level statement that always fails. It now reads such a test
  as `check` does: the seam reads `reachable_unrevealed`, or `weakly_gripped`
  when a smoke oracle such as `None.unwrap()` remains (#19208).
