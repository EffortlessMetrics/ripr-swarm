<!-- section: Fixed -->
- An AVA-style repair suggestion for a thrown error keeps the expected error
  type (`t.throws(() => parse(x), { instanceOf: TypeError })`) or message
  pattern (`{ message: /re/ }`), so it no longer passes when the code throws
  the wrong error. A string or other expected value keeps the original
  matcher shape rather than lose the check (#17346).
