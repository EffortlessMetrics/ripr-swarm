<!-- section: Fixed -->
- TypeScript: a `jest.spyOn` / `vi.spyOn` pin on an exported module object is
  credited when the test file also holds other tests that cannot reach the
  spied object. One unrelated sibling test no longer drops a discriminating spy
  test to `weakly_exposed`. A sibling that names the object, a namespace or
  default import of its module, a framework module loader (`vi.importActual`),
  the CommonJS wrapper, `expect.extend` or a builtin prototype still withholds
  the credit (#19430).
