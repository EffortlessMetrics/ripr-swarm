# Fixture: typescript_added_guard_same_result

Spec: RIPR-SPEC-0027

Additional contract: #21930.

## Given

The test calls `f(-1)` and asserts 0. The call enters the new guard and
returns exactly what the old unconditional return produced.

## When

Analyze the insertion in `diff.patch` with the TypeScript preview adapter.

## Then

Both the guard and its separate return stay `infection_unknown`. Neither
claims an observed difference or supplies a ready repair packet.

## Must Not

An entering input alone must never count as a changed result. Neither finding may name the non-entering boundary or offer a repair packet.
