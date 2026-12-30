<!-- section: Fixed -->
- TypeScript/JavaScript: a change inside a function attached to an exported function (`picomatch.makeRe = (input) => ...`) now has a finding, and an exact assertion on `picomatch.makeRe(..)` or on `const { makeRe } = require(..)` credits it. Before, the change was only listed as an unsupported "member-assigned function" (#20989).
