<!-- section: Fixed -->
- TypeScript/JavaScript: when the tests of a file check only through a helper function such as `check([0], false)`, the changed function no longer reads "no test calls" it; ripr names the test file and the helper, and says it cannot tell whether the test would notice (#23070).
