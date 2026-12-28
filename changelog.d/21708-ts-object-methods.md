<!-- section: Fixed -->
- TypeScript: a method of an exported object (`export const def = { code(a) { .. } }`, or `export default def`) is read as a function of its own. A test that checks `def.code(3)` now counts for a change inside it when the old and the new line give that call different results, where the finding read weak or "no path" before (#21708).
