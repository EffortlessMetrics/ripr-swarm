<!-- section: Fixed -->
- TypeScript/JavaScript: a test that checks one key of a constant object
  (`codes.B`) no longer makes a change of another key (`codes.A`) read
  `exposed` (#22719).
- TypeScript/JavaScript: a constant that is the module's whole export
  (`export default codes`, `module.exports = codes`) keeps the tests that read
  it instead of reading "no test path" (#22713).
