<!-- section: Fixed -->
- Rust: a changed early `return "text".to_string()` clears once a test pins that text; it read `weakly_exposed` whatever the test asserted. `String::from(..)`, `.to_owned()`, `.into()` and `String::new()` clear too, and so do more `&'static str` returns behind an integer guard (#20724).
