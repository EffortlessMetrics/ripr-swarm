<!-- section: Added -->
- TypeScript: changing the class of a `throw` (`RangeError` to `TypeError`)
  now starts a guided repair when the tests check only the error's message. It
  adds `toThrow(<Class>)` to the test that already makes the call (#22006).
  Comment-only lines and one-line `if (<guard>) throw ...` forms are covered
  by #22153.
