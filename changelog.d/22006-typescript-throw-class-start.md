<!-- section: Added -->
- TypeScript: changing the class of a `throw` (`RangeError` to `TypeError`)
  now starts a guided repair when the tests check only the error's message. It
  adds `toThrow(<Class>)` to the test that already makes the call. The `throw`
  must stand on a line of its own, and no comment of the file may change with
  it (#22006).
