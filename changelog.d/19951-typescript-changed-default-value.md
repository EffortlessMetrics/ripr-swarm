<!-- section: Changed -->
- TypeScript: when a default parameter value changes, a finding that read
  `weakly_exposed` now reads `exposed` if every related call ripr reads
  omits the argument, an exact assertion compares the result with a literal,
  and the function body is a single `return` that ripr can evaluate under
  both defaults, giving different results of which the literal matches one.
  Anything it cannot evaluate keeps the earlier reading (#17065, #19951).
