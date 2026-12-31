<!-- section: Fixed -->
- TypeScript/JavaScript: a changed value inside `export default { ... }` or
  `module.exports = { ... }` gets a finding instead of "no changed line is
  behavior ripr checks" (#22714).
- TypeScript/JavaScript: a test that only calls an object's self-contained
  function (`codes.add(1)`) no longer makes a change of another key read
  `exposed` (#22714).
