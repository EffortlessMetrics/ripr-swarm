<!-- section: Fixed -->
- Rust match-arm selection parses each file that declares test modules once
  per changed arm instead of once per mounted test file, so a crate with
  hundreds of `use super::*` test files no longer pays for the parent-module
  check on each of them. Readings are unchanged (#20074).
