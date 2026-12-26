# Fixture: typescript_added_guard_strict_bound

Spec: RIPR-SPEC-0027

Additional contract: #21930.

## Given

The test checks `f(100)` against `200`. Only inputs above 100 enter the new
guard. At 100 both versions double the input.

## When

Analyze the insertion in `diff.patch` with the TypeScript preview adapter.

## Then

The predicate stays `weakly_exposed`. The missing check names `v == 101`,
which changes the result from 202 to 0.

## Must Not

The check at 100 must never count as entering the guard. The packet must neither suggest 100 nor fill in the expected return value.
