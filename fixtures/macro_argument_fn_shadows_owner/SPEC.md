# Fixture: macro_argument_fn_shadows_owner

Spec: RIPR-SPEC-0175

## Given

`over` changed from `qty > 10` to `qty >= 10`. The integration test imports the
owner by glob and asserts on a block inside `assert_eq!` that declares its own
`fn over` and calls it (#20180).

## When

The exact diff is analyzed.

## Then

The call in the block runs the block's own function, not the changed owner,
and the test passes on both versions. The findings do not read `exposed`.

## Must Not

- Credit a call of the owner's name when a function of that name is declared
  inside the macro argument that holds the call.
