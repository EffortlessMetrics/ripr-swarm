<!-- section: Fixed -->
- Rust: a function that returns a struct, `Option`, `Result` or number no longer reads `exposed` when every related test also passes on the old version, however the test takes the value apart. RIPR now runs such a test on both versions (#21085).
