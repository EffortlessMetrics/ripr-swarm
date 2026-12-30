<!-- section: Fixed -->
- A JavaScript or TypeScript error check whose callback is bound on the test's
  opening line (`it('...', () => { const bad = () => parse(''); ...`) again
  reaches the edited function when the binding is read (#19535).
- When the payload pins the change but its callback runs only other imported
  functions, the preview names that mismatch and asks to assert the thrown
  error of a call of the edited function instead of reusing broad-error
  second-argument advice (#19535).
- A callback local that the test assigns again no longer credits the edited
  function through its first value (#19535).
