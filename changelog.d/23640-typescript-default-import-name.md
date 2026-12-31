<!-- section: Fixed -->
- TypeScript/JavaScript: an exact test at the changed boundary now counts when it takes the default export under another name (`import mm from "../src/pick"`, `const mm = require("..")`). It read `weakly_exposed`, while the same test with the function's own name read `exposed`. (#23640)
