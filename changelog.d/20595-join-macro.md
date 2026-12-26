<!-- section: Fixed -->
- Rust: an assertion after `tokio::join!(..)` or `tokio::try_join!(..)` in a
  `#[tokio::test]` is read. The finding was `reachable_unrevealed`, which asks
  for a test that is already there. A test that compares the joined outputs now
  reads `weakly_exposed`, since ripr does not follow which output a name holds
  (#20595).
