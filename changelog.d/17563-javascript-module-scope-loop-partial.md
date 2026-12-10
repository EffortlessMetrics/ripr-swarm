<!-- section: Fixed -->
- TypeScript and JavaScript: an edit to a loop or branch that runs at module load, such as `for (let i = 0x80; i <= 0xff; i++) ALLOWED[i] = 1`, now reports that the analysis is incomplete and names the `module-scope loop or branch` it could not check. Before, it read as a complete result with no changed behavior, although a test that reads the table fails (#17563).
