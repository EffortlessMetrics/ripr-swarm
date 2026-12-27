<!-- section: Fixed -->
- TypeScript preview: a correct `exposed` is no longer lost when a direct test
  cannot tell the versions apart and another test can, but reaches the function
  through a caller, a wrapper in the test file, a hook or a check that throws
  (#22003, #21797, #21799).
