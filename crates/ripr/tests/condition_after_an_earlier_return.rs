//! The function returns from inside a loop, a `match` or an `if let` before
//! it reaches the changed condition (#22965; RIPR-SPEC-0197). A test at the
//! boundary of that condition then passes on both versions. The rows were
//! checked with real `cargo test` runs on both versions.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Statements that return `EXIT` for 10.
const TAKEN: &[(&str, &str)] = &[
    (
        "if let",
        "    if let Some(_) = n.checked_sub(5) {\n        return EXIT;\n    }",
    ),
    (
        "for",
        "    for i in 0..20 {\n        if i == n {\n            return EXIT;\n        }\n    }",
    ),
    (
        "while",
        "    let mut i = 0;\n    while i < 20 {\n        if i == n {\n            return EXIT;\n        }\n        i += 1;\n    }",
    ),
    (
        "loop",
        "    let mut i = 0;\n    loop {\n        if i == n {\n            return EXIT;\n        }\n        if i > 20 {\n            break;\n        }\n        i += 1;\n    }",
    ),
    (
        "match",
        "    match n {\n        10 => return EXIT,\n        _ => {}\n    }",
    ),
    (
        "let else",
        "    let Some(_) = n.checked_sub(15) else {\n        return EXIT;\n    };",
    ),
    (
        "let if",
        "    let _kept = if n == 10 {\n        return EXIT;\n    } else {\n        3\n    };",
    ),
    (
        "nested if",
        "    if n > 5 {\n        if n == 10 {\n            return EXIT;\n        }\n    }",
    ),
    (
        "block",
        "    {\n        if n == 10 {\n            return EXIT;\n        }\n    }",
    ),
];

/// The same kinds of statement, none of which returns for 10.
const NOT_TAKEN: &[(&str, &str)] = &[
    (
        "if let",
        "    if let Some(_) = n.checked_sub(50) {\n        return EXIT;\n    }",
    ),
    (
        "for",
        "    for i in 0..20 {\n        if i == 19 && n > 40 {\n            return EXIT;\n        }\n    }",
    ),
    (
        "loop",
        "    let mut i = 0;\n    loop {\n        if i == 900 {\n            return EXIT;\n        }\n        if i > 20 {\n            break;\n        }\n        i += 1;\n    }",
    ),
    (
        "match",
        "    match n {\n        900 => return EXIT,\n        _ => {}\n    }",
    ),
];

/// The class of `if n >= 10` changed to `if n > 10` after `statement`, with
/// one test at 10. `numbers` picks the returned type.
fn class_after(statement: &str, numbers: bool) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-earlier-return-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let (returned, high, low) = if numbers {
        ("u32", "1", "2")
    } else {
        ("&'static str", "\"high\"", "\"low\"")
    };
    let library = format!(
        "pub fn tier(n: u32) -> {returned} {{
{}
    if n > 10 {{
        {high}
    }} else {{
        {low}
    }}
}}

#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn ten() {{
        assert_eq!(tier(10), {high});
    }}
}}
",
        statement.replace("EXIT", high)
    );
    let line = 1 + library
        .lines()
        .position(|line| line == "    if n > 10 {")
        .ok_or("the changed line is missing")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line} +{line} @@\n-    if n >= 10 {{\n+    if n > 10 {{\n"
    );
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    std::fs::create_dir_all(scratch.0.join("src")).map_err(|error| error.to_string())?;
    for (relative, text) in [
        ("Cargo.toml", manifest),
        ("src/lib.rs", library.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        std::fs::write(scratch.0.join(relative), text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut found = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family == ProbeFamily::Predicate);
    let (Some(finding), None) = (found.next(), found.next()) else {
        return Err("expected one finding for the condition".to_string());
    };
    Ok(finding.class)
}

#[test]
fn a_condition_the_call_never_reaches_is_not_credited() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (name, statement) in TAKEN {
        for numbers in [true, false] {
            let class = class_after(statement, numbers)?;
            if class != ExposureClass::WeaklyExposed {
                wrong.push(format!("{name}, numbers: {numbers}: {class:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "not weakly exposed: {wrong:#?}");
    Ok(())
}

#[test]
fn a_condition_the_call_reaches_keeps_its_credit() -> Result<(), String> {
    let mut lost = Vec::new();
    for (name, statement) in NOT_TAKEN {
        for numbers in [true, false] {
            // Without the changed boundary the test returns the low value, so
            // it fails on the new version.
            let class = class_after(statement, numbers)?;
            if class != ExposureClass::Exposed {
                lost.push(format!("{name}, numbers: {numbers}: {class:?}"));
            }
        }
    }
    assert!(lost.is_empty(), "lost the credit: {lost:#?}");
    Ok(())
}
