<!-- section: Internal / CI -->
- CI: `cargo xtask check-workspace-shape` fails when more than 150 files in `crates/ripr/tests/` build as their own test program, and says how to move them into a suite. Each test run also prints the size of its test programs and the free disk left (#21160).
