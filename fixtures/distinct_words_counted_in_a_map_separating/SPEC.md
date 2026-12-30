# Fixture: distinct_words_counted_in_a_map_separating

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22920

## Given

`padded` adds now: `counts.len() * 2` became `counts.len() + 2`. The loop above it counts words in a `HashMap`. The test passes one word, which gave 2 and gives 3.

## When

`cargo xtask fixtures distinct_words_counted_in_a_map_separating` runs the public diff producer.

## Then

The finding for the returned value reads `exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Take the credit away: this test fails on the old version.
