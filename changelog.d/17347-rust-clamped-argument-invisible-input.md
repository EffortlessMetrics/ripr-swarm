<!-- section: Fixed -->
- A changed Rust return value whose only edit wraps an integer argument of
  the owner's own parameter in an input-conditional std call (`level(n)` to
  `level(n.min(4))`, likewise `.max`, `.clamp` and the other integer methods
  the literal-input fold reads) no longer reads `exposed` when every related
  test calls the owner only at literal inputs where the old and new argument
  are equal (`to_level(1)`, `to_level(3)`). The owner calls another function,
  so the whole-body fold abstained and infection defaulted to reachable;
  the changed operand is now folded on its own, and the finding reads
  `weakly_exposed`. A test that calls the owner at an input where the
  argument differs (`to_level(5)`) keeps `exposed` (#17347).
