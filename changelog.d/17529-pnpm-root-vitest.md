<!-- section: Fixed -->
- TypeScript: in a pnpm monorepo where only the root has Vitest, ripr now names
  the command that runs a package's test (`pnpm exec vitest run packages/a/...`,
  from the root) instead of saying that no test framework was found (#17529).
