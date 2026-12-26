# Fixture: python_recorded_container_unchanged_row_slot

Spec: RIPR-SPEC-0238

## Given

A private list records a value each time `Clock.tick` runs.

## When

A related test checks the return of `tick` and then calls a reader.

## Then

The append changes the second element. The assertion reads the first element and passes in both revisions. The edited method stays statically unconfirmed (#16569).

## Must Not

Credit a read of a row element whose expression is the same in both versions as an observation of the edited element.
