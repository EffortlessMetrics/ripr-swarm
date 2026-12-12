<!-- section: Fixed -->
- Rust call identity: with `autobins = false`, a `src/bin/<name>.rs` module mounted by a declared `[[bin]]` root now takes its module path relative to that root, so a test calling `crate::other::owner(..)` no longer reads as a direct call of a same-named changed `pricing::owner` or binds its inputs to it (#19001).
