<!-- section: Fixed -->
- TypeScript tests calling a renamed member of a default-exported object now
  reach the function bound to that property. The same reading covers a local
  constant and a literal assigned onto a local function with `Object.assign`
  when their bindings can be resolved (#17493).
