//! A module-level data table edit is reached through the functions that read
//! the table (#16975): reach only, never a credit.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

type Check = Result<(), String>;

const TABLE: &str = "RULES = [(\"quiz\", \"quizzes\"), (\"ox\", \"oxen\")]\n";
const READER: &str = "\n\ndef plural(w):\n    for s, p in RULES :\n        if w == s :\n            return p\n    return w\n";
const TEST: &str = "from hostile.settings import plural\n\n\ndef test_plural():\n    assert plural(\"quiz\") == \"quizzes\"\n";

fn classify_table_edit(
    source: &str,
    test_source: &str,
    new: &str,
    old: &str,
) -> Result<Finding, String> {
    let file = Path::new("hostile/settings.py");
    let owners = extract_owners(file, source);
    let tests = extract_tests(Path::new("tests/test_settings.py"), test_source);
    let context = PythonNoBehaviorContext {
        sole_line_replacement: true,
        module_import_unshadowed: true,
        ..PythonNoBehaviorContext::default()
    };
    classify_change_with_context(
        file,
        1,
        new,
        Some(old),
        &owners,
        &tests,
        context,
        Some(source),
    )
    .ok_or_else(|| "the edit must yield a finding".to_string())
}

fn edit(source_tail: &str, test_source: &str) -> Result<Finding, String> {
    let new = TABLE.replace("quizzes", "quizzez");
    let source = format!("{new}{source_tail}");
    classify_table_edit(&source, test_source, new.trim_end(), TABLE.trim_end())
}

fn ensure(condition: bool, message: &str) -> Check {
    condition.then_some(()).ok_or_else(|| message.to_string())
}

#[test]
fn a_test_through_a_table_reader_reaches_the_edited_row() -> Check {
    let finding = edit(READER, TEST)?;
    ensure(
        finding.class == ExposureClass::WeaklyExposed,
        &format!("reach through the reader, never exposed: {finding:?}"),
    )?;
    ensure(
        !finding.related_tests.is_empty(),
        "the reader's test is related",
    )
}

#[test]
fn a_test_through_a_caller_of_a_table_reader_reaches_the_edited_row() -> Check {
    let source = format!("{READER}\n\ndef api(w):\n    return plural(w).upper()\n");
    let test = "from hostile.settings import api\n\n\ndef test_api():\n    assert api(\"quiz\") == \"QUIZZES\"\n";
    let finding = edit(&source, test)?;
    ensure(
        finding.class == ExposureClass::WeaklyExposed && !finding.related_tests.is_empty(),
        &format!("{finding:?}"),
    )
}

#[test]
fn an_edit_to_a_row_no_tested_input_selects_is_never_exposed() -> Check {
    let new = TABLE.replace("oxen", "oxenn");
    let source = format!("{new}{READER}");
    let finding = classify_table_edit(&source, TEST, new.trim_end(), TABLE.trim_end())?;
    ensure(
        finding.class != ExposureClass::Exposed,
        &format!("{finding:?}"),
    )
}

#[test]
fn a_table_no_function_reads_keeps_the_heuristic_result() -> Check {
    let finding = edit("\n\ndef plural(w):\n    return w\n", TEST)?;
    ensure(
        finding.class == ExposureClass::StaticUnknown,
        &format!("{finding:?}"),
    )
}

#[test]
fn a_reader_no_test_calls_keeps_the_heuristic_result() -> Check {
    let source = format!("{READER}\n\ndef other(w):\n    return w\n");
    let test = "from hostile.settings import other\n\n\ndef test_other():\n    assert other(\"quiz\") == \"quiz\"\n";
    let finding = edit(&source, test)?;
    ensure(
        finding.class == ExposureClass::StaticUnknown,
        &format!("{finding:?}"),
    )
}

