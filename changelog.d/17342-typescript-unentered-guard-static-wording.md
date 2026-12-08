<!-- section: Fixed -->
- The TypeScript note for a change inside a guard or `catch` arm no related
  test enters now says no related test statically reaches the changed line,
  instead of claiming the line never runs under the tests, which ripr does
  not execute (#17342).
