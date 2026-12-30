<!-- section: Fixed -->
- TypeScript: an exact check inside Angular's `fakeAsync(..)` or `waitForAsync(..)` now earns the same credit as in a plain test. A test at the changed boundary read as weak, and RIPR asked for a test that exists (#22426).
