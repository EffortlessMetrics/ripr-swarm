<!-- section: Fixed -->
- TypeScript/JavaScript: a test that binds the changed function's result to a local (`const result = f(); expect(result).toBe(..)`) no longer reads as observing a changed side effect inside `f`. It now reads `weakly_exposed`, the same as `expect(f()).toBe(..)`, instead of `exposed` with "no repair to make" (#17392).
