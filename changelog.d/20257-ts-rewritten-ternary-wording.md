<!-- section: Fixed -->
- TypeScript: a conditional rewritten as a guard plus a return (`return m ? m[1] : undefined;` to `if (!m || ..) { return undefined; } return m[1];`) is no longer reported as "collapses the conditional to its true-branch arm" with advice to enter a removed arm. The line keeps its withheld credit and says the diff also changes other lines in the file (#20257).
