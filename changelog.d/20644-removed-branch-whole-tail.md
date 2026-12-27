<!-- section: Fixed -->
- A returned comparison that is a Rust function's whole body (`self.0 >= 10`)
  no longer reads `exposed` when the same diff deletes an early return or a
  `let` from that function. The old function may have returned the same
  value at the test's input, so the finding now reads `propagation_unknown`
  and says why. A deleted comment, blank line, print or unused `let` keeps
  the credit when the old and new returned values differ at the test's
  input, and so does a wrapped tail put on one line (#20644).
