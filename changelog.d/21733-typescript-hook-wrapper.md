<!-- section: Fixed -->
- TypeScript: for a change inside an inline React hook callback or initializer, `ripr check` now suggests exercising the returned function, render or reducer instead of reporting the wrapper itself as a missing import graph. A render alone no longer counts as observing a statement inside a `useCallback` block. A separate imported call still carries its own limit (#21733).
