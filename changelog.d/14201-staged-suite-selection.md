<!-- section: Internal / CI -->
- `cargo xtask precommit` can again lint `ripr` in stages on low-memory
  hosts after integration tests moved into suites. It lints the suites
  and ordinary test targets without selecting every member a second time
  as its own program (#14201).
