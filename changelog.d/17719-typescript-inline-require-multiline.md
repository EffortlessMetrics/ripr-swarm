<!-- section: Fixed -->
- TypeScript and JavaScript: a test's inline `require(` call written across several lines is now left as written, so the lines of the tests after it stay correct. Only one-line `require('<literal>').member` calls are read as a file-level require (#17719).
