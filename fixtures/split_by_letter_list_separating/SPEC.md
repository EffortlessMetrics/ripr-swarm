# Fixture: split_by_letter_list_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22140

## Given

`words` splits at `_` as well now: `text.split('-')` became `text.split(['-', '_'])`. The test splits `"a_b"`, which gave one word on the old version.

## When

`cargo xtask fixtures split_by_letter_list_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: this test fails on the old version.
