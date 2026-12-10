# Fixture: enum_cast_clamp_separating_variant_exposed

Spec: RIPR-SPEC-0197

## Given

Issue #17347, the positive control for `invisible_change_enum_cast_clamp`.
The same owner and the same diff: `Level::from_usize(*self as usize)` becomes
`Level::from_usize((*self as usize).min(4))`. The related test also asserts
`LevelFilter::Trace.to_level()`, whose discriminant 5 is past the clamp: the
changed owner passes 4 where the baseline passed 5. The assertion pins the
changed owner's `Some(Level::Debug)`; the baseline returns
`Some(Level::Trace)` there, so the test tells the two versions apart.

## When

The exact diff is analyzed.

## Then

The return-value finding keeps `exposed`. One asserted variant reaches a
difference, so the enum-cast reading does not withhold the credit the exact
assertion already has.

## Must Not

- Lower the finding because other asserted variants agree on both versions.
- Use mutation-runtime outcome vocabulary.
