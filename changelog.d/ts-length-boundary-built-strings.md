<!-- section: Fixed -->
- TypeScript: a test that reaches a changed `str.length` boundary with a built string (`parse('1'.repeat(100))`, a template such as `` `${'0'.repeat(99)}1` ``, a `+` of literals, or a local bound once to one of these) is now read at its real length, so the suggested boundary test clears the finding on vercel/ms `parse` (#20342).
