<!-- section: Fixed -->
- A JavaScript or TypeScript test no longer earns credit for a changed file it
  never loads: `require('../lib/parse/')` beside a directory `lib/parse`, a file
  named `parse` without extension beside `parse.js`, or a replaced
  `Module._load`. (#22594)
