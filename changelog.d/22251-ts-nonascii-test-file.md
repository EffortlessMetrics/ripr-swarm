<!-- section: Fixed -->
- TypeScript: accented or other non-ASCII text in a test file, outside the values the test passes or expects, or Windows line endings, no longer bring back `exposed` for a test whose inputs give the same value before and after the change. A no-break space beside the name of the function or of its caller no longer hides a check that does notice the change (#22251).
