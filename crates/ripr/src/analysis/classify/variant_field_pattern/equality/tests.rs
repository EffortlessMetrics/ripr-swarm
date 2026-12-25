#![cfg(not(ripr_lib_test_skip = "analysis::classify::variant_field_pattern"))]
use super::*;
use crate::analysis::classify::variant_field_pattern::ConstructedField;

/// The #17428 repro: an early `return Err(E::V { .. })` whose literal opens
/// on the line before the changed initializer.
const EARLY: &str = "pub fn check_pair(bytes: &[u8], idx: usize) -> Result<u8, DecodeError> {
    let lower = bytes[1];
    if !lower.is_ascii_hexdigit() {
        return Err(DecodeError::InvalidChar {
            c: lower as char,
            index: idx + 2,
        });
    }
    Ok(lower)
}";

/// The owner's tail is `Err(Struct { .. })`.
const TAIL: &str = "pub fn make(c: char, idx: usize) -> Result<u8, InvalidChar> {
    Err(InvalidChar {
        c,
        index: idx + 2,
    })
}";

fn pins_in(owner_body: &str, owner_name: &str, probe_line: usize, assertion: &str) -> bool {
    pins_with(
        owner_body,
        owner_name,
        probe_line,
        "index: idx + 1",
        assertion,
        assertion,
    )
}

fn pins_with(
    owner_body: &str,
    owner_name: &str,
    probe_line: usize,
    before: &str,
    test_body: &str,
    assertion: &str,
) -> bool {
    let field = ConstructedField {
        owner_body,
        owner_start_line: 10,
        owner_name,
        probe_line,
        probe_expression: "index: idx + 2,",
    };
    equality_pins_constructed_field(
        &ChangedInitializer {
            field: &field,
            before,
        },
        test_body,
        assertion,
        &|_| true,
        &|_| 1,
        &|_| true,
    )
}

fn early(assertion: &str) -> bool {
    pins_in(EARLY, "check_pair", 15, assertion)
}

fn tail(assertion: &str) -> bool {
    pins_in(TAIL, "make", 13, assertion)
}

#[test]
fn an_exact_equality_on_the_wrapped_literal_pins_the_changed_field() {
    for assertion in [
        "assert_eq!(check_pair(b\"ag\", 2), Err(DecodeError::InvalidChar { c: 'g', index: 3 }));",
        "assert_eq!(check_pair(b\"ag\", 2).unwrap_err(), DecodeError::InvalidChar { c: 'g', index: 3 });",
        "assert_eq!(\n    check_pair(b\"ag\", 2).unwrap_err(),\n    DecodeError::InvalidChar { c: 'g', index: 3 }\n);",
        "assert_eq!(Err(InvalidChar { index: 3, c: 'g' }), check_pair(b\"ag\", 2));",
        // The new value pins it as well as the old one does.
        "assert_eq!(check_pair(b\"ag\", 2), Err(DecodeError::InvalidChar { c: 'g', index: 4 }), \"index\");",
    ] {
        assert!(early(assertion), "{assertion}");
    }
    for assertion in [
        "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }));",
        "assert_eq!(make('g', 2).unwrap_err(), InvalidChar { c: 'g', index: 3 });",
        "assert_eq!(crate::make('g', 2), Err(InvalidChar { c: 'g', index: 3 }));",
    ] {
        assert!(tail(assertion), "{assertion}");
    }
}

#[test]
fn an_equality_that_leaves_the_field_open_or_compares_another_value_does_not_pin() {
    for assertion in [
        // The expected literal omits the changed field.
        "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', ..Default::default() }));",
        "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: n }));",
        "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 1 + 2 }));",
        // A different variant or type that merely shares the field name.
        "assert_eq!(make('g', 2), Err(OddLength { index: 3 }));",
        // A different wrapper, or an adapter the owner's wrapper does not fit.
        "assert_eq!(make('g', 2), Ok(InvalidChar { c: 'g', index: 3 }));",
        "assert_eq!(make('g', 2), InvalidChar { c: 'g', index: 3 });",
        "assert_eq!(make('g', 2).unwrap(), InvalidChar { c: 'g', index: 3 });",
        "assert_eq!(make('g', 2).unwrap_err(), Err(InvalidChar { c: 'g', index: 3 }));",
        // Not an equality, or the expected value comes from the owner or a
        // helper.
        "assert_ne!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }));",
        "assert!(make('g', 2) == Err(InvalidChar { c: 'g', index: 3 }));",
        "assert_eq!(make('g', 2), make('g', 2));",
        "assert_eq!(make('g', 2), expected(3));",
        "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }).map(|v| v));",
        // An unrelated value.
        "assert_eq!(other('g', 2), Err(InvalidChar { c: 'g', index: 3 }));",
        "assert_eq!(make('g', 2).map_err(|e| e), Err(InvalidChar { c: 'g', index: 3 }));",
        // The test hands the owner a value it did not spell as a literal.
        "assert_eq!(make(c, 2), Err(InvalidChar { c: 'g', index: 3 }));",
        "assert_eq!(make('g', n), Err(InvalidChar { c: 'g', index: 3 }));",
        // A literal neither version computes at the input.
        "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 5 }));",
    ] {
        assert!(!tail(assertion), "{assertion}");
    }
}

