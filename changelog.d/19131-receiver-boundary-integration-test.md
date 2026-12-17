<!-- section: Fixed -->
- `ripr check` now also counts a boundary receiver built in an integration
  test. `ByteSize::b(1024).is_at_least_kib()` in `tests/*.rs`, with the type
  brought in by `use <crate>::ByteSize;`, is read like the same line in the
  owner's own file. A test that declares its own type of that name, imports
  it from another crate or renames another item to it is still not credited
  (#19131).
