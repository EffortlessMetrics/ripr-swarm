<!-- section: Fixed -->
- A Rust return or field value no longer reads `exposed` because an owner
  call's pinned value equals a number inside the changed expression: in
  `100 - dist(a, b) * 90 / len`, `assert_eq!(100, similarity("", ""))` takes
  the early `return 100` and never runs the tail, so the tail now stays
  `weakly_exposed`. In an arithmetic value only a literal-only folded result
  still confirms through its digits; bare and wrapped literals and a
  comparison's boundary literal (`x > 101`) keep their credit (#18046).
