<!-- section: Changed -->
- `ripr check` no longer re-reads a TypeScript or JavaScript test file once per
  test of the changed function. One file with thousands of `it(...)` cases made
  the check grow with the cube of their number; what the file holds outside its
  test bodies is now derived once per run, with identical findings (#20787).
