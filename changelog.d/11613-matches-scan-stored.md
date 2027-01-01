<!-- section: Changed -->
- `ripr check` repeats faster on large Rust workspaces: the searches for files that redefine `matches!`, `vec!`, `format!` and similar macros reuse their stored results and parse only the edited files. No finding changes (#11613).
