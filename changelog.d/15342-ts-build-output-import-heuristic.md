<!-- section: Fixed -->
- TypeScript: when a test imports its package root (`import mitt from '..'`)
  and the package `main` is git-ignored build output, the Missing check now
  names that import and the tracked source file. Before, it told you to
  "add a direct Jest/Vitest owner call", although the test already calls the
  owner (#15342).
