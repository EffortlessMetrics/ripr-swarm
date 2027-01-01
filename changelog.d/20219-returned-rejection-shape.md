<!-- section: Fixed -->
- TypeScript preview repair packets for a rejection check now fit the test they
  are pasted into. An `async` test keeps `await`, `return` or the bare arrow
  expression as the related assertion does, and a matcher inside `.then` or
  `waitFor` is awaited. A test callback that is not `async` is never offered an
  awaited rejection: it gets `return`, or the bare expression for an arrow
  without braces, and a `done` callback gets no complete packet. With several
  related tests, the form is read from the test the packet targets, and a packet
  that would repeat a call using another test's local names is not complete
  (#20219).
