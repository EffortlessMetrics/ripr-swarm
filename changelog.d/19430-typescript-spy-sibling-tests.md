<!-- section: Fixed -->
- TypeScript: a `jest.spyOn` / `vi.spyOn` pin on an exported module object is
  credited when the test file also holds other tests that never name the spied
  object. One unrelated sibling test no longer drops a discriminating spy test to
  `weakly_exposed`; a sibling that names the object, or a namespace or default
  import of its module, still withholds the credit (#19430).
