<!-- section: Fixed -->
- TypeScript and JavaScript: after an edit to a thrown error, the editor and `ripr explain` no longer point at a "should not throw" test when another related test checks that the error is thrown. Checks written with `.not` also show it: `expect(...).not.toThrow()` was shown as `expect(...).toThrow()` (#21976).
