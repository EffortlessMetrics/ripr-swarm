#![cfg(not(ripr_lib_test_skip = "analysis::classify::slice_counter_boundary"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use std::path::PathBuf;

fn owner_body(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::chunk_size".to_string()),
        name: "chunk_size".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 10,
        end_line: 22,
        body: body.into(),
        calls: Vec::new().into(),
        returns: Vec::new(),
        literals: Vec::new().into(),
        source_role: FunctionSourceRole::Production,
        attrs: Vec::new().into(),
        impl_attrs: Vec::new(),
        nested_fn_names: Vec::new().into(),
        let_bindings: Vec::new().into(),
        item: Default::default(),
        impl_context: FunctionImplContext::Free,
    }
}

#[test]
fn grid_bits_owner_shape_is_recognized() -> Result<(), ()> {
    let body = "pub fn chunk_size(hex: &[u8]) -> Result<u64, ChunkError> {\n    let mut size: u64 = 0;\n    let mut count = 0;\n    for &b in hex {\n        count += 1;\n        if 16 < count {\n            return Err(ChunkError::TooLong);\n        }\n        let digit = (b as char).to_digit(16).ok_or(ChunkError::BadDigit)?;\n        size = (size << 4) | u64::from(digit);\n    }\n    Ok(size)\n}";
    let owner = owner_body(body);
    let (slice, counter, guard) = per_byte_counter_shape(&owner, "16 < count").ok_or(())?;
    assert_eq!(slice, "hex");
    assert_eq!(counter, "count");
    assert_eq!(guard.as_deref(), Some("Err(ChunkError::TooLong)"));
    assert_eq!(immutable_slice_parameter(&owner, "hex"), Some(0));
    Ok(())
}

fn counter_body(loop_body: &str, after_loop: &str) -> String {
    format!(
        "pub fn chunk_size(hex: &[u8]) -> Result<u64, ChunkError> {{\n    let mut count = 0;\n    for &b in hex {{\n{loop_body}    }}\n{after_loop}    Ok(0)\n}}"
    )
}

fn shape(body: &str, expression: &str) -> Option<(String, String)> {
    per_byte_counter_shape(&owner_body(body), expression)
        .map(|(slice, counter, _)| (slice, counter))
}

const GUARD: &str =
    "        if 16 < count {\n            return Err(ChunkError::TooLong);\n        }\n";

#[test]
fn an_unconditional_increment_before_the_predicate_is_the_accepted_shape() {
    let body = counter_body(&format!("        count += 1;\n{GUARD}"), "");
    assert_eq!(
        shape(&body, "16 < count"),
        Some(("hex".to_string(), "count".to_string()))
    );
}

#[test]
fn a_conditional_increment_is_refused() {
    let body = counter_body(
        &format!("        if b != 0 {{\n            count += 1;\n        }}\n{GUARD}"),
        "",
    );
    assert_eq!(shape(&body, "16 < count"), None);
}

#[test]
fn a_counter_reset_in_the_loop_is_refused() {
    let body = counter_body(
        &format!(
            "        count += 1;\n        if b == 0 {{\n            count = 0;\n        }}\n{GUARD}"
        ),
        "",
    );
    assert_eq!(shape(&body, "16 < count"), None);
}

#[test]
fn a_second_increment_is_refused() {
    let body = counter_body(
        &format!("        count += 1;\n        count += 1;\n{GUARD}"),
        "",
    );
    assert_eq!(shape(&body, "16 < count"), None);
}

#[test]
fn a_break_or_continue_in_the_loop_is_refused() {
    let skip = counter_body(
        &format!(
            "        if b == 0 {{\n            continue;\n        }}\n        count += 1;\n{GUARD}"
        ),
        "",
    );
    assert_eq!(shape(&skip, "16 < count"), None);
    let stop = counter_body(
        &format!(
            "        count += 1;\n        if b == 0 {{\n            break;\n        }}\n{GUARD}"
        ),
        "",
    );
    assert_eq!(shape(&stop, "16 < count"), None);
}

