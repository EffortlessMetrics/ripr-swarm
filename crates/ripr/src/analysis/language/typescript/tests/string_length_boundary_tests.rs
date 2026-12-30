//! RIPR-SPEC-0027: the length belongs to the receiver's argument (#11137).

use super::*;

fn length_finding(
    label: &str,
    arguments: &str,
    length: usize,
    pad: &str,
    prefix: &str,
) -> Result<Finding, String> {
    let added =
        format!("  if (typeof str !== 'string' || str.length === 0 || str.length >= {length}) {{");
    let source = format!(
        "export function parse(str: string, {pad}): number {{\n{prefix}\n{added}\n    throw new Error('invalid');\n  }}\n  return 1;\n}}\n"
    );
    analyze_length(label, arguments, &source, added)
}

fn analyze_length(
    label: &str,
    arguments: &str,
    source: &str,
    added: String,
) -> Result<Finding, String> {
    let body = format!("expect(parse({arguments})).toBe(1);");
    analyze_test_body(label, &body, source, added)
}

fn analyze_test_body(
    label: &str,
    body: &str,
    source: &str,
    added: String,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/parse.ts"), source)?;
    ts_write_file(
        &root.join("tests/parse.test.ts"),
        &format!("import {{ parse }} from '../src/parse';\nit('parses', () => {{ {body} }});\n"),
    )?;
    let line = |text| crate::analysis::diff::ChangedLine {
        line: 3,
        text,
        new_side_line: 3,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/parse.ts"),
        removed_lines: vec![line(added.replace(">=", ">"))],
        added_lines: vec![line(added)],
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
        .find(|finding| finding.probe.location.line == 3)
        .ok_or_else(|| format!("{label}: no finding for the comparison"))
}

#[test]
fn literal_string_matches_only_the_changed_length() -> Result<(), String> {
    let hundred = format!("'{}1', ''", "0".repeat(99));
    let finding = length_finding("hundred", &hundred, 100, "pad: string", "")?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    for (label, args) in [
        ("ascii", "'ab', ''"),
        ("utf16", "\"🦀\", ''"),
        ("optional-call", "'a'?.repeat(2), ''"),
    ] {
        let finding = length_finding(label, args, 2, "pad: string", "")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn only_the_stable_receiver_can_supply_a_literal_length() -> Result<(), String> {
    let rebound = length_finding("default-write", "'ab'", 2, "pad = (str = 'a')", "")?;
    assert_ne!(
        rebound.class,
        ExposureClass::Exposed,
        "{:?}",
        rebound.missing
    );
    for (label, args, prefix) in [
        ("near", "'a', ''", ""),
        ("past", "'abc', ''", ""),
        ("wrong-position", "'a', 'ab'", ""),
        ("escaped", "'\\n', ''", ""),
        ("joined-short", "'a' + '', ''", ""),
        ("joined-name", "'a' + tail, ''", ""),
        ("repeat-short", "'a'.repeat(1), ''", ""),
        ("repeat-long", "'ab'.repeat(2), ''", ""),
        ("repeat-name", "'a'.repeat(count), ''", ""),
        ("repeat-negative", "'a'.repeat(-2), ''", ""),
        ("template-name", "`a${tail}`, ''", ""),
        ("tagged", "String.raw`ab`, ''", ""),
        ("wrong-position-repeat", "'a', 'a'.repeat(2)", ""),
        ("reassigned", "'ab', ''", "  str = 'a';"),
        ("escaped-name", "'ab', ''", r"  \u0073tr = 'a';"),
        ("arguments", "'ab', ''", "  arguments[0] = 'a';"),
        ("eval", "'ab', ''", "  eval(\"str = 'a'\");"),
    ] {
        let finding = length_finding(label, args, 2, "pad: string", prefix)?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|note| note.contains("str.length == 2")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_bare_arrow_parameter_does_not_borrow_parentheses_from_the_body() -> Result<(), String> {
    for (label, args, header, prefix, expected) in [
        ("plain", "'ab'", "str =>", "", ExposureClass::Exposed),
        ("short", "'a'", "str =>", "", ExposureClass::WeaklyExposed),
        (
            "rebound",
            "'ab'",
            "str =>",
            "  str = 'a';",
            ExposureClass::WeaklyExposed,
        ),
        (
            "arrow-default",
            "'ab'",
            "(str, pad = (str = 'a')) =>",
            "",
            ExposureClass::WeaklyExposed,
        ),
    ] {
        let added = "  if (str.length >= 2) {";
        let source = format!(
            "export const parse = {header} {{\n{prefix}\n{added}\n    return 0;\n  }}\n  return 1;\n}};\n"
        );
        let finding = analyze_length(label, args, &source, added.to_string())?;
        assert_eq!(finding.class, expected, "{label}: {:?}", finding.missing);
    }
    Ok(())
}

#[test]
fn a_string_built_from_literals_reaches_the_length_it_spells() -> Result<(), String> {
    // #20342 (vercel/ms `parse`): the forms a person writes for 100 characters.
    for (label, args, length) in [
        ("repeat", "'1'.repeat(100), ''", 100),
        ("repeat-pair", "\"ab\".repeat(50), ''", 100),
        ("template", "`${'0'.repeat(99)}1`, ''", 100),
        ("joined", "'0'.repeat(99) + '1', ''", 100),
        ("grouped", "('0'.repeat(99) + '1'), ''", 100),
        ("plain-template", "`ab`, ''", 2),
        // The escape is one character.
        ("escape", "'a\\n', ''", 2),
        // The old line returns and the new one throws (#21437).
        ("other-method", "'ab'.padEnd(2), ''", 2),
    ] {
        let finding = length_finding(label, args, length, "pad: string", "")?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

#[test]
fn a_local_bound_once_to_such_a_string_is_read_through() -> Result<(), String> {
    let added = "  if (typeof str !== 'string' || str.length === 0 || str.length >= 100) {";
    let source = format!(
        "export function parse(str: string): number {{\n\n{added}\n    throw new Error('invalid');\n  }}\n  return 1;\n}}\n"
    );
    for (label, setup, expected) in [
        (
            "const",
            "const longest = '1'.repeat(100);",
            ExposureClass::Exposed,
        ),
        (
            "short",
            "const longest = '1'.repeat(98);",
            ExposureClass::WeaklyExposed,
        ),
        (
            "let",
            "let longest = '1'.repeat(100); longest = 'a';",
            ExposureClass::WeaklyExposed,
        ),
        (
            "computed",
            "const longest = '1'.repeat(size());",
            ExposureClass::WeaklyExposed,
        ),
        (
            "shadowed",
            // The inner name ends with its block.
            "const longest = '1'.repeat(100); { const longest = 'a'; use(longest); }",
            ExposureClass::Exposed,
        ),
    ] {
        let test = format!("{setup} expect(parse(longest)).toBe(1);");
        let finding = analyze_test_body(label, &test, &source, added.to_string())?;
        assert_eq!(finding.class, expected, "{label}: {:?}", finding.missing);
    }
    Ok(())
}
