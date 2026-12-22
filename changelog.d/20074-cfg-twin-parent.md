<!-- section: Fixed -->

- Rust match-arm selection: the inline-parent layout search for a bare input under `use super::*` now counts only module declarations provably present in a test build, so a disabled `#[cfg(any())]` twin of the mounted `mod tests;` declaration no longer hides a parent that binds the input as a constant and reads the changed arm as `exposed` (#20074).
