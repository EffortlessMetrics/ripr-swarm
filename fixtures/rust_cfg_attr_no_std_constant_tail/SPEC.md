# Fixture: rust_cfg_attr_no_std_constant_tail

Spec: RIPR-SPEC-0001

## Given

A crate root carries `#![cfg_attr(all(not(feature = "std"), not(test)), no_std)]`
and `#![cfg_attr(docsrs, doc = "..")]`. `verbose_default`'s whole body
changes from `true` to `false`, and the only test pins
`assert_eq!(verbose_default(), false)`.

## When

`ripr check` analyzes the changed tail.

## Then

The `cfg_attr`s only switch `no_std` and docs, so they are no base-owner gate:
the replaced constant reaches the returned value and the exact pin exposes it
(#15274).

## Must Not

Leave the tail `propagation_unknown` because the file carries a `cfg_attr`.
