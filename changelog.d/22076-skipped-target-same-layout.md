<!-- section: Fixed -->
- Rust: with `[lib] test = false`, a unit test that `cargo test` never builds no
  longer makes a change read `exposed` because another package, or a sibling
  module of the same package, also declares `mod tests;` (#22076).
