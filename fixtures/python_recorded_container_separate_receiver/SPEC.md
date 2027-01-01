# Fixture: python_recorded_container_separate_receiver

Spec: RIPR-SPEC-0238

## Given

A private list records a value each time `Clock.tick` runs.

## When

A related test checks the return of `tick` and then calls a reader.

## Then

The second Clock starts with its own empty list. Its reader passes in both revisions. The edited method stays statically unconfirmed (#16569).

## Must Not

Credit a read of a separately constructed instance as an observation of what `tick` records on its own receiver.
