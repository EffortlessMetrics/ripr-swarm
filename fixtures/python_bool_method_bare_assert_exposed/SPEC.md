# Fixture: python_bool_method_bare_assert_exposed

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0238

## Given

A class method with no annotation whose one `return` is a comparison, so its body alone
proves the `bool`, changed from `self.at == "" or self.at == "/"` to `self.at == "/"`.
The only test is
`assert P("").is_dir()`: the receiver is an inline constructor of the owning class with a
literal argument, so the bare assert reads as `P("").is_dir() == True`.

## When

The changed return is analyzed.

## Then

One `exposed` finding: the bare assert on a provably constructed receiver of a
provably-`bool` method is an exact pin (#18687).

## Must Not

Credit a bare method assert whose receiver is a fixture, parameter, rebound local or has a
non-literal constructor argument, whose class has a base or a replaced method, or whose method
is not provably `bool`; see the neighbors `python_bool_method_non_bool_weak` and
`python_bool_method_unsettled_receiver_weak` and the unit tests in
`bool_oracle_tests/method_receivers.rs`. This fixture does not rest on a `-> bool`
annotation, which stays a documented residual when it lies.
