<!-- section: Fixed -->
- Rust: an exact assertion that both versions satisfy no longer reads
  `exposed` when its integer input is a `const` of the test's own file
  (`const A: u32 = 2; assert_eq!(price(A, A), 5)`) (#20188).
