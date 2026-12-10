<!-- section: Fixed -->
- A Rust `return_value` finding no longer reads `exposed` when the changed
  function calls a standard macro such as `vec!` or `format!` that its own
  crate redefines (`macro_rules! vec { .. => { return 6 } }`). The redefined
  macro can return early with the asserted value, so the test may pass on the
  old and the new code. Such a finding no longer reads `exposed` (a plain
  return-value change like this one reads `weakly_exposed`). A
  redefinition confined to another function keeps the credit (#6900).
