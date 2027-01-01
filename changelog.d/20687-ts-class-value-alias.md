<!-- section: Fixed -->
- TypeScript: a class published under another export name through a value alias
  (`export const Box = BoxImpl`, `export { BoxImpl as Box }`, or either one as
  the default export) is now linked to the tests that import that name and
  construct or call it, and `export const of = BoxImpl.of` counts as the static
  factory it names. Before, those methods read `no_static_path` although tests
  exercised them. A `let` alias, a call or conditional initializer and a
  rebound, shadowed or mocked name stay unrelated, and a direct alias import
  earns no new link when a module assigns or deletes a member through the
  alias (`(Box as any).of = ..`, `Box.prototype.double = ..`), calls
  `Object.assign(Box, ..)` or a sibling, or spies on or stubs it
  (`vi.spyOn(Box, 'twice')`). A write through an import ripr cannot trace (a
  bundler alias such as `@box`) is judged by name, and a loaded test helper is
  read even when it registers tests. Other ways of writing through the alias are not
  seen and can read `exposed`, as they do for a plain class export; see
  RIPR-SPEC-0243 (#20687).
