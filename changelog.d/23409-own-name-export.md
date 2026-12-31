<!-- section: Fixed -->
- JavaScript: a function that a module exports both whole and under its own name (`module.exports = parse; module.exports.parse = parse`) is found by tests that call it either way. ripr said "no test path" for tests that call `require("x").parse(..)`, as in secure-json-parse and the fastify plugins. (#23409)
