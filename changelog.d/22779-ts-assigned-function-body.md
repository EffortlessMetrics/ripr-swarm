<!-- section: Fixed -->
- TypeScript preview: a changed line inside `exports.f = function (..) {`,
  `exports.f = (..) => {` or `module.exports = function (..) {` no longer reads
  `exposed` from any exact assertion on the result. It reads as the same line of
  a declared function does (#22779).
