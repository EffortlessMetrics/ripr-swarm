<!-- section: Fixed -->
- JavaScript and TypeScript: when a comparison changes and a related test
  compares against a variable, the Safe next action no longer tells you only
  to replace that expected value with a literal. It now says that this helps
  when the test's input is at the changed boundary, and otherwise to add a
  test input at that boundary. The old line could send you to rewrite an
  unrelated identity check such as `expect(pick(items, 'a')).toBe(items.a)`
  (#17780).
