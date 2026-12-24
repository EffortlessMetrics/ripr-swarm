<!-- section: Fixed -->
- Rust: an assertion that calls the changed method's name on a number literal
  or on a local bound to one (`let b = 5u32; assert_eq!(b.wrapping_add(5), 10);`)
  no longer reads `exposed`; it runs the primitive's own method, not the
  changed one (#20159).
