# Fixture: distinct_words_counted_in_a_map_agreeing

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #22920

## Given

`padded` adds now: `counts.len() * 2` became `counts.len() + 2`. The loop above it counts words in a `HashMap`. The test passes two different words, which gives 4 on both versions.

## When

`cargo xtask fixtures distinct_words_counted_in_a_map_agreeing` runs the public diff producer.

## Then

The finding for the returned value reads `weakly_exposed`. RIPR-SPEC-0108 independently
pins the class and the finding count.

## Must Not

Credit the exact comparison. No test tries an input the two versions differ on.
