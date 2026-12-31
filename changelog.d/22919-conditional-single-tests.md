<!-- section: Fixed -->
- TypeScript: a test registered with `it.skipIf(condition)` or `test.runIf(condition)` is no longer overlooked. A change it calls reads `static_unknown` and names the test, as for a `describe.skipIf` suite. (#22919)
