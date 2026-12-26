# Fixture: typescript_labeled_if_guard_unentered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152 case 4.

## Given

The changed line is the `return "VIP";` arm of the labeled first-level
`out: if (vip)` of `tier(p, vip)`. The only related test calls
`tier(5, false)` and `tier(6, false)` and asserts the exact fall-through
values. (The issue's `it.each` spelling of the same rows also needs the
table-row call reading of the in-flight #20151; this fixture pins the
labeled head itself with direct calls.)

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: no related test call enters the labeled
guard, so the changed line never runs under the tests. The unentered-guard
reader (#8569) reads a `label:` before an `if` head as part of the statement,
not as part of the guard.

Separate executed evidence (not a ripr claim): the test passes with
`return "vip";` and with `return "VIP";` by construction, because no call
passes a truthy `vip`.

## Must Not

- Promote the exact assertions on the fall-through rows into credit for the
  labeled arm.
- Infer a runtime mutation result from static evidence.
