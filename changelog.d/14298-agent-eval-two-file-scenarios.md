<!-- section: Internal / CI -->
- `cargo xtask agent-eval` scenarios can change several source files in one
  commit (`also_changed`, keys matched on `path:line`), and six harder
  scenarios join the baseline: two-file changes in Rust, Python and
  TypeScript, a Python `@property`, a TypeScript thrown error class and a
  TypeScript class method. Their misses are filed as #18093 and #18094 and
  noted on #17347, #15490 and #17795 (#14298).
