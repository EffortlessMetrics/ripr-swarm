<!-- section: Fixed -->
- Rust: a changed early `return "text".to_string()` clears once a test pins that text. `String::from(..)`, `.to_owned()`, `.into()`, `String::new()` and a `&'static str` return behind an integer guard clear too. They read `weakly_exposed` whatever the test asserted (#20724).
