<!-- section: Changed -->
- `ripr explain` no longer names the same tests twice. Tests already listed under `Evidence` are counted by verdict under `Why this verdict`, a reason shared by neighbouring tests is written out once, and source values print one row per test file instead of one row per value. `check --format human-full` and JSON are unchanged (#20589).
- `ripr pilot` no longer prints the internal line `assertion: not_applicable` when it has no test to draft, and it says which of the two near-identical baseline commands runs after the test is added (#20589).
