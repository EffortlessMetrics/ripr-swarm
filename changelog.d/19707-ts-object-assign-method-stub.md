<!-- section: Fixed -->
- TypeScript: a test that replaces a method with `Object.assign(service, {
  getHello: ... })` (or assigns a stub object that names no member) no
  longer credits the original method's changed body as noticed; the call
  runs the stub. `Object.assign({}, ...)` and an assign of other members
  keep the relation (#19707).
