# Fixture: python_assertion_helper_method_rebinding

Spec: RIPR-SPEC-0238

## Given

A same-file helper whose method rebinding permits a deleted-write mutant to survive.

## When

The expanded counter update changes to `+=`.

## Then

The finding is `static_unknown` with the `mocked_module` limit, with one finding
retained: the test assigns `ignore` over `stats.record_write`, so it never runs
the changed method (#17969). Before #17969 it read `weakly_exposed`.

## Must Not

Credit a replaced receiver, modified effect or expected value copied from the effect. The RIPR-SPEC-0108 honesty corpus independently checks the JSON and human class.
