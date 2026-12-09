# Fixture: python_receiver_rebound_by_tuple_target

Spec: RIPR-SPEC-0238

Governing issue: #17878.

## Given

The test binds `v = Version(5)` once by a plain assignment and then swaps it
with a `Legacy` instance through a tuple target (`v, old = old, v`). The
asserted `v.bump_pre("")` call runs `Legacy.bump_pre`; the changed
`Version.bump_pre` never runs.

## When

`cargo xtask fixtures python_receiver_rebound_by_tuple_target`

## Then

Exactly one finding, `weakly_exposed`. Native Python runs the test on the old
and the new `Version.bump_pre`; both pass.

## Must Not

Promote the finding to exposed. A local is bound once only when no tuple,
chained, starred, bracketed, annotated or `;`-separated target binds it
again. The RIPR-SPEC-0108 honesty corpus pins this negative.