#[test]
fn a_predicate_after_the_loop_is_refused() {
    let body = counter_body(
        "        count += 1;\n",
        "    if 16 < count {\n        return Err(ChunkError::TooLong);\n    }\n",
    );
    assert_eq!(shape(&body, "16 < count"), None);
}

#[test]
fn a_predicate_before_the_increment_is_refused() {
    let body = counter_body(&format!("{GUARD}        count += 1;\n"), "");
    assert_eq!(shape(&body, "16 < count"), None);
}

#[test]
fn an_early_exit_outside_the_loop_is_refused() {
    let before = "pub fn chunk_size(hex: &[u8]) -> Result<u64, ChunkError> {\n    let mut count = 0;\n    let head = hex.first().ok_or(ChunkError::Empty)?;\n    for &b in hex {\n        count += 1;\n        if 16 < count {\n            return Err(ChunkError::TooLong);\n        }\n    }\n    Ok(0)\n}";
    assert_eq!(shape(before, "16 < count"), None);
    let after = counter_body(
        &format!("        count += 1;\n{GUARD}"),
        "    check(count)?;\n",
    );
    assert_eq!(shape(&after, "16 < count"), None);
}

#[test]
fn an_early_exit_before_the_predicate_is_refused() {
    let body = counter_body(
        &format!(
            "        count += 1;\n        let digit = (b as char).to_digit(16).ok_or(ChunkError::BadDigit)?;\n{GUARD}"
        ),
        "",
    );
    assert_eq!(shape(&body, "16 < count"), None);
}

#[test]
fn a_shadowed_counter_is_refused() {
    let body = counter_body(
        &format!("        count += 1;\n        let count = 0;\n{GUARD}"),
        "",
    );
    assert_eq!(shape(&body, "16 < count"), None);
}

#[test]
fn the_predicate_is_judged_over_every_counter_value_not_the_last() {
    // Equality is true only while the counter passes through 16: the
    // final value of a 17-element slice is 17.
    assert_eq!(predicate_ever_true("count == 16", "count", 17), Some(true));
    assert_eq!(predicate_ever_true("count == 16", "count", 15), Some(false));
    assert_eq!(predicate_ever_true("count != 16", "count", 1), Some(true));
    // A counter-on-left strict bound ends false at the final value only
    // when the loop never reached it.
    assert_eq!(predicate_ever_true("count < 3", "count", 10), Some(true));
    assert_eq!(predicate_ever_true("16 < count", "count", 16), Some(false));
    assert_eq!(predicate_ever_true("16 < count", "count", 17), Some(true));
    assert_eq!(predicate_ever_true("count <= 1", "count", 4), Some(true));
    assert_eq!(predicate_ever_true("count == other", "count", 4), None);
}

#[test]
fn only_adjacent_lengths_flipping_the_predicate_pin_the_boundary() {
    let elements = vec!["102".to_string(); 100];
    let outcome = |lengths: &[usize]| {
        lengths
            .iter()
            .map(|length| {
                (
                    *length,
                    predicate_ever_true("64 < count", "count", *length) == Some(true),
                    Some(&elements[..*length]),
                )
            })
            .collect::<Vec<_>>()
    };
    // 4 and 100 straddle the predicate but neither kills `64 <= count`.
    assert!(!adjacent_flip(&outcome(&[4, 100])));
    assert!(!adjacent_flip(&outcome(&[63, 66])));
    assert!(!adjacent_flip(&outcome(&[4, 63])));
    assert!(adjacent_flip(&outcome(&[64, 65])));
    assert!(adjacent_flip(&outcome(&[4, 64, 65, 100])));
}

