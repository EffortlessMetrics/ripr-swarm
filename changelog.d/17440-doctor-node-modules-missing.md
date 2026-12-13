<!-- section: Fixed -->
- `ripr doctor` on a JavaScript/TypeScript package root without installed
  dependencies now says "node_modules not found at the package root, so the
  printed verify command cannot launch the project's test runner; install
  dependencies with `npm install`" (or the lockfile's `pnpm`/`yarn`/`bun`
  install). Before, doctor passed and the first printed
  `npx --no-install vitest run ...` command failed. Advisory runtime lines now
  read "optional for `ripr check`" instead of a bare "optional" (#17440).
