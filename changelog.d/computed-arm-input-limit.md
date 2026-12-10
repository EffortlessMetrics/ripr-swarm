<!-- section: Changed -->
- A changed Rust `match` arm whose input is computed inside its owner (a tuple
  of `parse()` results, an iterator's `next()`) beside an exact assertion on
  the owner is named `rust_computed_arm_input` instead of a test-side gap. It
  stays `weakly_exposed` and `verify=` still refuses, but `ripr check --format
  agent` prints one record and a `stop=` saying the arm selection is unknown
  and more tests will not change it, rather than a `missing=` row that
  repeated for three rounds of exact tests (#15320).
