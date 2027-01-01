<!-- section: Fixed -->
- TypeScript/JavaScript: a test that only compares two results of the changed function with each other through variables (`const a = f(1); const b = f(1); expect(a).toBe(b)`) no longer reads `exposed`; it now reads like the same comparison written in one line (#23051).
