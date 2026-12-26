#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::*;

const SOURCE: &str = "const SKIPPED: &[&str] = &[\"gopher\"];\n";

/// The table written in the loop header, as `constant_row_array` reads it.
fn inline(guard: &str) -> String {
    format!(
        "fn rows() {{\n    for (scheme, want) in [(\"http\", Some(80)), (\"gopher\", Some(71)), (\"ftp\", Some(21))] {{\n        {guard}\n        assert_eq!(port(scheme), want);\n    }}\n}}\n"
    )
}

const GUARD: &str = "if SKIPPED.contains(&scheme) { continue; }";

/// A glob import may bring a different `SKIPPED` into scope than the
/// file's own declaration, so the list is not read.
#[test]
fn a_glob_import_leaves_the_list_unestablished() {
    let globbed = format!("use external_lists::*;\n{SOURCE}");
    assert_eq!(
        skipping_table_column(&inline(GUARD), "scheme", &globbed),
        None
    );
    // `super::*` inside an inline module only re-exports this file's names.
    let inner = format!("mod tests {{\n    use super::*;\n}}\n{SOURCE}");
    assert!(skipping_table_column(&inline(GUARD), "scheme", &inner).is_some());
}

#[test]
fn a_listed_row_is_dropped_from_every_column() {
    assert_eq!(
        skipping_table_column(&inline(GUARD), "scheme", SOURCE),
        Some(vec!["\"http\"".into(), "\"ftp\"".into()])
    );
    assert_eq!(
        skipping_table_column(&inline(GUARD), "want", SOURCE),
        Some(vec!["Some(80)".into(), "Some(21)".into()])
    );
}

#[test]
fn the_plain_column_reader_still_refuses_a_guarded_loop() {
    assert_eq!(constant_table_column(&inline(GUARD), "scheme"), None);
}

#[test]
fn a_loop_without_the_guard_is_not_a_skipping_table() {
    let plain = inline("").replace("        \n", "");
    assert_eq!(skipping_table_column(&plain, "scheme", SOURCE), None);
}

#[test]
fn only_the_exact_guard_shape_is_read() {
    for (label, guard) in [
        (
            "an else branch",
            "if SKIPPED.contains(&scheme) { continue; } else { }",
        ),
        (
            "a labeled continue",
            "if SKIPPED.contains(&scheme) { continue 'rows; }",
        ),
        ("a break", "if SKIPPED.contains(&scheme) { break; }"),
        ("a return", "if SKIPPED.contains(&scheme) { return; }"),
        (
            "an extra statement",
            "if SKIPPED.contains(&scheme) { let _x = 1; continue; }",
        ),
        (
            "a negated test",
            "if !SKIPPED.contains(&scheme) { continue; }",
        ),
        (
            "a key the loop does not bind",
            "if SKIPPED.contains(&other) { continue; }",
        ),
        (
            "a different method",
            "if SKIPPED.starts_with(&scheme) { continue; }",
        ),
        (
            "a mutable borrow",
            "if SKIPPED.contains(&mut scheme) { continue; }",
        ),
        (
            "a qualified list",
            "if m::SKIPPED.contains(&scheme) { continue; }",
        ),
    ] {
        assert_eq!(
            skipping_table_column(&inline(guard), "scheme", SOURCE),
            None,
            "{label}"
        );
    }
}

#[test]
fn the_skip_list_must_be_one_plain_literal_const() {
    for (label, source) in [
        (
            "declared twice",
            "const SKIPPED: &[&str] = &[\"gopher\"];\nmod m { const SKIPPED: &[&str] = &[\"ftp\"]; }\n",
        ),
        ("not declared", "const OTHER: &[&str] = &[\"gopher\"];\n"),
        ("a static", "static SKIPPED: &[&str] = &[\"gopher\"];\n"),
        (
            "computed entry",
            "const SKIPPED: &[&str] = &[\"gopher\", name()];\n",
        ),
        (
            "an escaped entry",
            "const SKIPPED: &[&str] = &[\"go\\u{70}her\"];\n",
        ),
        (
            "a repeat form",
            "const SKIPPED: &[&str] = &[\"gopher\"; 1];\n",
        ),
        (
            "an attribute",
            "#[cfg(any())]\nconst SKIPPED: &[&str] = &[\"gopher\"];\n",
        ),
        (
            "an import of the name",
            "use other::SKIPPED;\nconst SKIPPED: &[&str] = &[\"gopher\"];\n",
        ),
    ] {
        assert_eq!(
            skipping_table_column(&inline(GUARD), "scheme", source),
            None,
            "{label}"
        );
    }
}

#[test]
fn a_key_cell_that_is_not_a_plain_string_cannot_be_compared() {
    let numbers = inline(GUARD).replace("\"http\"", "'h'");
    assert_eq!(skipping_table_column(&numbers, "scheme", SOURCE), None);
}

#[test]
fn a_column_is_never_read_for_a_loop_that_skips_for_another_reason() {
    let extra = inline("if want.is_none() { continue; }");
    assert_eq!(skipping_table_column(&extra, "scheme", SOURCE), None);
}

