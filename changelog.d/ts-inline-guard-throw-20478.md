<!-- section: Fixed -->
- TypeScript and JavaScript preview now reads an edit to the error thrown by a one-line guard such as `if (id === "x") throw new Error("no");` through the braced spelling, so a test that enters the guard and pins the changed message can read `exposed`, and a test whose call never enters the guard is reported as such (#20478). The one-line form is deliberately stricter than the braced form. It reads `exposed` only when all of these hold:
  - both throws are `throw [new] X("...")` with one string literal, `X` is `Error`, `TypeError`, `RangeError`, `SyntaxError`, `ReferenceError`, `EvalError` or `URIError` and neither the module nor the test file rebinds it, exactly one of message and class changes, and the module does not use `module` or `exports`;
  - the owner is a plain function or block-bodied arrow with plain identifier parameters, and nothing before the guard can call, catch or throw;
  - every condition up to and including the guard is built only from forms that cannot throw for the test's literal arguments;
  - one exact error assertion calls the owner with literals that enter the guard, and that same assertion passes on exactly one of the old and new errors.
- A comment that names a TypeScript or JavaScript function no longer stops the preview from reporting that no related test call enters the guard around a change (#20478).
