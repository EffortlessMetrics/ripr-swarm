<!-- section: Fixed -->
- Rust: a small fixed-width integer function that calls itself no longer reads `exposed` from a test
  at which both versions return the same value (`n * cut(n - 1)` changed to
  `n + cut(n - 1)` beside `assert_eq!(cut(1), 1);`) (#20229).
