# Fixture: python_async_test_in_plain_testcase

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`fetch` returns 5 instead of 9 above the limit. The one test is `async def test_fetch` in a `unittest.TestCase`.

## When

`TestCase` does not await the coroutine the method returns, so its body never starts (#21844). The test passes under pytest and unittest before and after the edit.

## Then

The finding is `weakly_exposed`, says that the test never runs, and names `unittest.IsolatedAsyncioTestCase`.

## Must Not

Credit an assertion in a body that never runs.
