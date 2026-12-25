# Fixture: macro_argument_helper_fn_calls_owner

Spec: RIPR-SPEC-0175

## Given

`over` changed from `qty > 10` to `qty >= 10`. The integration test imports the
owner by glob and asserts on a block inside `assert_eq!` that declares an
unrelated `fn same` and passes it the owner's result (#20180).

## When

The exact diff is analyzed.

## Then

The block's function binds no name the owner call uses, so the call still
reaches `over` at the boundary input. The findings keep their `exposed` reading.

## Must Not

- Refuse an owner call only because the macro argument around it declares a
  function of another name.