#[test]
fn a_reader_that_shadows_the_table_name_is_not_a_reader() -> Check {
    for tail in [
        "\n\ndef plural(w, RULES=()):\n    for s, p in RULES :\n        if w == s :\n            return p\n    return w\n",
        "\n\ndef plural(w):\n    RULES = [(\"a\", \"b\")]\n    for s, p in RULES :\n        if w == s :\n            return p\n    return w\n",
    ] {
        let finding = edit(tail, TEST)?;
        ensure(
            finding.class == ExposureClass::StaticUnknown,
            &format!("{finding:?}"),
        )?;
    }
    Ok(())
}

#[test]
fn a_rebound_table_is_not_followed() -> Check {
    let source = format!("RULES = RULES + [(\"a\", \"b\")]\n{READER}");
    let finding = edit(&source, TEST)?;
    ensure(
        finding.class == ExposureClass::StaticUnknown,
        &format!("{finding:?}"),
    )
}

#[test]
fn an_annotated_multiline_table_with_an_additive_mutator_is_still_reached() -> Check {
    let table = "RULES: list = [\n    (\"quiz\", \"quizzez\"),\n    (\"ox\", \"oxen\"),\n]\n";
    let old = "RULES: list = [\n    (\"quiz\", \"quizzes\"),\n    (\"ox\", \"oxen\"),\n]\n";
    let add = "\n\ndef add(a, b):\n    RULES.insert(0, (a, b))\n";
    let source = format!("{table}{add}{READER}");
    let file = Path::new("hostile/settings.py");
    let owners = extract_owners(file, &source);
    let tests = extract_tests(Path::new("tests/test_settings.py"), TEST);
    let context = PythonNoBehaviorContext {
        sole_line_replacement: true,
        module_import_unshadowed: true,
        ..PythonNoBehaviorContext::default()
    };
    let finding = classify_change_with_context(
        file,
        2,
        "    (\"quiz\", \"quizzez\"),",
        Some("    (\"quiz\", \"quizzes\"),"),
        &owners,
        &tests,
        context,
        Some(&source),
    )
    .ok_or_else(|| format!("no finding for {old}"))?;
    ensure(
        finding.class == ExposureClass::WeaklyExposed,
        &format!("{finding:?}"),
    )
}

#[test]
fn a_reader_that_aliases_or_removes_rows_is_not_followed() -> Check {
    for tail in [
        "\n\ndef plural(w):\n    rows = RULES\n    return dict(rows).get(w, w)\n",
        "\n\ndef plural(w):\n    RULES.pop()\n    return w\n",
    ] {
        let finding = edit(tail, TEST)?;
        ensure(
            finding.class == ExposureClass::StaticUnknown,
            &format!("{finding:?}"),
        )?;
    }
    Ok(())
}

#[test]
fn every_changed_row_of_one_table_shares_one_parse_and_reader_scan() -> Check {
    use super::table_readers::{FILE_BUILDS, TableReaderMemo, table_readers};
    let source = format!(
        "RULES = [\n    (\"a\", \"b\"),\n    (\"c\", \"d\"),\n    (\"e\", \"f\"),\n]\n{READER}"
    );
    let file = Path::new("hostile/settings.py");
    let owners = extract_owners(file, &source);
    let tests = extract_tests(Path::new("tests/test_settings.py"), TEST);
    let module = owners
        .iter()
        .find(|owner| owner.is_module_owner())
        .ok_or("module owner")?;
    FILE_BUILDS.with(|builds| builds.set(0));
    let mut memo = TableReaderMemo::default();
    for line in [2, 3, 4, 2, 3, 4] {
        let readers = table_readers(&mut memo, module, line, &source, &owners, &tests);
        ensure(
            readers.len() == 1 && readers[0].name == "plural",
            &format!("line {line} must reach the one reader: {}", readers.len()),
        )?;
    }
    let outside = table_readers(&mut memo, module, 9, &source, &owners, &tests);
    ensure(
        outside.is_empty(),
        "a line outside the table has no readers",
    )?;
    let builds = FILE_BUILDS.with(std::cell::Cell::get);
    ensure(
        builds == 1,
        &format!("one file build per run, saw {builds}"),
    )
}
