<!-- section: Fixed -->
- Rust: comparing a changed collection with one a helper builds through the same
  function no longer reads `exposed` when the comparison goes through
  `.to_vec()`, `[..]`, `.contains(..)` or an inline `format!("{got:?}")`, saved
  in a local first or not. Both
  sides move together, so the finding reads `weakly_exposed`, as the plain
  comparison already did. An expected value written in the test keeps `exposed`
  (#20422).
