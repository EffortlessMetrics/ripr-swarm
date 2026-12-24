<!-- section: Changed -->
- TypeScript: when a default parameter value changes, a finding that read
  `weakly_exposed` now reads `exposed` if a related test omits the argument,
  compares the result exactly with a literal, and ripr can evaluate the
  function's single `return` under both defaults and find that the two
  results differ and the literal matches one of them. Anything it cannot
  evaluate keeps the earlier reading (#17065, #19951).
