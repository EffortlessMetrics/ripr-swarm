//! RIPR-SPEC-0027: the length belongs to the receiver's argument (#11137).

use super::*;

fn length_finding(
    label: &str,
    arguments: &str,
    length: usize,
    prefix: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let added =
        format!("  if (typeof str !== 'string' || str.length === 0 || str.length >= {length}) {{");
    let source = format!(
        "export function parse(str: string, pad: string): number {{\n{prefix}\n{added}\n    throw new Error('invalid');\n  }}\n  return 1;\n}}\n"
    );
    ts_write_file(&root.join("src/parse.ts"), &source)?;
    ts_write_file(
        &root.join("tests/parse.test.ts"),
        &format!(
            "import {{ parse }} from '../src/parse';\nit('parses', () => {{ expect(parse({arguments})).toBe(1); }});\n"
        ),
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
    let finding = length_finding("hundred", &hundred, 100, "")?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    for (label, args) in [("ascii", "'ab', ''"), ("utf16", "\"🦀\", ''")] {
        let finding = length_finding(label, args, 2, "")?;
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
    for (label, args, prefix) in [
        ("near", "'a', ''", ""),
        ("past", "'abc', ''", ""),
        ("wrong-position", "'a', 'ab'", ""),
        ("escaped", "'\\n', ''", ""),
        ("joined", "'a' + 'b', ''", ""),
        ("reassigned", "'ab', ''", "  str = 'a';"),
    ] {
        let finding = length_finding(label, args, 2, prefix)?;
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
