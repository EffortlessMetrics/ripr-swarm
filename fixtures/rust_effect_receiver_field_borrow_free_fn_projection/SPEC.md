# Fixture: rust_effect_receiver_field_borrow_free_fn_projection

Spec: RIPR-SPEC-0094

Owner: analysis-fixtures

Issue: #6753

## Given

A `receive` that now calls `set_low(&mut self.low, self.stock)`; the free function writes through a borrowed field and the only test compares `s.history()`.

## When

`cargo xtask fixtures rust_effect_receiver_field_borrow_free_fn_projection` runs the public diff analyzer.

## Then

The finding stays `weakly_exposed`: the writes through a field borrow are not bounded, so a projection cannot confirm them.

## Must Not

- Confirm a state-writing call through a whole-object equality that only compares a projection of the receiver, unless the projection reads a field the call writes.
