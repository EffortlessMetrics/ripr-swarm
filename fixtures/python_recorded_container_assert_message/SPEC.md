# Fixture: python_recorded_container_assert_message

Spec: RIPR-SPEC-0238

## Given

`Clock.tick` records a value and returns a sum. The assertion pins the sum
and names the recorded-value reader only in the failure message.

## When

The diff changes `append(n)` to `append(n + 1)`.

## Then

The assertion passes both versions without evaluating the message.
The one finding for `Clock.tick` must be `weakly_exposed`.

## Must Not

Credit the unexecuted failure message as an assertion on the recorded value.
