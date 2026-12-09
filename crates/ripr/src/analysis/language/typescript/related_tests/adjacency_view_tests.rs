#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

/// The lazily derived per-module views must hold exactly the sorted,
/// de-duplicated multiset the resolvers used to collect by scanning all
/// of `star_edges` / `entries` per frame (#11676): the indexed fast path
/// is only sound if it cannot diverge from the raw scan it replaced.
#[test]
fn star_sources_view_matches_the_raw_scan() {
    let index = ReExportIndex::from_parts(
        vec![],
        vec![
            ("barrel".to_string(), "b".to_string()),
            ("barrel".to_string(), "a".to_string()),
            ("barrel".to_string(), "c".to_string()),
            ("a".to_string(), "leaf1".to_string()),
        ],
        vec![],
    );
    let mut expected: Vec<String> = index
        .star_edges
        .iter()
        .filter(|(from, _)| from == "barrel")
        .map(|(_, to)| to.clone())
        .collect();
    expected.sort();
    expected.dedup();
    assert_eq!(index.star_sources("barrel"), expected.as_slice());
    assert_eq!(index.star_sources("unstarred"), &[] as &[String]);
    // Modules whose only edge is incoming have no sources.
    assert_eq!(index.star_sources("leaf1"), &[] as &[String]);
}

#[test]
fn entry_names_view_matches_the_raw_scan() {
    let index = ReExportIndex::from_parts(
        vec![
            (
                ("m".to_string(), "z".to_string()),
                ("z".to_string(), "m".to_string()),
            ),
            (
                ("m".to_string(), "a".to_string()),
                ("a".to_string(), "m".to_string()),
            ),
            (
                ("other".to_string(), "x".to_string()),
                ("x".to_string(), "other".to_string()),
            ),
        ],
        vec![],
        vec![],
    );
    let mut expected: Vec<String> = index
        .entries
        .keys()
        .filter(|(source, _)| source == "m")
        .map(|(_, name)| name.clone())
        .collect();
    expected.sort();
    expected.dedup();
    assert_eq!(index.entry_names("m"), expected.as_slice());
    assert_eq!(index.entry_names("noentries"), &[] as &[String]);
}
