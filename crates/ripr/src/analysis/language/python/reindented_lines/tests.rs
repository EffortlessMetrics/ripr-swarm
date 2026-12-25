use super::reindented_lines;
use crate::analysis::diff::{parse_unified_diff, reconstruct_old_source};
use std::collections::BTreeSet;

/// The re-indented lines of a file whose whole text the diff replaces:
/// `rows` is the diff body, one row per line, each starting with ` `, `+`
/// or `-`. `new` and `old` name the lines that have a finding.
fn quiet(rows: &[&str], new: &[usize], old: &[usize]) -> Result<Vec<usize>, String> {
    let side = |skip: char| {
        rows.iter()
            .filter(|row| !row.starts_with(skip))
            .map(|row| format!("{}\n", &row[1..]))
            .collect::<String>()
    };
    let (new_source, old_source) = (side('-'), side('+'));
    let diff = format!(
        "diff --git a/m.py b/m.py\n--- a/m.py\n+++ b/m.py\n@@ -1,{} +1,{} @@\n{}\n",
        old_source.lines().count(),
        new_source.lines().count(),
        rows.join("\n")
    );
    let files = parse_unified_diff(&diff);
    let changed = files.first().ok_or("the diff names no file")?;
    assert_eq!(
        reconstruct_old_source(&new_source, changed).as_deref(),
        Some(old_source.trim_end())
    );
    let set = |lines: &[usize]| lines.iter().copied().collect::<BTreeSet<_>>();
    Ok(reindented_lines(
        changed,
        &new_source,
        &old_source,
        &changed.aligned_counterparts(),
        &set(new),
        &set(old),
    )
    .into_iter()
    .map(|(new_line, _)| new_line)
    .collect())
}

const WRAPPED: [&str; 9] = [
    " def total(ready, items):",
    "-    kept = clean(items)",
    "-    log(kept)",
    "-    return sum(kept)",
    "+    if ready:",
    "+        kept = clean(items)",
    "+        log(kept)",
    "+        return sum(kept)",
    "+    return 0",
];

#[test]
fn a_body_wrapped_in_a_reported_if_is_quiet() -> Result<(), String> {
    assert_eq!(quiet(&WRAPPED, &[2, 3, 4, 5, 6], &[])?, [3, 4, 5]);
    Ok(())
}

#[test]
fn a_body_keeps_its_findings_when_the_new_if_has_none() -> Result<(), String> {
    assert_eq!(quiet(&WRAPPED, &[3, 4, 5, 6], &[])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_body_whose_if_was_removed_needs_the_finding_of_that_if() -> Result<(), String> {
    let rows = [
        " def total(ready, items):",
        "-    if ready:",
        "-        kept = clean(items)",
        "-        return sum(kept)",
        "+    kept = clean(items)",
        "+    return sum(kept)",
    ];
    assert_eq!(quiet(&rows, &[2, 3], &[2])?, [2, 3]);
    assert_eq!(quiet(&rows, &[2, 3], &[])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_line_that_leaves_an_if_that_stays_keeps_its_finding() -> Result<(), String> {
    let rows = [
        " def total(ready, items):",
        "     if ready:",
        "         log(items)",
        "-        return sum(items)",
        "+    return sum(items)",
    ];
    assert_eq!(quiet(&rows, &[2, 4], &[2, 4])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_line_that_moves_into_another_branch_keeps_its_finding() -> Result<(), String> {
    let rows = [
        " def total(ready, items):",
        "     if ready:",
        "         log(items)",
        "-    notify(items)",
        "+    else:",
        "+        notify(items)",
    ];
    assert_eq!(quiet(&rows, &[2, 5], &[])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_try_is_reported_through_any_of_its_headers() -> Result<(), String> {
    let rows = [
        " def load(path):",
        "-    return read(path)",
        "+    try:",
        "+        return read(path)",
        "+    except OSError:",
        "+        return None",
    ];
    assert_eq!(quiet(&rows, &[3, 4, 5], &[])?, [3]);
    assert_eq!(quiet(&rows, &[3, 5], &[])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_line_that_left_one_block_for_another_keeps_its_finding() -> Result<(), String> {
    let rows = [
        " def load(path, ready):",
        "-    if ready:",
        "-        return read(path)",
        "+    size = measure(path)",
        "+    while size:",
        "+        return read(path)",
    ];
    assert_eq!(quiet(&rows, &[2, 3, 4], &[2, 3])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn every_added_block_around_a_line_needs_a_finding() -> Result<(), String> {
    let rows = [
        " def load(paths, ready):",
        "-    read(paths)",
        "+    if ready:",
        "+        for path in paths:",
        "+            read(paths)",
    ];
    assert_eq!(quiet(&rows, &[2, 3, 4], &[])?, [4]);
    assert_eq!(quiet(&rows, &[2, 4], &[])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn a_call_argument_that_moves_into_another_call_keeps_its_finding() -> Result<(), String> {
    let rows = [
        " def load(paths, ready):",
        "     return first(",
        "-        read(paths),",
        "+        second(",
        "+            read(paths),",
        "+        ),",
        "     )",
    ];
    assert_eq!(quiet(&rows, &[2, 4], &[])?, Vec::<usize>::new());
    Ok(())
}

#[test]
fn text_inside_a_string_keeps_its_finding() -> Result<(), String> {
    let rows = [
        " def usage(ready):",
        "-    return \"\"\"",
        "-    use it",
        "-    \"\"\"",
        "+    if ready:",
        "+        return \"\"\"",
        "+        use it",
        "+        \"\"\"",
    ];
    assert_eq!(quiet(&rows, &[2, 3, 4, 5], &[])?, [3]);
    Ok(())
}

#[test]
fn a_line_after_a_backslash_keeps_its_finding() -> Result<(), String> {
    let rows = [
        " def total(ready, items):",
        "-    return 1 + \\",
        "-        sum(items)",
        "+    if ready:",
        "+        return 1 + \\",
        "+            sum(items)",
    ];
    assert_eq!(quiet(&rows, &[2, 3, 4], &[])?, [3]);
    Ok(())
}

#[test]
fn a_file_that_cannot_be_read_keeps_every_finding() -> Result<(), String> {
    let mut rows = WRAPPED.to_vec();
    rows.push(" text = 'open");
    assert_eq!(quiet(&rows, &[2, 3, 4, 5], &[])?, Vec::<usize>::new());
    Ok(())
}
