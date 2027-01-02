<!-- section: Fixed -->
- JavaScript: an entry file that picks its implementation when it loads (`if (..) module.exports = require('./browser.js'); else module.exports = require('./node.js')`, a ternary, or a `try` with a fallback) no longer hides the tests of both files. ripr names the test and says it cannot tell, instead of "no test path". (#23599)
