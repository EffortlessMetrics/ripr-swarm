# Fixture: rust_match_arm_renamed_assertion_crate

Spec: RIPR-SPEC-0197

Issue: #5429

## Given

The manifest renames another package onto the `pretty_assertions` name
(`pretty_assertions = { package = "fake-assertions", path = "../fake" }`),
and the integration test imports `pretty_assertions::assert_eq` to pin the
changed match arm `1 => 10` with `assert_eq!(probe::m(1), 10)`. Nothing
shows that the renamed package's `assert_eq!` compares its arguments.

## When

Run `cargo xtask fixtures rust_match_arm_renamed_assertion_crate`.

## Then

The match-arm reading asks the same drop-in question as the return-value
reading: the macro binding is unsettled, so the changed arm reads
`static_unknown` rather than `exposed`.

## Must Not

- Read `exposed` or `weakly_exposed` for the changed arm through an
  `assert_eq!` that a renamed dependency may supply.
