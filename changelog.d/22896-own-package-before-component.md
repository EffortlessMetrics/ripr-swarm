<!-- section: Fixed -->
- TypeScript: in a monorepo, a change in a core package is no longer answered
  with a Vue or Svelte test of another package when a test of its own package
  loads the changed file. That test is named instead (#22896).
