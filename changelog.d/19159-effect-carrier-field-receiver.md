<!-- section: Fixed -->
- Rust: a test that reads a field on another value with the same name as a field a changed call writes (`o.log` on `let o = Other { .. }`) no longer reads `exposed` for that call; it stays `weakly_exposed` (#19159).