#[test]
fn a_later_zero_initialised_local_does_not_hide_the_counter() {
    let body = "pub fn chunk_size(hex: &[u8]) -> Result<u64, ChunkError> {\n    let mut count = 0;\n    let mut size = 0;\n    let mut pending;\n    for &b in hex {\n        count += 1;\n        if 16 < count {\n            return Err(ChunkError::TooLong);\n        }\n    }\n    Ok(0)\n}";
    assert_eq!(
        shape(body, "16 < count"),
        Some(("hex".to_string(), "count".to_string()))
    );
}

#[test]
fn an_uninitialised_or_nonzero_counter_binding_is_refused() {
    let loop_part =
        format!("    for &b in hex {{\n        count += 1;\n{GUARD}    }}\n    Ok(0)\n}}");
    let head = "pub fn chunk_size(hex: &[u8]) -> Result<u64, ChunkError> {\n";
    assert_eq!(
        shape(
            &format!("{head}    let mut count;\n    count = 0;\n{loop_part}"),
            "16 < count"
        ),
        None
    );
    assert_eq!(
        shape(
            &format!("{head}    let mut count = 1;\n{loop_part}"),
            "16 < count"
        ),
        None
    );
    assert_eq!(
        shape(
            &format!("{head}    let count = 0;\n{loop_part}"),
            "16 < count"
        ),
        None
    );
}

/// #14372: the expected operand of the row's `assert_eq!` is read apart from
/// the owner call, whichever side it is on.
#[test]
fn the_expected_operand_is_the_side_without_the_owner_call() {
    assert_eq!(
        asserted_expected(
            "        assert_eq!(chunk_size(&[b'f'; 17]), Err(ChunkError::TooLong));",
            "chunk_size"
        )
        .as_deref(),
        Some("Err(ChunkError::TooLong)")
    );
    assert_eq!(
        asserted_expected("assert_eq!(Ok(255), chunk_size(b\"ff\"));", "chunk_size").as_deref(),
        Some("Ok(255)")
    );
    // The owner on both sides, no assert_eq!, or an unreadable line: no row.
    assert_eq!(
        asserted_expected(
            "assert_eq!(chunk_size(&[b'f'; 16]), chunk_size(&[b'f'; 16]));",
            "chunk_size"
        ),
        None
    );
    assert_eq!(
        asserted_expected("assert!(chunk_size(&[b'f'; 17]).is_err());", "chunk_size"),
        None
    );
    assert_eq!(
        asserted_expected("let r = chunk_size(&[b'f'; 17]);", "chunk_size"),
        None
    );
}

/// #14372: a test-local `fn Err`, a `use` of another `Ok`, a rename to it or
/// a glob of an enum's variants may stand where the prelude's variant was
/// read; `Result`'s own glob and a plain match on the variants do not.
#[test]
fn a_rebound_result_constructor_is_detected() {
    for source in [
        "mod tests { #[allow(non_snake_case)] fn Err(_: E) -> Result<u64, E> { todo() } }",
        "mod tests { use crate::other::Ok; }",
        "mod tests { use crate::other::Done as Ok; }",
        "mod tests { use crate::Status::*; }",
        "pub enum Status { Ok, Failed }",
        "const Ok: u8 = 1;",
    ] {
        assert!(
            rebinds_name(source, "Ok") || rebinds_name(source, "Err"),
            "{source}"
        );
    }
    for source in [
        "mod tests { use super::*; fn t() { match f() { Ok(v) => v, Err(_) => 0 }; } }",
        "use std::result::Result::*;",
        "fn ok() -> Result<u8, ()> { Ok(1) }",
    ] {
        assert!(!rebinds_name(source, "Ok"), "{source}");
        assert!(!rebinds_name(source, "Err"), "{source}");
    }
}

