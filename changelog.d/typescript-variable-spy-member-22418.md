<!-- section: Fixed -->
- TypeScript preview: a test that fakes a method through `vi.spyOn(receiver, name)`
  when `name` is a variable (often in a loop) no longer reads `exposed` when the
  spy may replace any member of the receiver; spies on unrelated objects such as
  `console` and call-through-only variable-name spies still keep credit. Files
  with a live `Object.getOwnPropertyDescriptor` call still disable harmless-spy
  analysis, including `Object["getOwnPropertyDescriptor"]` (#22418).
