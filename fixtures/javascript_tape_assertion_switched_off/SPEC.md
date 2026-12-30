# Fixture: javascript_tape_assertion_switched_off

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21841.

## Given

The edit changes `n > 10` to `n >= 10`. The only test checks
`label(10)`, the input that separates the two versions, in a tape assertion with
the option `{ skip: true }`. tape does not evaluate that check, so the run
passes on both versions.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: a switched-off assertion is no oracle.

## Must Not

- Report the changed comparison as `exposed`: the assertion is switched off, so it
  passes whatever the code returns.
- Run any TypeScript runtime; static preview evidence only.
