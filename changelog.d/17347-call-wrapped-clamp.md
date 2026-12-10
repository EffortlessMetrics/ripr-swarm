<!-- section: Fixed -->
- A Rust change to the argument of a function call, such as `level(n)` to
  `level(n.min(4))`, no longer reads `exposed` when every related test
  checks the owner only at inputs where both versions pass that function the
  same argument. It now reads `weakly_exposed`. A test input where the two
  arguments differ keeps its credit (#17347).
