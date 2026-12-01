# Fixture: rust_return_value_whole_function_other_branch

Spec: RIPR-SPEC-0001

Owner: analysis-fixtures

Issue: #15529

## Given

The whole function is on one line. Only the result for inputs above five
changes, from one to three. The test asserts `f(5) == 2` on both versions.

## When

`cargo xtask fixtures rust_return_value_whole_function_other_branch` checks the diff.

## Then

The sole finding names the return value `3` and reads `weakly_exposed`.

## Must Not

- Credit the assertion on the unchanged arm or ask for a boundary test.
