//! A constant written to a function-local inside a branch of a loop
//! (#20851). Each case extracts the real owner and names the changed line.

use super::assigned_field_return::loop_local_write;
use super::*;

/// The written target and value on the one line that holds `changed`, and
/// whether the owner returns only that local.
fn read(source: &str, changed: &str) -> Option<(String, String, bool)> {
    let owner = extract_owners(Path::new("src/scan.ts"), source)
        .into_iter()
        .find(|owner| owner.name == "scan")?;
    let line = source.lines().position(|text| text.trim() == changed)? + 1;
    let write = loop_local_write(&owner, line)?;
    Some((write.target, write.value, write.initial.is_some()))
}

fn scan(body: &str, returned: &str) -> String {
    format!(
        "export function scan(text: string) {{\n  let count = 0;\n  let closed = false;\n  const token = {{ closed: false }};\n  for (const ch of text) {{\n{body}\n    if (!closed) count += 1;\n  }}\n  return {returned};\n}}\n"
    )
}

fn found(target: &str, value: &str) -> Option<(String, String, bool)> {
    Some((target.to_string(), value.to_string(), false))
}

#[test]
fn a_constant_written_in_a_branch_of_a_loop_is_read() {
    let branch = |write: &str| scan(&format!("    if (ch) {{\n      {write}\n    }}"), "count");
    for (write, target, value) in [
        ("closed = true;", "closed", "true"),
        ("closed = token.closed = true;", "closed", "true"),
        ("token.closed = true;", "token.closed", "true"),
        ("count = -1;", "count", "-1"),
        ("closed = undefined;", "closed", "undefined"),
    ] {
        assert_eq!(read(&branch(write), write), found(target, value), "{write}");
    }
    let switch = scan(
        "    switch (ch) {\n      case \"]\":\n        closed = true;\n        break;\n    }",
        "count",
    );
    assert_eq!(read(&switch, "closed = true;"), found("closed", "true"));
    let arrow = "export const scan = (text: string) => {\n  let closed = false;\n  while (text) {\n    if (text[0]) {\n      closed = true;\n    }\n  }\n  return closed ? 1 : 2;\n};\n";
    assert_eq!(read(arrow, "closed = true;"), found("closed", "true"));
}

#[test]
fn a_write_outside_a_loop_branch_is_not_read() {
    // Every iteration writes it.
    assert_eq!(
        read(&scan("    closed = true;", "count"), "closed = true;"),
        None
    );
    // A branch around the loop, not inside it.
    let around = "export function scan(text: string) {\n  let closed = false;\n  if (text) {\n    for (const ch of text) {\n      closed = true;\n    }\n  }\n  return closed;\n}\n";
    assert_eq!(read(around, "closed = true;"), None);
    // No loop at all.
    let plain = "export function scan(text: string) {\n  let closed = false;\n  if (text) {\n    closed = true;\n  }\n  return closed;\n}\n";
    assert_eq!(read(plain, "closed = true;"), None);
    // Inside a nested function.
    let nested = scan(
        "    if (ch) {\n      run(() => {\n        closed = true;\n      });\n    }",
        "count",
    );
    assert_eq!(read(&nested, "closed = true;"), None);
}

#[test]
fn a_target_that_is_not_the_owners_own_local_is_not_read() {
    let branch = |write: &str| scan(&format!("    if (ch) {{\n      {write}\n    }}"), "count");
    for write in [
        "outer = true;",
        "text = \"\";",
        "this.closed = true;",
        "make().closed = true;",
    ] {
        assert_eq!(read(&branch(write), write), None, "{write}");
    }
    // The nested function's parameter shares the name.
    let shadowed = scan(
        "    if (ch) {\n      closed = true;\n    }\n    run((closed: boolean) => closed);",
        "count",
    );
    assert_eq!(read(&shadowed, "closed = true;"), None);
}

#[test]
fn a_computed_value_or_a_compound_write_is_not_read() {
    let branch = |write: &str| scan(&format!("    if (ch) {{\n      {write}\n    }}"), "count");
    for write in [
        "count = count + 1;",
        "count += 1;",
        "closed = ch === \"]\";",
        "count++;",
    ] {
        assert_eq!(read(&branch(write), write), None, "{write}");
    }
}

#[test]
fn the_initial_value_is_kept_only_for_a_sole_write_the_owner_returns() {
    let branch = "    if (ch) {\n      closed = true;\n    }";
    let initial = |source: &str| read(source, "closed = true;").map(|(_, _, initial)| initial);
    assert_eq!(initial(&scan(branch, "closed")), Some(true));
    assert_eq!(initial(&scan(branch, "count")), Some(false));
    assert_eq!(initial(&scan(branch, "!closed")), Some(false));
    // Another write can give the same result.
    let twice = scan(
        &format!("{branch}\n    if (count) closed = !closed;"),
        "closed",
    );
    assert_eq!(initial(&twice), Some(false));
    let nested = scan(
        &format!("{branch}\n    run(() => {{ closed = !ch; }});"),
        "closed",
    );
    assert_eq!(initial(&nested), Some(false));
    // Another return can give the same result.
    let early = scan(&format!("{branch}\n    if (count) return true;"), "closed");
    assert_eq!(initial(&early), Some(false));
}

