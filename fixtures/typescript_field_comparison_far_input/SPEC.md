# Fixture: typescript_field_comparison_far_input

Spec: RIPR-SPEC-0246

Additional contract: RIPR-SPEC-0108; RIPR-SPEC-0246 rule 11 as amended for
#17885.

## Given

An owner returns an object literal whose `adult` field is the comparison
`age >= 18`. The change turns it into `age > 18`. The only test calls the
owner with the literal age `30` and pins the whole object exactly.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The field-construction finding is `weakly_exposed`, and the missing line
names the comparison and the input `18` that would separate the two. Both
comparisons are true for `30`, so the object is the same before and after
the change, however exact the matcher is. Found by the over-credit audit of
2026-12-09: this shape read `exposed` while the real vitest suite passes on
the code before and after the change.

The honesty corpus independently rejects promotion to `exposed`, even if
the golden report is regenerated.

## Must Not

- Read an exact assertion at an input both comparisons treat alike as a
  discriminator for the comparison edit.
- Infer a runtime mutation result from static evidence.