#[test]
fn a_change_equivalent_at_the_call_input_is_not_pinned() {
    // `2 * idx - 1` and `idx + 1` both give 3 at `idx == 2`.
    let owner = TAIL.replace("idx + 2", "2 * idx - 1");
    let field = ConstructedField {
        owner_body: &owner,
        owner_start_line: 10,
        owner_name: "make",
        probe_line: 13,
        probe_expression: "index: 2 * idx - 1,",
    };
    let assertion = "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }));";
    let pins = |assertion: &str| {
        equality_pins_constructed_field(
            &ChangedInitializer {
                field: &field,
                before: "index: idx + 1",
            },
            assertion,
            assertion,
            &|_| true,
            &|_| 1,
            &|_| true,
        )
    };
    assert!(!pins(assertion));
    // At `idx == 3` they differ (4 against 5), so the same shape pins.
    assert!(pins(
        "assert_eq!(make('g', 3), Err(InvalidChar { c: 'g', index: 4 }));"
    ));
}

#[test]
fn an_initializer_the_inputs_cannot_settle_is_not_pinned() {
    // The read parameter is rebound before the literal, so the call's
    // argument is not the value the initializer reads.
    let rebound = TAIL.replace(
        "    Err(InvalidChar {",
        "    let idx = idx * 3;\n    Err(InvalidChar {",
    );
    let assertion = "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }));";
    assert!(!pins_in(&rebound, "make", 14, assertion));
    // A `mut` parameter is not a plain name.
    let mutable = TAIL.replace("idx: usize", "mut idx: usize");
    assert!(!pins_in(&mutable, "make", 13, assertion));
    // The initializer reads a local the inputs do not bind.
    let field = ConstructedField {
        owner_body: EARLY,
        owner_start_line: 10,
        owner_name: "check_pair",
        probe_line: 14,
        probe_expression: "c: lower as char,",
    };
    assert!(!equality_pins_constructed_field(
        &ChangedInitializer {
            field: &field,
            before: "c: lower as u8 as char",
        },
        "assert_eq!(check_pair(b\"ag\", 2), Err(DecodeError::InvalidChar { c: 'g', index: 3 }));",
        "assert_eq!(check_pair(b\"ag\", 2), Err(DecodeError::InvalidChar { c: 'g', index: 3 }));",
        &|_| true,
        &|_| 1,
        &|_| true,
    ));
}

#[test]
fn only_a_returned_literal_of_the_owner_is_read() {
    let assertion = "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }));";
    // Bound to a local, passed to a call, or a discarded statement.
    for owner in [
        "pub fn make(c: char, idx: usize) -> Result<u8, InvalidChar> {
    let e = Err(InvalidChar {
        c,
        index: idx + 2,
    });
    e
}",
        "pub fn make(c: char, idx: usize) -> Result<u8, InvalidChar> {
    wrap(Err(InvalidChar {
        c,
        index: idx + 2,
    }))
}",
        "pub fn make(c: char, idx: usize) -> Result<u8, InvalidChar> {
    Err(InvalidChar {
        c,
        index: idx + 2,
    }).map_err(|e| e)
}",
    ] {
        assert!(!pins_in(owner, "make", 13, assertion), "{owner}");
    }
}

