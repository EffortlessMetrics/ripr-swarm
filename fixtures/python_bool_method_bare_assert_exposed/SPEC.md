# Fixture: python_bool_method_bare_assert_exposed

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238

## Given

A class method whose body is one `return` of a string predicate, changed from
`not self.at or self.at.endswith("/")` to `self.at.endswith("/")`. The only test is
`assert P("").is_dir()`: the receiver is an inline constructor of the owning class, so the
bare assert reads as `P("").is_dir() == True`.

## When

The changed return is analyzed.

## Then

One `exposed` finding: the bare assert on a provably constructed receiver of a
provably-`bool` method is an exact pin (#18687).

## Must Not

Credit a bare method assert whose receiver is a fixture, parameter or rebound local, or whose
method is not provably `bool`; see the neighbor `python_bool_method_non_bool_weak` and the
unit tests in `bool_oracle_tests/method_receivers.rs`.
