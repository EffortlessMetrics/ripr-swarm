# Fixture: invisible_change_call_wrapped_clamp

Spec: RIPR-SPEC-0197

## Given

Issue #17347. `to_level` returns `level(n)`, and the diff changes it to
`level(n.min(4))`, where `level` is another function of the crate. The
related test asserts `to_level(1)` and `to_level(3)` exactly. At both inputs
`n.min(4)` equals `n`, so `level` receives the same argument on both versions
and the test passes on each.

## When

The exact diff is analyzed.

## Then

The return-value finding is not `exposed`. Both versions are one call of the
same function around one argument, so equal arguments give equal results; the
asserted inputs reach no difference, and the finding stays `weakly_exposed`.

## Must Not

- Promote the change to `exposed` because the changed value is passed through
  a function the fold does not read.
- Use mutation-runtime outcome vocabulary.
