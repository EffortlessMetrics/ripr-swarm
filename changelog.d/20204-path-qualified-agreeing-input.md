<!-- section: Fixed -->
- Rust: a test that calls the changed function by path (`app::cut(100)`) at an input where the old and the new code return the same value no longer reads `exposed`; the imported call already read `weakly_exposed` (#20204).
