<!-- section: Fixed -->
- A Rust crate with `#[macro_use] extern crate anyhow;` (or `log`, `serde`, `lazy_static`, `doc_comment`) at a locked, audited version no longer loses credit for every test in it: those crates export no `assert_eq!` or other trusted macro (#21534).
