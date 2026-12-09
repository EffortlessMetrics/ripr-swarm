<!-- section: Fixed -->
- A TypeScript/JavaScript change in a package whose manifest declares a test
  runner ripr does not recognise (`uvu`, `tap`, `tape`, `zora`, `jasmine`,
  `qunit`, `cypress`, `@playwright/test`, `@playwright/experimental-ct-*`) and
  no recognised one (Jest, Vitest, Bun, Mocha, Ava, `node --test`) now reads
  `static_unknown` naming that runner, not a confident `no_static_path`: an
  empty relation set there only means the suite was not read (#16962).
