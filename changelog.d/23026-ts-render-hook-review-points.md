<!-- section: Fixed -->
- `ripr check` no longer credits a `renderHook` test whose matcher argument
  makes a call (`expect(1).toBe((act(flush), 1))` can change the hook before
  the next read), or one under a runner config whose module mapping is a
  variable, an imported value or a spread. A comment with text beyond ASCII
  between `expect(` and `result.current` no longer costs the test its credit
  (#23026).
