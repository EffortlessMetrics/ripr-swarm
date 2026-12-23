# Fixture: javascript_cjs_entry_rebound_exports

Spec: RIPR-SPEC-0243

Additional contract: #18084.

## Given

`cli/index.js` is the package entry (`package.json` `main`). It binds
`const { Command } = require('./src/command.js')`, then writes
`exports = module.exports = new Command();` and `exports.Command = Command;`,
the commander entry shape. The edit changes `this._name = value` to
`this._name = value.toUpperCase()` in `Command.name`. A Jest test requires the
package (`const { Command } = require('../')`), constructs `Command`, sets the
name to `'foo'` and pins `expect(program.name()).toBe('foo')`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The chained write points the bare `exports` at the new whole export, so
`exports.Command` is a property of what `require('../')` returns, and the
test's `Command` is the class in `src/command.js`. The test relates to
`Command.name` through the entry and its exact assertion observes the stored
name, so the finding reads `exposed`.

The sibling fixture `javascript_cjs_entry_orphaned_exports` pins the plain
`module.exports = new Command();` form, where the bare `exports.Command`
write lands on the orphaned object and the test stays unrelated. The adapter
tests in `tests/commonjs_entry_alias_tests.rs` cover `exports = module.exports
= {}`, `Object.assign(<value>, { Command })`, a whole-module
`module.exports = require(...)` and the controls that stay unlinked.

## Must Not

- Relate a test through an entry that does not export the class by that name.
- Read a bare `exports.NAME` written after a plain `module.exports =` as an export.
- Infer a runtime mutation result from static evidence.
