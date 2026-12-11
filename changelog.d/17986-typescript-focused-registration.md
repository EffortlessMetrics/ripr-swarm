<!-- section: Fixed -->
- TypeScript/JavaScript: a test the runner skips because another registration of its file is focused (`it.only`, `describe.only`) no longer reads `exposed`; the finding reads `static_unknown` and says the runner skips the file's other tests. The focused test, tests inside a focused suite and `node:test` files keep their reading (#17986).
