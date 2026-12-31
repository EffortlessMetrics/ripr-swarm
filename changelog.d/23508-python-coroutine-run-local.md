<!-- section: Fixed -->
- Python: `got = asyncio.run(fetch(1))` followed by `assert got == ..` is
  credited like the one-line form, and so are `loop.run_until_complete(..)` and
  a `run` imported from `asyncio` (#23508).
