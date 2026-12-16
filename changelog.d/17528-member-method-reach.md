<!-- section: Fixed -->
- A Rust integration test of a workspace member that calls a method on a
  value built through the member's own crate name (`let m =
  mk::Meta::new(1); m.is_event()` in `crates/mk/tests/`) now reaches the
  changed method, as the same test already did when the crate sat at the
  analysis root. A same-named type in another member, another crate's
  receiver, and a test that rebinds the crate name stay name-only matches
  (#17528).
