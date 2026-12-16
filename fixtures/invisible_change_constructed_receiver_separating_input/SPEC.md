# Fixture: invisible_change_constructed_receiver_separating_input

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #18865

## Given

`ByteSize::is_zero` returned `self.0 == 0` and the diff changes it to `self.0 == 2`. The only related test asserts `assert_eq!(ByteSize::b(1).is_zero(), true);`, and `ByteSize::b` stores `n + 1`, so the receiver holds `2`: the baseline returns `false` there and the changed method `true`.

## When

`cargo xtask fixtures invisible_change_constructed_receiver_separating_input` runs the public diff producer.

## Then

The return-value finding keeps `exposed`: the constructed-receiver reading (#18865) only withholds credit where both versions agree, and they differ at this receiver.

## Must Not

- Downgrade the finding because the receiver is built by a constructor fn rather than spelled as a literal.
