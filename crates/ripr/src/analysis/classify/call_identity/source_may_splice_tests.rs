#![cfg(not(ripr_lib_test_skip = "analysis::classify::call_identity"))]
use super::{
    renamed_type_call_names_owner, reset_source_may_splice_item_walks_for_test,
    source_may_splice_item_walks_for_test, source_may_splice_items, source_may_splice_items_in,
};
use crate::analysis::classify::related_tests::{
    RelatedTestCandidateIndex, find_related_tests_with_candidate_index,
};
use crate::analysis::rust_index::{RustIndex, summarize_file};
use crate::analysis::syntax::run_memo;
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation, SymbolId};
use std::path::PathBuf;

#[test]
fn splice_scan_is_walked_once_per_source_and_flags_in_a_run_scope() {
    let clean = "#[test]\nfn t() { assert_eq!(S0::new(), 0); }\n";
    let splices = "macro_rules! m { () => {}; }\n#[test]\nfn t() { assert_eq!(S0::new(), 0); }\n";
    let item_position_only =
        "lazy_static::lazy_static! { static ref FOO: i32 = 0; }\n#[test]\nfn t() {}\n";
    let walks = source_may_splice_item_walks_for_test;
    reset_source_may_splice_item_walks_for_test();
    for _ in 0..5 {
        assert!(!source_may_splice_items(clean, true));
        assert!(source_may_splice_items(splices, true));
    }
    assert_eq!(
        walks(),
        10,
        "outside a run memo scope every ask walks the file"
    );

    let _scope = run_memo::enter();
    reset_source_may_splice_item_walks_for_test();
    for _ in 0..5 {
        assert!(!source_may_splice_items(clean, true));
        assert!(source_may_splice_items(splices, true));
    }
    assert_eq!(walks(), 2, "one walk per distinct source inside the scope");

    reset_source_may_splice_item_walks_for_test();
    let with_item = source_may_splice_items_in(item_position_only, true, false);
    let without_item = source_may_splice_items_in(item_position_only, false, false);
    assert!(with_item);
    assert!(!without_item);
    assert_eq!(
        walks(),
        2,
        "item-position and native-host flags are separate memo keys"
    );
    reset_source_may_splice_item_walks_for_test();
    for _ in 0..3 {
        assert_eq!(
            source_may_splice_items_in(item_position_only, true, false),
            with_item
        );
        assert_eq!(
            source_may_splice_items_in(item_position_only, false, false),
            without_item
        );
    }
    assert_eq!(
        walks(),
        0,
        "the run memo serves repeat flag combinations without re-walking"
    );
}

#[test]
fn many_same_named_new_owners_share_one_splice_scan_per_test_file() -> Result<(), String> {
    const COUNT: usize = 36;
    let (index, owner_slots) = many_new_fixture(COUNT);
    let candidate_index = RelatedTestCandidateIndex::new(&index);
    let _scope = run_memo::enter();
    reset_source_may_splice_item_walks_for_test();

    for at in owner_slots {
        let needle = format!("S{at}");
        let owner = index
            .functions()
            .iter()
            .find(|function| function.name == "new" && function.id.0.contains(&needle))
            .ok_or_else(|| format!("S{at}::new must be indexed"))?;
        let probe = new_probe("src/lib.rs", at);
        let _related = find_related_tests_with_candidate_index(
            &probe,
            Some(owner),
            &index,
            true,
            None,
            None,
            &candidate_index,
        );
    }

    let walks = source_may_splice_item_walks_for_test();
    if walks > 2 {
        return Err(format!(
            "expected O(files) splice scans, got {walks} for {COUNT} owners x {COUNT} candidate tests"
        ));
    }
    if walks >= COUNT {
        return Err(format!(
            "without memo this fixture walks at least once per owner ({COUNT}); got {walks}"
        ));
    }
    Ok(())
}

