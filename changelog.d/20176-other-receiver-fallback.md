<!-- section: Fixed -->
- Rust: a `.unwrap()` on the changed method's result no longer reads
  `reachable_unrevealed` only because the same test also asserts on another
  receiver's same-named method; it keeps the `weakly_exposed` reading it has
  without that assertion (#20176).
