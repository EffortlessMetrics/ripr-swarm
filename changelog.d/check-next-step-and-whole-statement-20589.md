<!-- section: Changed -->
- When a changed Python, TypeScript or JavaScript statement covers several lines, `ripr check` shows the lines it analyzed together, with their range, instead of only the first line such as `if (` (#21212).
- When the action line of a TypeScript or JavaScript finding names a test, `Related test` shows that same test (#21212).
- When `ripr check` could not confirm that a related test's assertion observes the change, the next line says how to settle it: undo only this change and run that test (#21212).
- A TypeScript or JavaScript `Next step` in the default `ripr check` screen no longer ends with the repair-packet sentence that the screen gives elsewhere (#20589).
