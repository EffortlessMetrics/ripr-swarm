# Fixture: invisible_change_enum_cast_clamp

Spec: RIPR-SPEC-0197

## Given

Issue #17347, the shape found on the `log` crate. `LevelFilter::to_level`
returns `Level::from_usize(*self as usize)`, and the diff changes it to
`Level::from_usize((*self as usize).min(4))`. `LevelFilter` is a fieldless
enum whose variants `Off` to `Trace` have the discriminants 0 to 5. The
related test asserts `to_level` exactly on `Error`, `Off` and `Debug`. Their
discriminants are 1, 0 and 4, where `.min(4)` changes nothing, so
`from_usize` receives the same argument on both versions and the test passes
on each.

## When

The exact diff is analyzed.

## Then

The return-value finding is not `exposed`. The receiver is used only as its
discriminant, each asserted call names its variant, and the enum's
declaration gives each variant's discriminant; the asserted variants reach no
difference, and the finding stays `weakly_exposed`.

## Must Not

- Promote the change to `exposed` because the owner reads its receiver
  through a cast the fold does not read.
- Use mutation-runtime outcome vocabulary.
