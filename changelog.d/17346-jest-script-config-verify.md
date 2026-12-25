<!-- section: Fixed -->
- TypeScript: when `scripts.test` runs `jest --config <path>` (or `-c`, or
  `vitest --config`), the suggested single-file verify command now passes
  the same config. Before, a project with no root Jest config got a command
  that failed with or without the edit. A config outside the package gets no
  verify command, and the editor accepts the new commands (#17346).
