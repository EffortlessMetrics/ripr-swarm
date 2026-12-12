<!-- section: Fixed -->
- Rust: a test that reads a changed field only from a struct update that sets
  that field itself (`Point { lift: 1, ..p }.lift`, or the same record passed
  to `|p: Point| p.lift` when that argument makes no call) no longer reads
  `exposed`. The update takes from `p` only the fields it does not name, so the
  assertion passes for either version; both findings now read `weakly_exposed`
  (#18807). A closure argument that makes a call, and an update base that
  computes its own fields, keep their previous reading.
