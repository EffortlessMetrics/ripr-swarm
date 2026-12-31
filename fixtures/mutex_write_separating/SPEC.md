# Fixture: mutex_write_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23301

## Given

`Meter::record` changes `*self.reading.lock().unwrap() = steps * 2;` to `steps + 2`.
The test records 3 and asserts what the mutex holds. The old version leaves
6 in the mutex and the new one 5, so the test fails on the old version.

## When

`cargo xtask fixtures mutex_write_separating` runs the public diff producer.

## Then

Exactly one call-deletion finding, `exposed`: `lock()` gives the write that family.
RIPR-SPEC-0108 independently pins the class and the finding count.

## Must Not

Withhold the credit of an assertion on a value the versions leave different.
