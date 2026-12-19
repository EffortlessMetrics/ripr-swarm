# Fixture: python_local_receiver_other_branch_weak

Spec: RIPR-SPEC-0108

Additional contract: #17495; #17412 (real-repo honesty pairs, batch 2).

## Given

The same edit. The test calls the method with a non-empty token,
`v.bump_pre("rc") == Version(5, "rc.1")`, so it takes the other branch and
never sees the changed literal.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: the test reaches the method on an input that
skips the changed branch. Crediting same-class comparisons for #17495 must not
promote this case.

The honesty corpus holds this as a `must_stay_weakly_exposed` control. Its
paired fixture `python_local_receiver_field_literal_exposed` is the other half
of the case.

The finding carries one direct-aligned Python repair card naming the guarding
arm `token == ""` that every strong call leaves (row in
`gap_decision_ledger/tests/python_repair_card_inventory.rs`).

## Must Not

- Promote the finding for a test whose input takes the other branch.
- Infer a runtime mutation result from static evidence.