#[test]
fn splice_and_non_splice_files_keep_distinct_verdicts_under_memoization() -> Result<(), String> {
    let clean = "#[test]\nfn t() { assert_eq!(1, 1); }\n";
    let splices = "macro_rules! gen { () => {}; }\n#[test]\nfn t() {}\n";
    let splice_lib = "\
macro_rules! gen { () => {}; }\n\
pub struct S0;\n\
impl S0 { pub fn new() -> u64 { 0 } }\n";
    let splice_index = single_lib_index(splice_lib);

    let _scope = run_memo::enter();
    reset_source_may_splice_item_walks_for_test();
    assert!(!source_may_splice_items(clean, true));
    assert!(source_may_splice_items(splices, true));
    assert_eq!(source_may_splice_item_walks_for_test(), 2);
    reset_source_may_splice_item_walks_for_test();
    for _ in 0..5 {
        assert!(!source_may_splice_items(clean, true));
        assert!(source_may_splice_items(splices, true));
    }
    assert_eq!(source_may_splice_item_walks_for_test(), 0);

    let mut splice_index = splice_index;
    let test_source =
        "macro_rules! gen { () => {}; }\n#[test]\nfn t() { assert_eq!(S0::new(), 0); }\n";
    let test_facts = summarize_file(PathBuf::from("tests/t.rs"), test_source.to_string());
    splice_index.extend_tests(test_facts.tests.iter().cloned());
    splice_index.insert_file_only(PathBuf::from("tests/t.rs"), test_facts);
    let owner = splice_index
        .functions()
        .iter()
        .find(|function| function.name == "new")
        .ok_or_else(|| "owner `new` must be indexed".to_string())?;
    let test = splice_index
        .tests()
        .iter()
        .find(|test| test.name == "t")
        .ok_or_else(|| "test `t` must be indexed".to_string())?;
    if !source_may_splice_items(test_source, true) {
        return Err("fixture test file should splice".to_string());
    }
    if renamed_type_call_names_owner(&splice_index, owner, test) {
        return Err("splice files refuse renamed-type credit".to_string());
    }
    Ok(())
}

fn single_lib_index(source: &str) -> RustIndex {
    let mut index = RustIndex::default();
    index.package_names.insert("fixture".to_string());
    let facts = summarize_file(PathBuf::from("src/lib.rs"), source.to_string());
    index.extend_functions(facts.functions.iter().cloned());
    index.extend_tests(facts.tests.iter().cloned());
    index.insert_file_only(PathBuf::from("src/lib.rs"), facts);
    crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
    index
}

fn many_new_fixture(count: usize) -> (RustIndex, Vec<usize>) {
    let mut lib = String::new();
    let mut test_source = String::new();
    for at in 0..count {
        let type_name = format!("S{at}");
        lib.push_str(&format!(
            "pub struct {type_name};\nimpl {type_name} {{ pub fn new() -> u64 {{ {at} }} }}\n"
        ));
        test_source.push_str(&format!(
            "#[test]\nfn t{at}() {{ assert_eq!({type_name}::new(), {at}); }}\n"
        ));
    }

    let mut index = RustIndex::default();
    index.package_names.insert("many_new".to_string());
    for (path, text) in [
        ("src/lib.rs", lib.as_str()),
        ("tests/t.rs", test_source.as_str()),
    ] {
        let facts = summarize_file(PathBuf::from(path), text.to_string());
        index.extend_functions(facts.functions.iter().cloned());
        index.extend_tests(facts.tests.iter().cloned());
        index.insert_file_only(PathBuf::from(path), facts);
    }
    crate::analysis::facts::compose_fixture_source_roles(&mut index, std::path::Path::new(""));
    let owner_slots = (0..count).collect();
    (index, owner_slots)
}

fn new_probe(file: &str, at: usize) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId(format!("probe:new:{at}")),
        location: SourceLocation::new(file, 2, 1),
        owner: Some(SymbolId(format!("{file}::impl S{at}::new"))),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: Some(format!("S{at}::new()")),
        expression: format!("S{at}::new()"),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}
