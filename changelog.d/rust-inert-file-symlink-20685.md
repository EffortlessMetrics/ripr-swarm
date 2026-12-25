<!-- section: Fixed -->
- Rust: a file symlink such as `url/LICENSE-MIT -> ../LICENSE-MIT` no longer
  lets one package's `#[macro_use] extern crate` in a bench or fuzz target
  withhold credit from every other package's `assert!` and `assert_eq!`. A
  link named `Cargo.toml` or `*.rs`, to such a file, or out of the repository
  keeps the refusal. (#20685)
