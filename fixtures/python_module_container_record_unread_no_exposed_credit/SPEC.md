# Fixture: python_module_container_record_unread_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

The module-level function `tick` records into the module list `LOG`, seeded
once by `LOG = []`, and returns `hours + n`. `dump` reads the list and
`total` reaches it through `dump`. No other module imports `src.lib`,
nothing at module level calls these functions, no conftest sits above the
test, and the test imports only `tick`. The diff changes the recorded value
from `n` to `n + 1`. The only test asserts `tick(1, 2) == 3`, which pins the
result of `tick` and never reads the list.

## When

`cargo xtask fixtures python_module_container_record_unread_no_exposed_credit`

## Then

The finding is `weakly_exposed` and names `dump` and `total` as the readers
no test calls. This is the #16010 false-exposed correction for a module
container.

## Must Not

Promote the finding to `exposed` from an exact-value assertion on the result
of the recording function. The RIPR-SPEC-0108 honesty corpus independently
forbids promotion.
