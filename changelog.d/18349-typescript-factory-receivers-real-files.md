<!-- section: Fixed -->
- TypeScript: a method called on a receiver built by an exported factory
  (`const r = ok(1); r.map(...)`) now relates in real test files. It works when
  the factory is imported through a re-export barrel or declared with overload
  signatures, when the test file has a local named `mock` or reads
  `fn.mock.calls`, and when a nested `describe` test declares its own local
  with the receiver's name. On neverthrow this halves the false
  `no_static_path` readings (113 to 59) against StrykerJS, with no new false
  `exposed` (#18349).
