<!-- section: Fixed -->
- TypeScript and JavaScript: tests registered in a loop over a table declared with `let` or `var` are read like those over a `const` table, as long as the file never writes the name again. Older Mocha suites, which declare their fixtures with `var`, read `static_unknown` on changes they test (#22658).
