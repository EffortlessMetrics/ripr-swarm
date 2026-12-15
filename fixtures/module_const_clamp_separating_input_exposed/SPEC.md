# Fixture: module_const_clamp_separating_input_exposed

Spec: RIPR-SPEC-0197

## Given

Issue #17347, positive control for `invisible_change_module_const_clamp`. The
same `.min(5_000)` clamp over a `BASE_MS`-based value, but the related test
also asserts `delay_ms(6)` exactly, where the value is 6400 on the baseline and
5000 on the change.

## When

The exact diff is analyzed.

## Then

Reading the constant claims nothing when an asserted input separates the
versions, so the finding keeps its `exposed` reading.

## Must Not

- Withhold credit from a test whose asserted input reaches the clamp.
- Use mutation-runtime outcome vocabulary.

## Known under-credit (#19662)

On main `d762dce5` this control reads `weakly_exposed` (assertion `weak`)
with or without the module-constant reading: the #18209 collapsing-step rule
leaves the owner pin unconfirmed because the both-versions fold does not read
`BASE_MS`. The golden records that current reading; #19662 tracks restoring
`exposed`. The module-constant reading itself still claims nothing here
(infection stays `yes`).
