<!-- section: Fixed -->
- `ripr check` now reads the assertions inside an awaited Testing Library
  `waitFor(() => { expect(..) })` or Vitest `vi.waitFor(..)`, the way most
  async component and hook tests assert. An edit those tests catch no longer
  reads as partly noticed with advice to add the assertion the test already
  has. A `waitFor` the test does not await, a conditional check, a `.not`
  check and a call count inside the callback still earn no credit (#21732).
