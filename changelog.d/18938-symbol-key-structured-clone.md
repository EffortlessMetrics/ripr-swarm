<!-- section: Fixed -->
- A TypeScript edit to a property keyed by a module `Symbol` in a returned
  object no longer reads `exposed` when every related assertion observes the
  result only as `structuredClone(owner(...))`. `structuredClone` does not copy
  symbol-keyed properties, so those assertions cannot see the edited field; the
  finding now reads `weakly_exposed` and says so. This applies only to the
  shapes the rule can read: an assertion on the result without cloning, a
  test file that names the key, lists symbol keys, registers a setup hook,
  uses a snapshot, mentions `structuredClone` other than as a plain call,
  names the owner outside the cloned assertions or reaches exports through a
  namespace, default or dynamic import, a test with any other assertion, an
  owner with an accessor or `this`, an owner module with any top-level statement other than a plain
  declaration, and a value that calls, coerces, reads a
  name the owner does not bind first or can otherwise throw all keep
  `exposed`. A
  `structuredClone` replaced from a setup file, and a reader of the key
  tested through another function, are not read
  (#18938).
