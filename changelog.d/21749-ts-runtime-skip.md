<!-- section: Fixed -->
- TypeScript and JavaScript: a test that ends as skipped no longer makes a change read `exposed`. This covers a destructured or renamed context `skip`, mocha's `this.skip()`, Playwright's `test.skip()` in a running test, a setup hook that skips, and `it.each` over a table that is empty or filtered (#21749).
