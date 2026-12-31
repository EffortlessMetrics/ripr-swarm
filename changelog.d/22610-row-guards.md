<!-- section: Fixed -->

- A condition on a row value inside a TypeScript `test.each` callback now hides only the assertions it governs. An assertion that runs for every row counts again, also when the callback sets up its row with `if` or `?:`. (#22013)
