<!-- section: Internal / CI -->
- `check-workspace-shape` now fails on a tracked `.rs` file under a package
  `src/` that no `mod`, `#[path]` or `include!` reaches from the crate target
  roots, so a test file that never compiles can no longer pass silently. The
  never-declared TypeScript `boundary_input_one_line_tests.rs` (one-line
  function boundary-parameter derivation) is now declared and runs
  (#17737, #11487).
