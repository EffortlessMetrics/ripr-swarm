<!-- section: Fixed -->
- A Rust payload edit on the payload line of a multi-line `return Err(..)`
  (rustfmt's `Err(\n    E::Code(8),\n)`) no longer reads `exposed` through a
  test that pins a sibling variant (`matches!(pay(0), Err(E::Other))`), the
  variant with a wildcard payload (`Err(E::Code(_))`), or the same variant
  built by another exit. The changed line now binds its variant through the
  enclosing `Err(..)` construction, as the one-line spelling already did, and
  the early error-variant pin reads multi-line exits in their one-line form,
  so an exact pin of the new payload keeps its `exposed` credit (#18602).
