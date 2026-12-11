<!-- section: Fixed -->
- A TypeScript edit to a property keyed by a module `Symbol` in a returned
  object no longer reads `exposed` when every related assertion observes the
  result only as `structuredClone(owner(...))`. `structuredClone` does not copy
  symbol-keyed properties, so those assertions cannot see the edited field; the
  finding now reads `weakly_exposed` and says so. An assertion on the result
  without cloning keeps `exposed`. A `structuredClone` replaced from a setup
  file, and a reader of the key tested through another function, are not read
  (#18938).
