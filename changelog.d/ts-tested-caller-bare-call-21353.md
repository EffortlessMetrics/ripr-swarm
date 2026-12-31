<!-- section: Fixed -->

- TypeScript: `tested_callers` no longer treats a module-entry call as tested when the test only drops its result beside an unrelated owner assertion (`expect(f(0))` with `g(5);`, #21353).