<!-- section: Internal / CI -->
- `cargo xtask check-traceability` fails on a new Rust test reference whose named file or test module declares no such function. References that were already unresolved are listed in `policy/traceability-unresolved-tests.txt` and stay advisory (#16784).
