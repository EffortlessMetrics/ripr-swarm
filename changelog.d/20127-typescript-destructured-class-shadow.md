<!-- section: Fixed -->
- TypeScript: a test that destructures its own class or factory over the
  imported one (`const { Cart } = { Cart: FakeCart }`) no longer counts as a
  test of the imported class's instance methods, getters or constructor.
  Loading the class again in the test body, with
  `const { Cart } = await import("../src/cart")`, `vi.importActual` or
  `jest.requireActual`, keeps its credit (#20127).
