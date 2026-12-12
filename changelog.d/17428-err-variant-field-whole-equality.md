<!-- section: Fixed -->
- A changed Rust field inside a wrapped struct literal (`Err(InvalidChar {
  .., index: idx + 1 })`) or an enum struct variant (`return
  Err(DecodeError::InvalidChar { .. });`) now reads `exposed` when a test
  compares the owner's whole result with an exact `assert_eq!` whose
  expected literal names the same variant and pins the field
  (`assert_eq!(check_pair(b"ag", 2).unwrap_err(), DecodeError::InvalidChar
  { c: 'g', index: 3 })`). The credit needs a direct owner call on literal
  arguments, a matching wrapper, derived equality, and both versions of the
  initializer evaluating at those arguments to different values with the
  expected one among them, so `assert_ne!`, `..` without the field, another
  variant sharing the field name, a mismatched wrapper, a hand-written
  `PartialEq` and a change equivalent at the test's input stay
  `weakly_exposed` (#17428).
