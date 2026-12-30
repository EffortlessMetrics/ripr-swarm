<!-- section: Fixed -->
- TypeScript preview: a test that fakes a method through `spyOn` under another
  name (`const { spyOn } = vi`, `const watch = vi.spyOn`, `(vi.spyOn)(..)`), or
  gives the value apart from a spy whose member is a variable, no longer reads
  `exposed`. The same forms on `console` keep the credit of a real check (#22697).
