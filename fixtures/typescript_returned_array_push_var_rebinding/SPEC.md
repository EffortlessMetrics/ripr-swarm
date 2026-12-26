# Fixture: typescript_returned_array_push_var_rebinding

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20484.

## Given

`build` pushes its parameter into the array it returns, after a
`for (var a of ["z"])` loop that rebinds that parameter. The edit replaces the
pushed name with `"z"`, so both versions return `["z"]`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The one side-effect finding is not `exposed`: the exact return assertion
passes on both versions.

## Must Not

- Evaluate a `var` binding with block scope.
- Treat static exposure as a runtime execution result.
