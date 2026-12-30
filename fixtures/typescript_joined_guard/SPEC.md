# Fixture: typescript_joined_guard

Spec: RIPR-SPEC-0027

Additional contract: #22501.

## Given

A three-line guard becomes an inline return as its threshold moves
from 10 to 11. The test calls `f(10)` and expects 0. Both revisions
take the unchanged fall-through.

## When

Run the TypeScript preview on `diff.patch`.

## Then

Only the current predicate remains. It reads `infection_unknown`,
and the preview withholds the repair packet.

## Must Not

The old guard header must never earn independent credit for a call
that misses both guarded returns.
