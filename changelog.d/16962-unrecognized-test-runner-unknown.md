<!-- section: Fixed -->
- A TypeScript/JavaScript change in a package whose manifest declares a test
  runner ripr does not read (`qunit`, `zora`, Playwright component tests via
  `@playwright/experimental-ct-*`) and names no runner ripr reads (Jest,
  Vitest, Bun, Mocha, Ava, `node --test`, `@playwright/test` and others), in its
  own or the workspace root's manifest, now reads `static_unknown` naming that
  runner, not a confident `no_static_path`: an empty relation set there only
  means the suite was not read. A package that also uses `uvu` is unchanged,
  and `uvu` `suite()` or helper-registered tests still read `no_static_path`
  (RIPR-SPEC-0243 rule 21b). The standard `playwright test -c
  playwright-ct.config.ts` script no longer hides a component-testing package
  (#16962).
