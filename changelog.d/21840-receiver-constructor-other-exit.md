<!-- section: Fixed -->
- Rust: a changed `Some(V::new(..))` line no longer reads `exposed` when the
  only test leaves before it, as in `assert_eq!(V::new(1, u64::MAX).next(), None)`.
  The constructor in the owner call's receiver or arguments was taken as a
  mention of the changed line. The finding now reads `weakly_exposed`, as it
  did when the receiver was bound with `let`. A test that reaches the line and
  pins its value keeps `exposed` (#21840).
