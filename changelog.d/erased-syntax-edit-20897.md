<!-- section: Fixed -->
- A TypeScript edit that only changes syntax the compiler drops, such as `x!`,
  `as T`, `satisfies T` or explicit type arguments, no longer gets a finding,
  since the JavaScript is the same and no test can notice it (#20897).
