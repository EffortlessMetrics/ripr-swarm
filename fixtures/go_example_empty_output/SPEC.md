# Fixture: go_example_empty_output

Spec: RIPR-SPEC-0414

## Given

Both Go examples print the return value of `Message()`. Only
`ExampleMessage_empty` ends in an explicit empty `// Output:` comment.
Go registers it with an empty expected string. `ExampleMessage_documented`
has the same call but no directive, so Go compiles it without registering
it for execution. The change from `"ready"` to `""` makes the registered
example's empty-output check distinguish the two versions.

## When

Run `cargo xtask fixtures go_example_empty_output` for the ordinary CLI and
`cargo test -p ripr --test go_owner_contract example_empty_output` for the
source answer key. Both checks work without a Go toolchain.

## Then

The default CLI reports one unsupported changed Go file and incomplete
analysis. The two source rows pin the example declarations. An empty
expected string records the explicit directive and a null records absence.

## Must Not

Grant an output oracle to the example with no directive. Removing the
explicit directive and repinning the input must invalidate its answer key.
Copying the directive from its sibling must also fail.
