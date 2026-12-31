<!-- section: Fixed -->
- Rust: a glob import from another crate no longer takes the credit from tests that use `vec!`, `format!` or `println!`, because rustc never lets it replace them (#23502)
