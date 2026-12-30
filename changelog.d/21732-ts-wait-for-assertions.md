<!-- section: Fixed -->
- `ripr check` now reads what a mock was called with, and the value of an
  imported function called afresh, when a test checks them inside an awaited
  Testing Library `waitFor(() => { expect(..) })` or Vitest `vi.waitFor(..)`.
  An edit such a test catches no longer reads as partly noticed with advice to
  add the assertion the test already has. A `waitFor` the test does not await,
  a conditional check, a `.not` check, a call count and a value the test
  already holds (`result.current.status`) still earn no credit (#21732).
