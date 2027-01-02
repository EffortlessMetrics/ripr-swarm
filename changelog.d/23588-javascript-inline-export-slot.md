<!-- section: Fixed -->
- JavaScript: a test that calls `utils.f(..)` reaches `exports.f = function ..` again when the file also has another top-level declaration, such as `var etag = require('etag')`. Every change in such a function read "no test path", as in express. (#23588)
