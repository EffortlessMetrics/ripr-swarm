<!-- section: Fixed -->
- Rust: a `tests/NAME.rs` (or `tests/NAME/main.rs`) whose target name is already taken by an explicit `[[test]]` entry with another `path` is never built by Cargo, so its tests are no longer related evidence (#19189).
