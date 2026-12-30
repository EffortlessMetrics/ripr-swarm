<!-- section: Fixed -->
- TypeScript preview: a test of a static method is no longer credited when the
  method was replaced before the call by another module the test loads
  (`Cart.total = ...`), by a Vitest or Jest setup file, or with
  `Reflect.set(Cart, "total", ...)`. The test then runs the replacement, so it
  passes on both versions (#22263).
