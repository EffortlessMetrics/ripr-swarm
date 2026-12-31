<!-- section: Changed -->
- `ripr check` starts faster on Rust packages with many test programs: a package's declared targets and inherited edition are read once, not again for every source file (#8629).
