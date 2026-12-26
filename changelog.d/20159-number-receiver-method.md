<!-- section: Fixed -->
- Rust: an assertion that only calls a primitive's own method with the
  changed method's name on a number (`let b = 5u32;
  assert_eq!(b.wrapping_add(5), 10);`) no longer reads `exposed`. This
  covers a fixed list of methods, such as `wrapping_add` and `pow` on
  integers or `min` and `clamp` on floats, on a suffixed literal or a
  plainly bound number local, in a standard assertion; other shapes keep
  their earlier reading (#20159).
