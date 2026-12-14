<!-- section: Fixed -->
- TypeScript: a change that replaces a side-effect-free condition with `true`
  or `false` in a test position (a conditional test, an `if` or `while` test,
  a `!` operand, or a boolean-position `&&` / `||` operand, as in
  `typeof value === "string" ? ...` becoming `true ? ...`) no longer reads
  `exposed` unless a related test on a returned expression passes a literal
  input that makes the two versions differ; the finding names the condition
  and the input it needs. Value-position `&&` / `||` operands and conditions
  with a call, increment, `new`, `await`, `yield` or `delete` are not read,
  and neither is a getter owner, which the query getter reader handles
  (#13726).
- TypeScript: a default-object member credit is withheld when the test file
  binds the module through a path alias no tsconfig entry resolves, a
  package-shaped specifier naming the module, or a `require()` / `import()`
  whose argument is not one plain string, since any of these could replace
  the member first (#13750).
