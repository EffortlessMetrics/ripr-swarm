<!-- section: Fixed -->
- The TypeScript literal and comment masker no longer loses its place on a quoted member key after a modifier word (`async 'k'() {}`) or a regex literal after an `if`/`while`/`for` head (`if (a) /x/.test(s)`). Division after other `)` is unchanged (#16244).
