<!-- section: Changed -->
- `ripr check --format github`: finding annotations are titled in plain words,
  with the class kept as a suffix, for example "Changed behavior may not be
  caught by the current tests (ripr weakly_exposed)" instead of
  "ripr weakly_exposed". The titles match the SARIF rule titles. Scripts that
  matched `title=ripr <class>` should match `(ripr <class>)` (#17913).
