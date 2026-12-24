<!-- section: Fixed -->
- An AVA-style repair suggestion for a thrown error keeps the expected error
  type (`t.throws(() => parse(x), { instanceOf: TypeError })`) or message
  pattern (`{ message: /re/ }`), so it no longer passes when the code throws
  the wrong error. A string or other expected value keeps the original
  matcher shape rather than lose the check. For `node:assert` styles, an
  expected value that may be a string at run time (`'a' + b`, a variable)
  also keeps the original shape, because `assert.throws` reads a string there
  as its failure message (#17346).
