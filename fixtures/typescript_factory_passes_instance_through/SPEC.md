# Fixture: typescript_factory_passes_instance_through

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20623.

## Given

`Colord.isBig` compares the stored value with `10`. The module exports
`colord(input: number | Colord)`, which returns `input` itself when it is
already a `Colord` and `new Colord(input)` otherwise. The diff changes
`this.value > 10` to `this.value >= 10`. The test binds one factory call on
each side of the boundary and asserts `isBig()` on both.

## When

`ripr check --root input --diff ../diff.patch --format json --mode fast`
exercises the production CLI.

## Then

The method is related to the test: either return of the factory yields an
instance of the owner's class, so reach is `yes`. A factory-built receiver
earns no exact boundary witness, so the finding is `weakly_exposed`
(RIPR-SPEC-0243 decision 23).

## Must Not

- Report `no_static_path` because the factory hands an existing instance back
  or because its parameter type names the class.
- Give the factory-built receiver more credit than the same factory without
  the `instanceof` guard gets.
