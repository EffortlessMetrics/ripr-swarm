# Fixture: javascript_indexed_write_replaces_owner

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21857.

## Given

The edit changes `n > 10` to `n >= 10`. The only test checks
`label(10)`, the input that separates the two versions. Before it runs, the
test file writes a fake over the function as `api[key] = () => 'big'`, so the
test passes on both versions.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: ripr cannot rule out that the test calls a
replacement.

## Must Not

- Report the changed comparison as `exposed`: the test calls the fake.
- Run any TypeScript runtime; static preview evidence only.
