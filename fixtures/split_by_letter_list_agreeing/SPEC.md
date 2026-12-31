# Fixture: split_by_letter_list_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22140

## Given

`words` splits at `_` as well now: `text.split('-')` became `text.split(['-', '_'])`. The test splits `"a-b"`, which gives the same two words on both versions.

## When

`cargo xtask fixtures split_by_letter_list_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the exact comparison. No test tries an underscore, the only input the two versions differ on.
