# Fixture: python_argparse_default_used

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The credited twin of `python_argparse_default_always_overridden`. The test
leaves `--maxkb` out on both sides of the old limit, and `main(["501"])` fails
after the edit.

## When

The exact diff is analyzed.

## Then

The finding stays `exposed`.

## Must Not

Withhold credit when a test uses the default.

Refs #20394.
