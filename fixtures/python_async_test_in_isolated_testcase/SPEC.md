# Fixture: python_async_test_in_isolated_testcase

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`fetch` returns 5 instead of 9 above the limit. The one test is `async def test_fetch` in a `unittest.IsolatedAsyncioTestCase`.

## When

The class awaits the test (#21844). The test passes under pytest and unittest after the edit and fails before it.

## Then

The finding is `exposed`.

## Must Not

Treat every async test method as one that never runs.
