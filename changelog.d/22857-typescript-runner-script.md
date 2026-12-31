<!-- section: Fixed -->
- TypeScript findings name a test command when the package runs Vitest or Jest
  from a script that is not called `test` (`"test:lib": "vitest"`), or when
  `test` only calls other scripts (`pnpm test:node && pnpm test:edge`). (#22857)
