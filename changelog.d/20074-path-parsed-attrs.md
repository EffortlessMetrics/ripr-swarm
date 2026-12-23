<!-- section: Fixed -->
- Rust match-arm selection: the inline-parent layout search for a bare input under `use super::*` now reads `#[path]` and the module name from the parsed declaration, so a doc comment mentioning `#[path]`, a `#[path = "tz.rs"] mod tests;` remap, and `mod r#tests;` no longer hide a parent that binds the input as a constant and read the changed arm as `exposed` (#20074).
