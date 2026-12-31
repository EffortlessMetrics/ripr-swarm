<!-- section: Fixed -->
- Rust: `ripr agent stub` and `ripr check` now offer a test for code in a file behind one of the package's default features. `cargo test` always compiles that file, but they refused with "sits behind a cfg a plain `cargo test` build may not enable" (#22726).
