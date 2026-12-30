<!-- section: Fixed -->
- When a new Python condition such as `if n <= 5:` wraps existing code,
  ripr now asks for assertions at the bound and on the side that skips
  that code. Testing only `n == 5` used to clear the finding even when
  the test passed on both versions (#22074).
