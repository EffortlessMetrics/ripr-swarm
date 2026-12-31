<!-- section: Fixed -->
- `ripr check` now credits a React hook test that reads the hook's return value
  the Testing Library way, `const { result } = renderHook(() => useThing(1));
  expect(result.current.label).toBe('yes')`, as it credits the direct call. An
  edit to what the hook returns no longer reads as partly noticed with advice
  to add the assertion the test already has. A `renderHook` that a project
  module exports, a callback with parameters and a rebound result keep their
  earlier reading (#21694).
