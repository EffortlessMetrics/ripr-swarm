<!-- section: Fixed -->
- TypeScript/JavaScript: a change in code that a `tap`, `tape`, `ava` or `zora` test runs only through another function no longer reads "no test path" because the test checks with `t.is(..)` or `({ same }) => same(..)`. ripr now says it cannot tell and names the test file. (#23405)
