<!-- section: Fixed -->
- A Rust test that pins the changed owner's new value and also holds a
  top-level statement that always fails (`assert_eq!(1, 2)`, `assert!(false)`,
  `panic!`, `None.unwrap()`, indexing an empty `vec![]`) no longer reads
  `exposed`. The test fails on the old source and the changed one, so its pin
  is not credited; the finding reads `reachable_unrevealed` or
  `weakly_exposed` (#19186).
