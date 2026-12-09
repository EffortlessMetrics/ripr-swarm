<!-- section: Fixed -->
- The TypeScript note for a change inside a guard no related test input
  enters now says no related test input is statically seen to enter the
  guard, and the `catch`-arm note says no related test is seen to make the
  catch arm run, instead of claiming the line never runs under the tests,
  which ripr does not execute (#17342).
