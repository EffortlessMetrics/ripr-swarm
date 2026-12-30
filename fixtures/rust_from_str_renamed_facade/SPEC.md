# Fixture: rust_from_str_renamed_facade

Spec: RIPR-SPEC-0229

Issue: #22397

## Given

`facade/mod.rs` moved to `zz_old.rs` and `spare.rs` moved to `facade.rs`.
The public name `facade::Unit` used to refer to `v1::Unit`, which already
parsed `"m"` as `Mega`. It now refers to `unit::Unit`, whose new arm parses
that same text.

The unchanged Rust test passes against both trees when compiled and run
separately. It compares the parse with `facade::Unit::Mega`, so the expected
value changes type along with the parse.

## When

Run `cargo xtask fixtures rust_from_str_renamed_facade`.

## Then

Neither finding on the new arm earns credit from that assertion.

```expected-classes
probe:src_unit.rs:match_arm:cf3fc11a -> infection_unknown
probe:src_unit.rs:return_value:bb7d33a7 -> infection_unknown
```

## Must Not

- Treat the re-export that arrived in `facade.rs` as the one present before both moves.
