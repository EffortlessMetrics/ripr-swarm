//! #23515: `toThrow(/bad/)` searches the message for plain text, so it pins a
//! changed message the way `toThrow('bad')` does.

use super::*;

/// The class of `new Error('<old>')` becoming `new Error('<new>')`, for one
/// check of the call that throws.
fn message_edit_class(old: &str, new: &str, check: &str) -> Result<ExposureClass, String> {
    use crate::analysis::diff::ChangedLine;
    let line = |message: &str| format!("    throw new Error('{message}');");
    let root = ts_unique_tempdir("throw-plain-regex")?;
    ts_write_file(
        &root.join("src/m.ts"),
        &format!(
            "export {} {{\n  if (n < 0) {{\n{}\n  }}\n  return 'fail';\n}}\n",
            if check.starts_with("await") {
                "async function grade(n: number): Promise<string>"
            } else {
                "function grade(n: number): string"
            },
            line(new)
        ),
    )?;
    ts_write_file(
        &root.join("tests/m.test.ts"),
        &format!(
            "import {{ expect, it }} from 'vitest';\nimport {{ grade }} from '../src/m';\nit('t', async () => {{\n  {check};\n}});\n"
        ),
    )?;
    let at = |text: String| ChangedLine {
        line: 3,
        new_side_line: 3,
        text,
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/m.ts"),
        added_lines: vec![at(line(new))],
        removed_lines: vec![at(line(old))],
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
        .map(|finding| finding.class)
        .ok_or_else(|| format!("{check}: expected a finding on the throw"))
}

#[test]
fn a_plain_pattern_reads_like_the_string() -> Result<(), String> {
    for (pattern, exposed) in [
        ("'bad v1.2'", true),
        ("/bad/", true),
        ("/bad v1\\.2/", true),
        ("/bad/u", true),
        // The test was written for the old message.
        ("/negative/", true),
        // Both messages, or neither, hold the text.
        ("/v1/", false),
        ("/other/", false),
        // More than plain text.
        ("/BAD/i", false),
        ("/bad v1.2/", false),
        ("/bad|worse/", false),
        ("/bad \\w+/", false),
    ] {
        let class = message_edit_class(
            "negative v1.2",
            "bad v1.2",
            &format!("expect(() => grade(-1)).toThrow({pattern})"),
        )?;
        assert_eq!(
            class == ExposureClass::Exposed,
            exposed,
            "{pattern}: {class:?}"
        );
    }
    for (pattern, exposed) in [("/bad/", true), ("/v1/", false)] {
        let class = message_edit_class(
            "negative v1.2",
            "bad v1.2",
            &format!("await expect(grade(-1)).rejects.toThrow({pattern})"),
        )?;
        assert_eq!(
            class == ExposureClass::Exposed,
            exposed,
            "rejects {pattern}: {class:?}"
        );
    }
    Ok(())
}
