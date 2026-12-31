<!-- section: Fixed -->
- `ripr check` no longer credits a `renderHook` test in which an assertion
  line can run other code before the next read (a call in a matcher
  argument such as `expect(1).toBe((act(flush), 1))`, `|| act(flush)`,
  `await`, `new` or a template literal), or one under a runner config whose
  module mapping this text read cannot follow (a variable, an imported
  value, a spread, a built-on or member-written mapping). A comment with
  text beyond ASCII between `expect(` and `result.current` is read like any
  other comment (#23026).
