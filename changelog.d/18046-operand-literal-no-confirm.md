<!-- section: Fixed -->
- A Rust return or field value no longer reads `exposed` because an owner
  call's expected value equals a number inside the changed expression: in
  `100 - dist(a, b) * 90 / len`, `assert_eq!(100, similarity("", ""))` takes
  the early `return 100` and never runs the tail, yet the tail's leading
  operand `100` matched; the tail now stays `weakly_exposed`. Such an operand
  still confirms as an input passed to the owner call, a literal-only folded
  result still confirms, and bare and wrapped literals and a comparison's
  boundary literal (`x > 101`) keep their credit (#18046).
