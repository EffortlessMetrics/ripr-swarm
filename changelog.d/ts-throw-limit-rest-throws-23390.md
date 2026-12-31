<!-- section: Fixed -->
- TypeScript: a throw test at a changed limit no longer closes the finding when the code after the guard can throw an error that the test accepts too, such as `new Array(9 - n)` under `toThrow("Invalid")`, or a helper of the same file passed to `map` (#23390).
