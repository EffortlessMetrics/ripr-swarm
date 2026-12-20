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

## Owner pin (#19662)

The #17872 collapsing-step rule leaves an owner pin unconfirmed when a
`.min(..)` encloses the change and the both-versions fold cannot evaluate the
owner. The owner pin now builds that comparison with `BASE_MS` read as its
literal, under the same refusals as the invisible-change reading, and
evaluates `delay_ms(6)` on both versions (6400 and 5000), so the pin is
confirmed. That comparison credits only a call it evaluates as separating:
see `module_const_clamp_other_caller_equal_input` and
`module_const_clamp_variable_argument_unpinned`.
