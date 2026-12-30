# Fixture: typescript_reflowed_guard

Spec: RIPR-SPEC-0027

Additional contract: #22501.

## Given

The guard moves from `v > 10` to `v > 11` and gains braces.
The test checks `f(12)`, which returns 1 in both versions.

## When

Run the TypeScript preview on `diff.patch`.

## Then

The current comparison is the one finding. It asks for `v == 11`,
where the old function returns 1 and the new function returns 0.
The assertion shape leaves the expected value open.

## Must Not

Moving `return 1;` onto a line of its own must never give the test
independent credit for noticing the change.