/// #12394: macro-name knowledge is one table. Every claims macro is a
/// trusted name (the binding scan only sees trusted names), maps to the
/// `claims` crate for the verified-import lookup, and is test-scoped, so a
/// third claims macro cannot be added to some of the places and not others.
#[test]
fn every_claims_macro_is_trusted_test_scoped_and_dropped_in_from_claims() {
    for entry in CLAIMS_MACROS {
        let name = entry.name;
        assert_eq!(
            TRUSTED_MACRO_NAMES.iter().filter(|&&n| n == name).count(),
            1,
            "{name} must be trusted exactly once"
        );
        assert_eq!(drop_in_crates(name), CLAIMS_CRATES, "{name} drop-in crate");
        assert!(
            is_test_scoped_trusted_macro(name),
            "{name} is not test-scoped"
        );
        assert_eq!(
            names_candidate_assertion(name),
            entry.kind == ClaimsMacroKind::PayloadEq,
            "{name} equality nomination"
        );
        assert_eq!(
            entry.payload_variant.is_some(),
            entry.kind != ClaimsMacroKind::Variant
        );
    }
    let by_kind = |kind| claims_macro_names(kind).collect::<Vec<_>>();
    assert_eq!(
        by_kind(ClaimsMacroKind::Variant),
        ["assert_err", "assert_none"]
    );
    assert_eq!(
        by_kind(ClaimsMacroKind::Payload),
        ["assert_ok", "assert_some"]
    );
    assert_eq!(
        by_kind(ClaimsMacroKind::PayloadEq),
        ["assert_ok_eq", "assert_some_eq"]
    );
    // The non-claims test-scoped names stay test-scoped, and an ordinary
    // trusted macro does not become so.
    assert!(is_test_scoped_trusted_macro("expect"));
    assert!(is_test_scoped_trusted_macro("expect_file"));
    assert!(!is_test_scoped_trusted_macro("assert_eq"));
    assert!(!is_claims_macro("assert_eq"));
    for (name, direction) in [
        ("assert_ok", "Ok"),
        ("assert_ok_eq", "Ok"),
        ("assert_some", "Some"),
        ("assert_some_eq", "Some"),
    ] {
        assert_eq!(claims_payload_variant(name), Some(direction));
    }
    assert!(names_candidate_assertion("::core::assert_eq"));
    assert!(names_candidate_assertion("std::debug_assert"));
    for path in [
        "claims::assert_ok_eq",
        "std::assert_some_eq",
        "other::assert_eq",
        "assert_err_eq",
    ] {
        assert!(
            !names_candidate_assertion(path),
            "{path} is not a candidate"
        );
    }
    assert_eq!(claims_payload_variant("assert_err_eq"), None);
    assert!(!TRUSTED_MACRO_NAMES.contains(&"assert_err_eq"));
}

#[test]
fn a_body_fingerprint_follows_the_text_exactly() {
    assert_eq!(BodyFingerprint::of(""), BodyFingerprint::of(""));
    assert_eq!(BodyFingerprint::of("é = 1;"), BodyFingerprint::of("é = 1;"));
    assert_ne!(BodyFingerprint::of(""), BodyFingerprint::of(" "));
    // Same length, one differing byte, and a multibyte character in place
    // of two ASCII bytes.
    assert_ne!(
        BodyFingerprint::of("n = 12;"),
        BodyFingerprint::of("n = 13;")
    );
    assert_ne!(BodyFingerprint::of("é"), BodyFingerprint::of("ab"));
}

/// #20274: a loop supplies no value of a name the test reads only under a
/// block import outside the loop; any other read keeps the column.
#[test]
fn a_name_read_only_from_a_block_import_has_no_loop_column() {
    let column = |body: &str| {
        constant_table_column(&format!("fn rows() {{\n    {body}\n}}\n"), "x").is_some()
    };
    let sibling = "{ use k::x; assert_eq!(cut(x), 3); }";
    for (label, body) in [
        ("loop after", format!("{sibling} for x in [0, 1] {{}}")),
        ("loop before", format!("for x in [0, 1] {{}} {sibling}")),
        (
            "nested block under the import",
            "{ use k::x; { assert_eq!(cut(x), 3); } } for x in [0, 1] {}".into(),
        ),
        (
            "grouped import",
            "{ use k::{x, y}; assert_eq!(cut(x), 3); } for x in [0, 1] {}".into(),
        ),
    ] {
        assert!(!column(&body), "{label}");
    }
    for (label, body) in [
        (
            "read in the loop",
            "for x in [0, 1] { assert_eq!(cut(x), 0); }".into(),
        ),
        (
            "read in the loop beside an imported read",
            format!("{sibling} for x in [0, 1] {{ assert_eq!(cut(x), 0); }}"),
        ),
        (
            "import inside the loop",
            "for x in [0, 1] { { use k::x; assert_eq!(cut(x), 3); } }".into(),
        ),
        (
            "read outside the importing block",
            "{ use k::x; } assert_eq!(cut(x), 3); for x in [0, 1] {}".into(),
        ),
        ("no read at all", "{ use k::x; } for x in [0, 1] {}".into()),
        (
            "glob import",
            "{ use k::*; assert_eq!(cut(x), 3); } for x in [0, 1] {}".into(),
        ),
        (
            "conditional import",
            "{ #[cfg(all())] use k::x; assert_eq!(cut(x), 3); } for x in [0, 1] {}".into(),
        ),
        (
            "macro handed the name",
            "{ use k::x; zero!(x); assert_eq!(cut(x), 0); } for x in [0, 1] {}".into(),
        ),
    ] {
        assert!(column(&body), "{label}");
    }
}
