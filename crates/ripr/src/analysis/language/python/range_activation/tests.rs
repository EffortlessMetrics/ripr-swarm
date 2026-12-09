#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
#[test]
fn changed_range_owner_line_count_bounds() -> Result<(), String> {
    let source = "def sum_to(n):\n    return n\n";
    let mut owner =
        super::super::owners_tests::extract_owners(std::path::Path::new("src/subject.py"), source)
            .into_iter()
            .find(|owner| owner.name == "sum_to")
            .ok_or("owner missing")?;
    assert_eq!(
        super::owner_source_slice(&owner, source).as_deref(),
        Some(source.trim_end())
    );
    for (start, end) in [(0, usize::MAX), (usize::MAX, usize::MAX), (4, 3)] {
        owner.start_line = start;
        owner.end_line = end;
        assert!(
            super::owner_source_slice(&owner, source).is_none(),
            "{start}..{end}"
        );
    }
    Ok(())
}
