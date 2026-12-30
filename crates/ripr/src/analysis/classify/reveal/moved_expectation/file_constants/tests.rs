#![cfg(not(ripr_lib_test_skip = "analysis::classify::reveal"))]

use super::super::{declared_constant, mentions};
use super::{Arc, FILE_SCANS, FileConstants, PathBuf};

/// A diff can ask both sides of multiple assertions about the same file
/// across many probes. Each probe shares this run's reading (#13577).
#[test]
fn one_file_scan_for_repeated_hits_and_misses_across_probes() {
    let file = PathBuf::from("tests/limits.rs");
    let source: Arc<str> =
        "const WANT: u8 = LIMIT + 1; static OTHER: u8 = 0; fn t() { check(MISSING); }".into();
    let files = FileConstants::default();
    FILE_SCANS.take();
    for _ in 0..8 {
        let probe = files.clone();
        assert_eq!(
            probe.get(&file, &source, "WANT").as_deref(),
            Some("LIMIT + 1")
        );
        assert_eq!(probe.get(&file, &source, "OTHER").as_deref(), Some("0"));
        assert_eq!(probe.get(&file, &source, "MISSING"), None);
    }
    assert_eq!(FILE_SCANS.take(), 1);
}

#[test]
fn same_path_with_new_text_never_reuses_a_declaration() {
    let files = FileConstants::default();
    let file = PathBuf::from("tests/t.rs");
    let first: Arc<str> = "const WANT: u8 = ONE;".into();
    let second: Arc<str> = "static WANT: u8 = TWO; const MORE: u8 = THREE;".into();
    assert_eq!(files.get(&file, &first, "WANT").as_deref(), Some("ONE"));
    assert_eq!(files.get(&file, &second, "WANT").as_deref(), Some("TWO"));
    assert_eq!(files.get(&file, &second, "MORE").as_deref(), Some("THREE"));
    assert_eq!(files.get(&file, &first, "MORE"), None);
}

#[test]
fn a_masked_or_longer_name_cannot_hide_the_first_declaration() {
    let source: Arc<str> = r#"
        // const WANT: u8 = COMMENT;
        const MSG: &str = "static WANT: u8 = STRING;";
        const WANTED: u8 = LONGER;
        static /* gap */ WANT /* gap */ : u8 = FIRST;
        const WANT: u8 = SECOND;
    "#
    .into();
    let files = FileConstants::default();
    let file = PathBuf::from("tests/t.rs");
    assert_eq!(files.get(&file, &source, "WANT").as_deref(), Some("FIRST"));
    assert_eq!(files.get(&file, &source, "WAN"), None);
}

/// RIPR-SPEC-0035 (#20854) follows a test's own initializer before
/// deciding whether a production item of that name moved.
#[test]
fn file_and_single_name_reads_agree_on_every_mention() {
    for text in [
        "fn t() { check(WANT); } // const WANT: bool = true;\n",
        r#"const S: &str = "static WANT: T = WRONG;"; /* const X: T = Y; */"#,
        "static /* gap */ WANT\n: u8 = FIRST; const WANT: u8 = SECOND;",
        "const WANT: u8 = FIRST; static WANT: u8 = SECOND; const WANTED: u8 = 3;",
        "const étÉ: u8 = a::b::C; const Ω /* gap */ : u8 = 2; const _X: u8 = 1;",
        "static mut NAME: usize = 3; const r#type: usize = 1; nonconst OTHER: u8 = 0;",
        "make! { const X: u8 = 1; } const A: [u8; 1] = [2];",
        "extern { static NO_INIT: u8; } const NEXT: u8 = 3; const LAST: u8;",
        "const ODD::Ty = 0; const EMPTY: Ty = ; const NO_END: Ty = tail",
    ] {
        let files = FileConstants::default();
        let file = PathBuf::from("tests/source.rs");
        let source: Arc<str> = text.into();
        for mention in mentions(text) {
            let name = &mention.name;
            assert_eq!(
                files.get(&file, &source, name),
                declared_constant(text, name),
                "{name} in {text}"
            );
        }
    }
}
