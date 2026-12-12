<!-- section: Fixed -->
- An AVA-style repair suggestion for a thrown error keeps the expected error
  type (`t.throws(() => parse(x), { instanceOf: TypeError })`) or message
  pattern (`{ message: /re/ }`), so it no longer passes when the code throws
  the wrong error. A string or other expected value keeps the original
  matcher shape rather than lose the check. The same holds for `node:assert`
  styles, where a string second argument to `assert.throws` is only the
  failure message (#17346).
