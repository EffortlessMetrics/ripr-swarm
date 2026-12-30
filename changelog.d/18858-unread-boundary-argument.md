<!-- section: Fixed -->
- A Rust function that returns a bare comparison (`qty >= 10`) no longer
  reads `exposed` for a boundary-only edit (`>=` to `>`) when the only owner
  call passes the compared parameter a value ripr does not read: `over(*q)`
  after `let q = &11;`, a field, index or cast of a local, or a table row
  name the loop body rebinds. Such a test passes on both versions unless the
  value happens to sit on the boundary, so the return-value finding now says
  the boundary input is unresolved and names the argument. A literal, a
  `let`-bound literal or a table row at the boundary keeps its credit
  (#18858).
