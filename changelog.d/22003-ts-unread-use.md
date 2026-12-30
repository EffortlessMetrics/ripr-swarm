<!-- section: Fixed -->
- TypeScript preview: a correct `exposed` is no longer lost when a direct test
  cannot tell the versions apart and another test may, because it reaches the
  function through a named caller, a wrapper in the test file, a hook or a check
  ripr did not judge (#22003, #21797, #21799).
