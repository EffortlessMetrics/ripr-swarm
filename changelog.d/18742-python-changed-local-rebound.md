<!-- section: Fixed -->
- A Python change to a local that the function overwrites before anything reads it (`code = 20` to `code = 21`, then `code = 7`) no longer reads `exposed` because a test asserts on the function's result. Both versions return the same value, so the finding is now `weakly_exposed` (#18742).
