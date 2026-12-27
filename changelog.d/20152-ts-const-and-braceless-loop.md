<!-- section: Fixed -->
- TypeScript unentered-guard analysis no longer credits a `for...of` body
  when the only test passes an empty array held in a `const`, or when the
  loop is the one statement of a braceless `if` the test never enters (#20152).
