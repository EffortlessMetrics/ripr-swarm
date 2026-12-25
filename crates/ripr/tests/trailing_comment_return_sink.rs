//! #20419: a comment that ends the changed return line is not part of the
//! returned expression. `Some(0) // note` and `Some(0) /* note */` read the
//! same as `Some(0)`; a comment marker inside a string literal is text.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const SIGNATURE: &str = "pub fn label(txt: &str) -> Option<usize> {";
const OLD_TAIL: &str = "    Some(txt.len())";

/// The sorted classes of the return-value findings on the changed tail line,
/// for an owner whose tail becomes `new_tail` under the one test `assertion`.
fn return_value_classes(
    name: &str,
    new_tail: &str,
    assertion: &str,
) -> Result<Vec<String>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("trailing_comment_return_sink")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"trailing_comment_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let source = format!(
        "{SIGNATURE}\n{new_tail}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn label_is_pinned() {{\n        {assertion}\n    }}\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n {SIGNATURE}\n-{OLD_TAIL}\n+{new_tail}\n }}\n"
    );
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut classes: Vec<String> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.probe.family.as_str() == "return_value" && finding.probe.location.line == 2
        })
        .map(|finding| finding.class.as_str().to_string())
        .collect();
    if classes.is_empty() {
        return Err(format!("{name}: no return_value finding on line 2"));
    }
    classes.sort();
    Ok(classes)
}

#[test]
fn a_trailing_comment_reads_like_the_uncommented_line() -> Result<(), String> {
    let exact = "assert_eq!(label(\"abc\"), Some(4));";
    let smoke = "assert!(label(\"abc\").is_some());";
    // (name, uncommented tail, the same tail with a trailing comment)
    let pairs = [
        ("constant_line", "    Some(4)", "    Some(4) // note"),
        ("constant_block", "    Some(4)", "    Some(4) /* note */"),
        (
            "computed_line",
            "    Some(txt.len() + 1)",
            "    Some(txt.len() + 1) // note",
        ),
        (
            "mutation_marker",
            "    Some(4)",
            "    Some(4) /* ~ changed by cargo-mutants ~ */",
        ),
    ];
    for (name, plain, commented) in pairs {
        for (kind, assertion) in [("exact", exact), ("smoke", smoke)] {
            let plain_class =
                return_value_classes(&format!("{name}_{kind}_plain"), plain, assertion)?;
            let commented_class =
                return_value_classes(&format!("{name}_{kind}_commented"), commented, assertion)?;
            assert_eq!(
                commented_class, plain_class,
                "{name} ({kind}): the comment changed the reading"
            );
        }
        // The premise: the exact pin on the uncommented line is credited, so
        // the equality above is not two refusals agreeing.
        assert!(
            return_value_classes(&format!("{name}_premise"), plain, exact)?
                .iter()
                .any(|class| class == "exposed"),
            "{name}: premise"
        );
    }
    Ok(())
}

#[test]
fn a_comment_does_not_lend_credit_to_a_smoke_check() -> Result<(), String> {
    let classes = return_value_classes(
        "smoke_commented",
        "    Some(4) // note",
        "assert!(label(\"abc\").is_some());",
    )?;
    assert!(
        classes.iter().all(|class| class != "exposed"),
        "{classes:?}"
    );
    Ok(())
}
