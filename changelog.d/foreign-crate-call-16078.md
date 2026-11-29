<!-- section: Fixed -->
- `ripr check` no longer relates a test to a changed function because the
  test calls a same-named function of another crate. A call spelled through
  a registry or git dependency, `std`, `core` or `alloc`
  (`pricing::discount(5)`, `std::thread::sleep(..)`, or a bare call under
  `use pricing::discount;`) runs that crate's function, so the finding no
  longer reads as reached by that test. A call through the function's own
  crate, a `path` dependency, a patched name or a glob keeps its relation
  (#16078).
