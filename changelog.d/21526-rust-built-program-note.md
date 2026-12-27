<!-- section: Fixed -->

- Rust findings for binary-building packages keep the `rust_subprocess_binary_reach_unresolved` note when integration tests spawn the built executable, including changed library sources outside `src/main.rs`, and stop substring-only test-name matches and cross-type inherent `record` calls from displacing that note or misrelating tests (#21526).