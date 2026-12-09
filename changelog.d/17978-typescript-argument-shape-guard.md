<!-- section: Fixed -->
- `ripr check` no longer reads `exposed` for a TypeScript or JavaScript change inside a guard on `param.length` or on `param === null`, `param == undefined` or `!param` when every related test call passes a text, array or object literal that leaves that guard unmet (#17978).
