<!-- section: Fixed -->
- Python: an edit in an `async def` function no longer reads `exposed` when every
  tested call gives the same result with both versions, as
  `assert asyncio.run(limit(5)) == 5` does for `min(x, 10)` made `min(x, 20)`
  (#21438).
