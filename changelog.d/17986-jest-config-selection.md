<!-- section: Fixed -->
- TypeScript and JavaScript: a test file that the Jest settings leave out
  (`testMatch`, `testPathIgnorePatterns`, `modulePathIgnorePatterns` or
  `roots`) no longer makes a change read `exposed`, because Jest never runs it
  (#17986).