/// The class of `closed = true` edited to `closed = false` in an owner that
/// returns only `closed`, under one test with this body.
fn edited_flag_class(label: &str, test_body: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    let source = "export function hasClose(text: string): boolean {\n  let closed = false;\n  for (const ch of text) {\n    if (ch === \"]\") {\n      closed = false;\n    }\n  }\n  return closed;\n}\n";
    ts_write_file(&root.join("src/scan.ts"), source)?;
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ hasClose }} from \"../src/scan\";\n\ntest(\"x\", async () => {{\n{test_body}\n}});\n"
    );
    ts_write_file(&root.join("test/scan.test.ts"), &test)?;
    let edit = |text: &str| crate::analysis::diff::ChangedLine {
        line: 5,
        text: text.to_string(),
        new_side_line: 5,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/scan.ts"),
        added_lines: vec![edit("      closed = false;")],
        removed_lines: vec![edit("      closed = true;")],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == 5)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

/// #20988: a local that only holds the owner's result is that result.
#[test]
fn a_stored_result_witnesses_the_write_as_the_direct_call_does() -> Result<(), String> {
    for (label, body) in [
        ("loop-direct", "  expect(hasClose(\"a]\")).toBe(true);"),
        (
            "loop-stored",
            "  const r = hasClose(\"a]\");\n  expect(r).toBe(true);",
        ),
        (
            "loop-stored-await",
            "  const r = await hasClose(\"a]\");\n  expect(r).toBe(true);",
        ),
    ] {
        assert_eq!(
            edited_flag_class(label, body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_local_that_is_not_the_plain_result_does_not_witness_the_write() -> Result<(), String> {
    for (label, body) in [
        // The initial value: no write is needed to return it.
        (
            "loop-stored-initial",
            "  const r = hasClose(\"a\");\n  expect(r).toBe(false);",
        ),
        (
            "loop-stored-rewritten",
            "  let r = hasClose(\"a\");\n  r = true;\n  expect(r).toBe(true);",
        ),
        (
            "loop-stored-negated",
            "  const r = !hasClose(\"a\");\n  expect(r).toBe(true);",
        ),
        (
            "loop-stored-combined",
            "  const r = hasClose(\"a\") || true;\n  expect(r).toBe(true);",
        ),
    ] {
        assert_ne!(
            edited_flag_class(label, body)?,
            ExposureClass::Exposed,
            "{body}"
        );
    }
    Ok(())
}

const PARSED: &str = "export function scan(text: string): { open: boolean; size: number } {\n  let open = false;\n  let size = 0;\n  for (const ch of text) {\n    if (ch === \"[\") {\n      open = false;\n    }\n    size += 1;\n  }\n  return { open, size };\n}\n\nexport function describeText(text: string): string {\n  return scan(text).open ? \"open\" : \"closed\";\n}\n";
const PARSED_LINE: usize = 6;

/// The class of `open = true;` changed to `open = false;` under `tests`.
fn class_under(label: &str, tests: &str) -> Result<ExposureClass, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/scan.ts"), PARSED)?;
    let test = format!(
        "import {{ expect, test }} from \"vitest\";\nimport {{ scan, describeText }} from \"../src/scan\";\n\n{tests}\n"
    );
    ts_write_file(&root.join("test/scan.test.ts"), &test)?;
    let edit = |text: &str| crate::analysis::diff::ChangedLine {
        line: PARSED_LINE,
        text: text.to_string(),
        new_side_line: PARSED_LINE,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/scan.ts"),
        added_lines: vec![edit("      open = false;")],
        removed_lines: vec![edit("      open = true;")],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == PARSED_LINE)
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

/// The owner's own test misses the edit. A test of its caller can still
/// notice it, so the finding is unknown then, and weak when no test asserts
/// on the caller.
#[test]
fn a_tested_caller_leaves_a_loop_local_write_unknown() -> Result<(), String> {
    let own = "test(\"own\", () => { expect(scan(\"ab\")).toEqual({ open: false, size: 2 }); });";
    let caller = "test(\"caller\", () => { expect(describeText(\"a[\")).toBe(\"open\"); });";
    assert_eq!(
        class_under("loop-write-own", own)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class_under("loop-write-caller", &format!("{own}\n{caller}"))?,
        ExposureClass::StaticUnknown
    );
    Ok(())
}
