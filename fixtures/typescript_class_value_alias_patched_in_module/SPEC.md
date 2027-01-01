# Fixture: typescript_class_value_alias_patched_in_module

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20687.

## Given

The changed line turns `return this.v * 3;` into `return this.v * 5;` in
`BoxImpl.double`, published as `export const Box = BoxImpl;`. The test calls
`new Box(2).double()` and expects `6`, and the module replaces `double` through the alias, behind a cast:
`(Box as any).prototype.double = () => 6;`

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `no_static_path` finding. The test runs the replacement, so it passes on
both versions.

## Must Not

- Relate the test through the alias or read the change as `exposed`.
- Infer a runtime mutation result from static evidence.
