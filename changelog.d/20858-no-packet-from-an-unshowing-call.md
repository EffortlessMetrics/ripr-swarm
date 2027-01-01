<!-- section: Fixed -->
- TypeScript and JavaScript: a finding that says no tested input shows the
  change (a rounding swap on a whole number, `*` to `/` with 1, `??` to `||`
  without a falsy value, a `catch` arm no test enters) no longer hands out a
  repair packet built on a call the tests already make, which would have
  passed on both versions (#20858).
