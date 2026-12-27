<!-- section: Fixed -->
- An AVA-style repair suggestion for a thrown error keeps the expected error
  type (`t.throws(() => parse(x), { instanceOf: TypeError })`) or message
  pattern (`{ message: /re/ }`), so it no longer passes when the code throws
  the wrong error. When the test already passes a function, the suggestion
  passes it unchanged instead of wrapping it in a second one, which never
  throws. A string or other expected value keeps the original matcher shape
  rather than lose the check. For `node:assert` styles, a message pattern is
  written as `{ message: /re/ }`, and an expected value that may be a string
  at run time (`'a' + b`, a variable, an all-capitals constant) also keeps the
  original shape, because `assert.throws` reads a string there as its failure
  message (#17346).
- A TypeScript repair suggestion for a test that waits for a rejection now
  waits too: `await t.throwsAsync(...)` for AVA, `await assert.rejects(...)`
  for `node:assert`. It used to print the synchronous form, which always fails
  on a promise. A Jest or Vitest `.rejects` equality check gets
  `await expect(...).rejects.toThrow(...)`; a bare `.rejects.toThrow()` still
  gets the synchronous form (#17346).
