<!-- section: Fixed -->
- TypeScript: tests that import `it` and `expect` from `vite-plus/test` or `@effect/vitest` are now read like tests that import them from `vitest`. In a Vite+ project no test was read before, so every finding said that no test reaches the change. A project that installs only `vite-plus` gets `vp test run <file>` as the command to run a test (#21309).
