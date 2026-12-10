<!-- section: Fixed -->
- TypeScript: a change that replaces a condition with `true` or `false`
  (`typeof value === "string" ? ...` becoming `true ? ...`) no longer reads
  `exposed` unless a related test passes an input on the condition's other
  side; the finding names the condition and the input it needs (#13726).
- TypeScript: a default-object member credit is withheld when the test file
  binds the module through a path alias no tsconfig entry resolves, a
  package-shaped specifier naming the module, or a `require()` / `import()`
  whose argument is not one plain string, since any of these could replace
  the member first (#13750).
