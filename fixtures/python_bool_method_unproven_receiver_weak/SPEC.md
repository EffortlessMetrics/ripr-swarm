# Fixture: python_bool_method_unproven_receiver_weak

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

Three classes with a method that provably returns `bool` (`-> bool`), each changed once, and
a bare `assert recv.is_dir()` whose receiver is not proven:

- `Fake`: constructed as `Fake(FakeAt())`, a non-literal constructor argument whose
  `endswith` returns a string (the test passes on old and new code);
- `Swapped`: the owner module replaces the method after the class (`Swapped.is_dir = ...`);
- `Workspace`: asserted through a pytest fixture receiver `tmp_path.is_dir()`, which is
  pathlib's, not the workspace class's.

## When

The changed returns are analyzed.

## Then

Three `weakly_exposed` findings: each bare assert stays a smoke oracle.

## Must Not

Credit a bare method assert as an exact pin when a constructor argument is not a literal, the
method is replaced in the owner module, or the receiver is a fixture (#18687). The honesty
corpus independently rejects promotion after an incorrect re-bless.
