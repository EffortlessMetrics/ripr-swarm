<!-- section: Fixed -->
- Python no longer credits an `async def` or yielding test method in a plain `unittest.TestCase`: its body never runs. The finding says so and names `unittest.IsolatedAsyncioTestCase` (#21844).
