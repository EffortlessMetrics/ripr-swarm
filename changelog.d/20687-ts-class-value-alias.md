<!-- section: Fixed -->
- TypeScript: a class published under another export name through a value alias
  (`export const Box = BoxImpl`, `export { BoxImpl as Box }`, or either one as
  the default export) is now linked to the tests that import that name and
  construct or call it, and `export const of = BoxImpl.of` counts as the static
  factory it names. Before, those methods read `no_static_path` although tests
  exercised them. A listed or default alias of a function is now followed
  through a re-export barrel too. A `let` alias, a call or conditional initializer and a
  rebound, shadowed or mocked name stay unrelated, and a direct alias import
  earns no new link when a module replaces a member through the alias
  (`(Box as any).of = ..`, `Box.prototype.double = ..`,
  `Object.assign(Box, ..)`) (#20687).
