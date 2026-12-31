# Fixture: python_regex_match_tells_messages_apart

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`take` changes the end of its error message from `an empty list` to `an empty
slice`. The message check is `match=r"empty \w*t$"`, which only the old message
satisfies.

## When

`cargo xtask fixtures python_regex_match_tells_messages_apart`

## Then

The finding stays `exposed`: the test fails after the edit (#17973).

## Must Not

Withhold the credit because the pattern has regex syntax.
