<!-- section: Fixed -->
- Rust: adding an unrelated test beside the tests of a changed function no
  longer turns a `weakly_exposed` finding into a false `exposed`. A test that
  is linked only by sharing a file or a name, and never names the changed
  function, can no longer switch off the "every test takes the other branch"
  and "no test enters the guard" readings (#18328).
