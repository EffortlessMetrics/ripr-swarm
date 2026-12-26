<!-- section: Fixed -->
- TypeScript: a changed line under a guard inside an arrow method of a returned object (`return { match: (v) => { if (v.size === 0) { .. } } }`) no longer reads `exposed` when every test call of that method leaves the guard untaken and no other module names or imports the owner (#21649).
