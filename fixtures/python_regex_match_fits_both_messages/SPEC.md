# Fixture: python_regex_match_fits_both_messages

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`take` changes the end of its error message from `an empty list` to `an empty
slice`. The only message check is `match=r"^size \(n\)"`, which both messages
satisfy.

## When

`cargo xtask fixtures python_regex_match_fits_both_messages`

## Then

The one finding is `weakly_exposed`: the escaped pattern is read the way
`re.search` reads it and fits both messages (#17973, #20809).

## Must Not

Report `exposed`. Both tests pass before and after the edit.
