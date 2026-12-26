# Fixture: typescript_commonjs_factory_block_rebinding

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20493.

## Given

A CommonJS module declares a factory `box` that returns `new Box(v)`, then
declares another `function box` inside a block, and exports `box`. In a
sloppy script the block function rebinds `box` (Annex B.3.3), so the test's
`require()` receives the block's function. The edit changes the return value
of `Box.toJSON`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `no_static_path`: the factory relation is not formed, because
the exported name has a second declaration spelling. The test passes on both
versions, so reading it as `exposed` would be false.

The integration tests in `typescript_default_export_factory.rs` supply the
controls: the same module without the block function relates the test.

## Must Not

- Credit `Box.toJSON` through a factory name the module may have rebound.
- Infer a runtime mutation result from static evidence.
