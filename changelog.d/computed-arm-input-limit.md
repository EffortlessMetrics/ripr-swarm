<!-- section: Changed -->
- A changed Rust `match` arm whose input is computed inside its owner from the
  owner's own input (a tuple of `parse()` results, an iterator's `next()`),
  whose value reaches the owner's returned result, beside an exact assertion
  on the owner, is named `rust_computed_arm_input` instead of a test-side gap.
  It stays `weakly_exposed` and `verify=` still refuses, but `ripr check
  --format agent` prints one record per arm and a `stop=` saying ripr cannot
  tell statically which arm a test selects and that further tests will not
  change that result, instead of a `missing=` row. An arm whose value is only
  logged or stored, and a scrutinee built from literals alone, keep their
  ordinary gap (#15320).
