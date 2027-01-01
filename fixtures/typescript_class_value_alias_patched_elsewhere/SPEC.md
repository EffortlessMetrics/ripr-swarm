# Fixture: typescript_class_value_alias_patched_elsewhere

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20687.

## Given

The changed line turns `return this.v * 3;` into `return this.v * 5;` in
`BoxImpl.double`, published as `export const Box = BoxImpl;`. The test calls
`new Box(2).double()` and expects `6`, and a module the test loads replaces `double` through the alias:
`const P = Box.prototype; P.double = () => 6;`

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `no_static_path` finding. The test runs the replacement, so it passes on
both versions.

## Must Not

- Relate the test through the alias or read the change as `exposed`.
- Infer a runtime mutation result from static evidence.
