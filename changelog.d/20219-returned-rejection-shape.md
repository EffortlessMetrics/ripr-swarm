<!-- section: Fixed -->
- TypeScript preview repair packets for a rejection check now fit the test they
  are pasted into. An `async` test keeps `await`, `return` or the bare arrow
  expression as the related assertion does, and a matcher inside `.then` or
  `waitFor` is awaited. A test callback that is not `async` is never offered an
  awaited rejection: it gets `return`, or the bare expression for an arrow
  without braces, and a `done` callback gets no complete packet (#20219).
