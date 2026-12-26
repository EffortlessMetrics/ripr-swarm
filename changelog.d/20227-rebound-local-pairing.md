<!-- section: Fixed -->
- Rust: a boundary check no longer reads `exposed` through an assertion on a
  local that a pattern `let`, a `for` or `if let` pattern or a closure
  parameter bound again after the boundary call, or that a later line of a
  wrapped assertion writes (#20227).
