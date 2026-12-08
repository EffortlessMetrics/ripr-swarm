<!-- section: Fixed -->
- TypeScript verify commands for Jest projects now run
  `jest --coverage=false <file>`, so a project with `collectCoverage: true` and
  a global `coverageThreshold` no longer fails the single-file verify after
  every test passes (#17346).
