# Fixture: javascript_cjs_entry_orphaned_exports

Spec: RIPR-SPEC-0243

Additional contract: #18084.

## Given

`cli/index.js` is the package entry (`package.json` `main`). It binds
`const { Command } = require('./src/command.js')`, then writes
`module.exports = new Command();` and `exports.Command = Command;` without
rebinding `exports`. The edit changes `this._name = value` to
`this._name = value.toUpperCase()` in `Command.name`. A Jest test requires the
package (`const { Command } = require('../')`) and constructs `Command`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

After `module.exports` is replaced, the bare `exports` still points at the
original object, so `exports.Command` never reaches what `require('../')`
returns. The test's `Command` is `undefined` and `new Command()` throws on
every run, so the test cannot tell the edit apart. It is not related to
`Command.name` and the finding reads `no_static_path`.

This is the control for `javascript_cjs_entry_rebound_exports`, which adds the
`exports = module.exports = ...` rebinding and relates the same test.

## Must Not

- Read a bare `exports.NAME` written after a plain `module.exports =` as an export.
- Infer a runtime mutation result from static evidence.
