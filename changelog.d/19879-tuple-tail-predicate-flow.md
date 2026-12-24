<!-- section: Fixed -->
- Rust: a changed comparison inside a returned tuple, with no calls or
  assignments in it, is now followed to the return value, so it no longer
  stops at `propagation_unknown`. A test that asserts only an unchanged
  element of the tuple earns no credit for it (#16006, #19879).
