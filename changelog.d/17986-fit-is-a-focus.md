<!-- section: Fixed -->
- TypeScript and JavaScript: a test beside a Jest `fit` or `fdescribe`, or beside
  a Vitest registration with `{ only: true }`, no longer makes a change read
  `exposed`, because the runner skips it (#17986).
