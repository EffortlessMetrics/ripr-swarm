<!-- section: Fixed -->
- Editor: a running language server notices when a package below the workspace
  root becomes a TypeScript or JavaScript project. Adding `packages/app/package.json`
  beside existing JavaScript, the first `.ts` file under `library/src/`, or a
  nested `tsconfig.json` now reloads the detected languages, as a fresh
  `ripr check` already saw them. Before, the session kept analysis off until
  it was restarted (#15988).
