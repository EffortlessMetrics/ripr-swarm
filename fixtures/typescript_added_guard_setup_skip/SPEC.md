# Fixture: typescript_added_guard_setup_skip

Spec: RIPR-SPEC-0027

## Given

The configured Vitest setup hook skips a test of `f(-8)`. No module is mocked.

## When

Insert a negative-input return before doubling the argument (#21930).

## Then

The two possible results differ, but the assertion runs on neither revision.

## Must Not

Do not credit the skipped assertion or offer a repair packet.
