# Fixture: mutex_write_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #23301

## Given

`Meter::record` changes `*self.reading.lock().unwrap() = steps * 2;` to `steps + 2`.
The test records 2 and asserts what the mutex holds. Both versions leave 4
in the mutex, so the test passes on both.

## When

`cargo xtask fixtures mutex_write_agreeing` runs the public diff producer.

## Then

Exactly one call-deletion finding, `weakly_exposed`: `lock()` gives the write that family.
RIPR-SPEC-0108 independently pins the class and the finding count.

## Must Not

Credit a changed write behind a mutex from an exact assertion on a value that both
versions leave the same, or drop the finding.
