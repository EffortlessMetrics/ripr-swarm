<!-- section: Fixed -->
- TypeScript: a module named like a test (`src/test.ts`) that the Jest
  config excludes is read as production code by the named exported object
  reader too, so a test that calls one of its exported object's members keeps
  that registration instead of reading `no_static_path` (#19515).
