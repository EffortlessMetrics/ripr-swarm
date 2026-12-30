<!-- section: Fixed -->
- Rust: a test that calls the changed function, or a wrapper that forwards its result, by path and then hides the change (`assert_eq!(app::discount(100).min(1), 1);`) no longer reads `exposed`; the imported call already read `weakly_exposed` (#20208).
