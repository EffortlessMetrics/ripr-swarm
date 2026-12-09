<!-- section: Fixed -->
- A TypeScript/JavaScript change in a package whose manifest declares a test
  runner ripr does not model (`qunit`, `zora`, `@playwright/experimental-ct-*`)
  and names no recognised one (Jest, Vitest, Bun, Mocha, Ava, `node --test`, or
  any runner ripr reads: `uvu`, `tape`, `tap`, `@playwright/test`, Cypress,
  Jasmine), in its own or the workspace root's manifest, now reads
  `static_unknown` naming that runner, not a confident `no_static_path`: an
  empty relation set there only means the suite was not read. `uvu` itself is
  modelled for imported `test` registrations, so a `uvu` package is unchanged
  (#16962).
