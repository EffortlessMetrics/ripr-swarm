<!-- section: Fixed -->
- TypeScript: a test that binds a changed method's result to a local
  (`const r = c.apply(..)`, `new Cart().apply(..)`, `makeCart().apply(..)`, or a
  chain such as `match(x).with(..).exhaustive()`), or returns it from a
  test-local wrapper (`const f = (x) => match(x).with(..).run(); expect(f(1))`),
  no longer reads as observing a changed side effect inside the method. It now
  reads `weakly_exposed`, the same as `expect(c.apply(..))`, instead of
  `exposed`. Asserting the side-channel object itself (`expect(c.items)`) keeps
  its credit (#18404).
