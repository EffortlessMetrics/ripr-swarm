# Fixture: python_bool_method_unsettled_receiver_weak

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

Five classes, each in its own owner module (`fake.py`, `swapped.py`, `workspace.py`,
`reborn.py`, `pkg/impl.py`) so that one module's rewrite cannot refuse another class, with a method that returns `bool` (`-> bool` or a comparison), each changed once,
and a bare `assert recv.is_dir()` whose receiver is not established as the class:

- `Fake`: constructed as `Fake(FakeAt())`, a non-literal constructor argument. Its method is
  `return self.at == "/"`, so `FakeAt.endswith` is never called; the fake's own `__eq__` returns
  `"yes"`, a truthy non-bool, so the assert passes on old and new code;
- `Swapped`: the owner module replaces the method after the class (`Swapped.is_dir = ...`);
- `Workspace`: asserted through a pytest fixture receiver `tmp_path.is_dir()`, which is
  pathlib's, not the workspace class's;
- `Reborn`: the owner module rewrites the construction hook outside the class body
  (`Reborn.__new__ = _new`), so `Reborn()` is an `Other` whose method returns `True`;
- `Packaged`: the package `pkg/__init__.py` imports the class and replaces its method
  (`Packaged.is_dir = lambda ...`).

## When

The changed returns are analyzed.

## Then

Five `weakly_exposed` findings: each bare assert stays a smoke oracle.

## Must Not

Credit a bare method assert as an exact pin when a constructor argument is not a literal, the
method or a dunder hook is rewritten outside the class body in the owner module or its package
`__init__.py`, or the receiver is a fixture (#18687). The honesty corpus independently rejects
promotion after an incorrect re-bless.

## Repair cards

Each of the five refused bare asserts leaves its finding `weakly_exposed` with a
smoke oracle. The `Workspace` test calls `is_dir` on a pytest fixture receiver
(`tmp_path`), which is not an instance of the changed class, so that finding has
no runnable repair target (RIPR-SPEC-0238, #11058). The `Packaged` finding also
carries no card: the package `pkg/__init__.py` replaces the method under a
runtime name inside the owner's import closure, so the card is withheld
(RIPR-SPEC-0238, #19982). The other three findings keep their
`no_strong_oracle` Python repair card, each pointing at the test that calls
its own class: the fixture carries three cards (pinned in this fixture's
`repair_cards.toml`).
