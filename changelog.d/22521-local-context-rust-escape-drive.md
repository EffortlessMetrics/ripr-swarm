<!-- section: Internal / CI -->
- `cargo xtask check-local-context` no longer reads a one-letter name, a colon
  and a Rust escape such as `\n` (Python source in a Rust test string) as a
  Windows drive path, so those tests no longer have to rename their variables
  to pass the merge queue. Real drive paths are still reported (#22521).
