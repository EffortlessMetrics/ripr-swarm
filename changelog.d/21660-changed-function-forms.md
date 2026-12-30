<!-- section: Fixed -->
- Rust: a changed function no longer reads `exposed` when every test passes on both
  versions and the function takes an enum, an array, a tuple, a `Box` or a type
  parameter, matches on a pattern, loops, asserts, or declares a constant or a
  function of its own. For `n + 2`, changed from `n * 2`, a test of 2 keeps no
  credit and a test of 3 does (#21660, #21790, #21819, #21900).
