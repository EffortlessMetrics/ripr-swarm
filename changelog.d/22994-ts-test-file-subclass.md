<!-- section: Fixed -->
- TypeScript: a changed method that a test calls on its own subclass (`class TestCart extends Cart {}` in the test file, `new TestCart()` in the test) no longer reads `no_static_path`. It reads `static_unknown` and names the test; it earns no credit. A subclass that overrides the method still gives no path (#22994).
