# Fixture: typescript_spy_on_later_value_faked

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22697.

## Given

`Cart.apply` in `src/cart.ts` changes from `n * 2` to `n * 3`.
The only test spies on a member held in a variable, and gives the method its
value in a later statement.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: the call runs the fake (RIPR-SPEC-0243, replaced
class methods).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

## Must Not

- Credit a call that runs a fake.
- Infer a runtime mutation result from static evidence.
