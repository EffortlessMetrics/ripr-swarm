<!-- section: Fixed -->
- TypeScript no longer reads a changed default on a one-line arrow function
  (`export const wait = (s, ms = 500) => s + ms;`) as `exposed` when every
  related call passes that argument; it reads `reachable_unrevealed` like the
  `function` form (#22131).
