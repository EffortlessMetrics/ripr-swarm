<!-- section: Fixed -->
- Repo exposure (`ripr check --mode ready --format repo-exposure-json`) no
  longer grades a Rust `return_value` seam `strongly_gripped` from a test that
  only shares the function's file and asserts on a crate constant the seam's
  expression also names (`assert_eq!(units.len() as u64 * MIB, ..)` beside
  `self.0 >= MIB`), matching the `check` finding. A test that calls the function
  and asserts on its result keeps its credit (#19151).