#[test]
fn custom_equality_a_rival_head_or_a_test_build_withholds_the_pin() {
    let assertion = "assert_eq!(make('g', 2), Err(InvalidChar { c: 'g', index: 3 }));";
    let field = ConstructedField {
        owner_body: TAIL,
        owner_start_line: 10,
        owner_name: "make",
        probe_line: 13,
        probe_expression: "index: idx + 2,",
    };
    let changed = ChangedInitializer {
        field: &field,
        before: "index: idx + 1",
    };
    let with = |body: &str, owner: &dyn Fn(&[String]) -> bool, heads: usize, strict: bool| {
        equality_pins_constructed_field(&changed, body, assertion, owner, &|_| heads, &|_| strict)
    };
    assert!(with(assertion, &|_| true, 1, true));
    // A hand-written `PartialEq` may ignore the field.
    assert!(!with(assertion, &|_| true, 1, false));
    // Another production site builds the same head.
    assert!(!with(assertion, &|_| true, 2, true));
    // The call settles on a same-named rival.
    assert!(!with(assertion, &|_| false, 1, true));
    // The test builds the value itself outside the compared operands.
    let body = format!("FAULT.set(InvalidChar {{ c: 'g', index: 3 }});\n{assertion}");
    assert!(!with(&body, &|_| true, 1, true));
    // A second compared literal in another assertion builds nothing.
    let body =
        format!("{assertion}\nassert_eq!(make('h', 3), Err(InvalidChar {{ c: 'h', index: 4 }}));");
    assert!(with(&body, &|_| true, 1, true));
}

#[test]
fn a_struct_declaration_is_not_a_production_build() {
    let masked = mask_comments_and_strings(
        "pub struct InvalidChar { pub c: char }\nfn f() -> Result<u8, InvalidChar> { Err(InvalidChar { c: 'a' }) }",
    );
    let heads: Vec<usize> = super::super::literal_head_offsets(&masked, "InvalidChar")
        .filter(|at| !super::super::declares_struct(&masked, *at))
        .collect();
    assert_eq!(heads.len(), 1);
    assert!(super::super::declares_struct(&masked, 11));
    assert!(
        heads
            .first()
            .is_some_and(|at| !super::super::declares_struct(&masked, *at))
    );
}

/// #20616 (rust-hex `val`): the owner returns the variant from two places.
const TWO: &str = "fn val(bytes: &[u8], idx: usize) -> Result<u8, HexError> {
    if !bytes[0].is_ascii_hexdigit() {
        return Err(HexError::Invalid { c: bytes[0] as char, index: idx + 7 });
    }
    if !bytes[1].is_ascii_hexdigit() {
        return Err(HexError::Invalid {
            c: bytes[1] as char,
            index: idx + 2,
        });
    }
    Ok(bytes[0])
}";

const TWO_TEST: &str = "assert_eq!(val(b\"1z\", 4), Err(HexError::Invalid { c: 'z', index: 5 }));";

fn two_returns(owner_body: &str, heads: usize) -> bool {
    let field = ConstructedField {
        owner_body,
        owner_start_line: 10,
        owner_name: "val",
        probe_line: 17,
        probe_expression: "index: idx + 2,",
    };
    equality_pins_constructed_field(
        &ChangedInitializer {
            field: &field,
            before: "index: idx + 1",
        },
        TWO_TEST,
        TWO_TEST,
        &|_| true,
        &|_| heads,
        &|_| true,
    )
}

#[test]
fn another_return_of_the_variant_that_gives_another_value_keeps_the_pin() {
    // The first return gives 11 at `idx == 4`, never the expected 5.
    assert!(two_returns(TWO, 2));
    // rust-hex's own first return, and a literal one.
    for value in ["idx", "0", "idx * 3"] {
        let owner = TWO.replace("idx + 7", value);
        assert!(two_returns(&owner, 2), "{value}");
    }
}

#[test]
fn another_return_that_may_give_the_expected_value_withholds_the_pin() {
    for (label, owner) in [
        // `idx + 1` is 5 at the input: the equality may read this literal.
        ("same value", TWO.replace("idx + 7", "idx + 1")),
        ("the literal value", TWO.replace("idx + 7", "5")),
        ("not evaluated", TWO.replace("idx + 7", "place(idx)")),
        ("a local", TWO.replace("idx + 7", "at")),
        (
            "field left to a base",
            TWO.replace("index: idx + 7 }", "..base }"),
        ),
        // Built, then changed before it is returned.
        (
            "bound first",
            TWO.replace(
                "return Err(HexError::Invalid { c: bytes[0] as char, index: idx + 7 });",
                "let mut e = HexError::Invalid { c: 'a', index: idx + 7 }; e.set(5); return Err(e);",
            ),
        ),
        // The parameter is written before the literals read it.
        (
            "rebound",
            TWO.replacen("{\n    if", "{ let idx = idx - 6;\n    if", 1),
        ),
    ] {
        assert_ne!(owner, TWO, "{label}: the edit applies");
        assert!(!two_returns(&owner, 2), "{label}");
    }
    // A third head outside the owner may build the compared value.
    assert!(!two_returns(TWO, 3));
}
