<!-- section: Fixed -->
- A Python predicate on a local that is one parameter under `abs`, `float` or
  `int` (`n = abs(float(value))` then `if n == 1:`) now reads the literal a
  test passes for that parameter, so an exact assertion on the boundary input
  confirms the change and the finding reads `exposed` instead of
  `weakly_exposed`. Any other derivation (`value * 2`, a binding inside a
  branch or loop, a shadowed builtin) keeps `weakly_exposed` (#17746).
