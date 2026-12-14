<!-- section: Fixed -->
- A changed default parameter on a JavaScript `module.exports = function f(...) {`
  or `exports.f = (...) => {` line no longer reads `exposed` when every related
  test passes that argument. The line was read as a field write, so an exact
  assertion was credited although the default never runs; it now reads like
  the same function declared with `function f(...)` (#17788).
