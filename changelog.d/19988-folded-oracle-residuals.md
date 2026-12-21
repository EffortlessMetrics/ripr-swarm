<!-- section: Fixed -->
- Rust: a literal-row assertion whose value can't depend on the changed
  function no longer reads as noticing the change. This covers a
  multiplication by a test-local zero (`let z = 0u32;` or a `const` declared
  in the test), and an integer method that gives the same answer for every
  input, such as `.wrapping_mul(0)`, `.pow(0)`, `.clamp(5, 5)`, `.min(0)` on
  an unsigned value, or `.checked_shl(8)` on a `u8` (#19988).
