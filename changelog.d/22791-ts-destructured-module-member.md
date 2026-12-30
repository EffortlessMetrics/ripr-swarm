<!-- section: Fixed -->
- TypeScript preview: `const { run } = ns.other` no longer counts as the module's
  own `run`, so a test of another object's `run` no longer makes the change read
  `exposed`. An object of the module that holds `run` (`export const api = { run }`)
  still does (#22791).
