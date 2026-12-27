# Fixture: python_unreached_get_default_unused_helper

Spec: RIPR-SPEC-0260

## Given

`lookup` changes the fallback of `RATE_TABLE.get(tier, 0 -> 1)` over a module-level literal dict. The only test looks up `"silver"`, a key the table holds, so the default never runs. The test module also defines `check_label`, a helper with an assertion-like name that no test calls and that does not name the table.

## When

`cargo xtask fixtures python_unreached_get_default_unused_helper`

## Then

The finding is `weakly_exposed`, not `exposed` (#19567). A helper no test calls is not setup, so it does not switch the `.get` default reading off.

## Must Not

Promote beyond the stated class. The governed RIPR-SPEC-0108 honesty corpus
independently checks this outcome.