#[test]
fn the_guard_value_is_read_only_from_a_bare_return() {
    let value = |body: &str| {
        per_byte_counter_shape(&owner_body(body), "16 < count").and_then(|(_, _, guard)| guard)
    };
    let with_guard = |guard: &str| counter_body(&format!("        count += 1;\n{guard}"), "");
    assert_eq!(
        value(&with_guard(GUARD)).as_deref(),
        Some("Err(ChunkError::TooLong)")
    );
    assert_eq!(
        value(&with_guard(
            "        if 16 < count {\n            return Err(ChunkError::TooLong)\n        }\n"
        ))
        .as_deref(),
        Some("Err(ChunkError::TooLong)")
    );
    // A guard that does more than return a value has no readable value.
    assert_eq!(
        value(&with_guard(
            "        if 16 < count {\n            log();\n            return Err(ChunkError::TooLong);\n        }\n"
        )),
        None
    );
}

#[test]
fn values_compare_without_whitespace_or_relative_path_roots() {
    assert_eq!(
        normalized_value("Err( super::ChunkError::TooLong )"),
        normalized_value("Err(ChunkError::TooLong)")
    );
    // A path to a prelude variant reads as the variant itself.
    assert_eq!(
        normalized_value("Result::Err(ChunkError::TooLong)"),
        "Err(ChunkError::TooLong)"
    );
    assert_eq!(normalized_value("std::option::Option::None"), "None");
    assert_eq!(normalized_value("MyResult::Err(1)"), "MyResult::Err(1)");
    assert!(normalized_value("::core::result::Result::Err(E::A)").starts_with("Err("));
    assert!(mentions_word("Err(E::A)", "Err"));
    assert!(!mentions_word("MyErr(E::A)", "Err"));
    assert!(!mentions_word("chunk_sizes(1)", "chunk_size"));
}

/// #14372 review: an expected value must name only constants, so a local or a
/// helper bound to an earlier owner call cannot stand in for one.
#[test]
fn a_non_firing_row_refuses_any_err_or_none_spelling() {
    let guard = Some("Err(ChunkError::TooLong)");
    assert!(non_firing_expected_reads_as_completion("Ok(255)", guard));
    assert!(non_firing_expected_reads_as_completion("Some(3)", None));
    for expected in [
        "Err(ChunkError::BadDigit)",
        "MyResult::Err(ChunkError::TooLong)",
        "Outcome::Err",
        "None",
        "MyOption::None",
    ] {
        assert!(
            !non_firing_expected_reads_as_completion(expected, guard),
            "{expected}"
        );
    }
    assert!(!non_firing_expected_reads_as_completion(
        "Ok(255)",
        Some("Ok(255)")
    ));
}

#[test]
fn an_expected_value_names_only_constants() {
    for text in [
        "Ok(255)",
        "Ok(u64::MAX >> 4)",
        "Err(ChunkError::TooLong)",
        "Some(b'f' as u64)",
        "(true, 0xffu8)",
        "E::A",
    ] {
        assert!(names_only_constants(text), "{text}");
    }
    for text in [
        "x",
        "Ok(x)",
        "reference()",
        "Ok(EXPECTED)",
        "expected.clone()",
    ] {
        assert!(!names_only_constants(text), "{text}");
    }
}

/// #14372 review: the longer row of a flipping pair must start with the
/// shorter row's elements, so an element that leaves early through `?`
/// cannot stand in for the guard.
#[test]
fn a_flip_needs_the_longer_row_to_extend_the_shorter_one() {
    let f16 = slice_elements("&[b'f'; 16]");
    let f17 = slice_elements("&[b'f'; 17]");
    let g17 = slice_elements("&[b'g'; 17]");
    assert_eq!(slice_elements("b\"ff\""), slice_elements("&[0x66, b'f']"));
    assert!(adjacent_flip(&[
        (16, false, f16.as_deref()),
        (17, true, f17.as_deref())
    ]));
    assert!(!adjacent_flip(&[
        (16, false, f16.as_deref()),
        (17, true, g17.as_deref())
    ]));
    assert!(!adjacent_flip(&[
        (16, false, None),
        (17, true, f17.as_deref())
    ]));
}
