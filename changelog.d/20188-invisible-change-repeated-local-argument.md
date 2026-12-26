<!-- section: Fixed -->
- Rust: an exact assertion that both versions satisfy no longer reads
  `exposed` when its integer input is one local passed twice
  (`let a = 2; assert_eq!(price(a, a), 5)`) or a local copied from another
  (`let b = a;`) (#20188).
