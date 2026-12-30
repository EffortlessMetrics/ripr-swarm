//! #20528: an owner whose changed tail sits below early-return guards is
//! read at the pinned input like the owner without them.
//!
//! With `if n > 100 { return None; }` above `Some(n * 2)` changed to
//! `Some(n * 3)`, a pin at `bump(0)` passes on both versions: the guard is
//! the same text in both, and both tails give `Some(0)`. `cargo test` on a
//! scratch crate confirmed that (1 passed on each version), yet the pin read
//! `exposed`. A pin at `bump(2)` separates the versions and keeps its credit,
//! and a guard whose condition changes what the tail reads is not read past.
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

/// One owner: its signature, the lines between it and the tail, and the old
/// and new tail.
struct Owner {
    signature: &'static str,
    guards: &'static [&'static str],
    old_tail: &'static str,
    new_tail: &'static str,
}

const OPTION_GUARD: Owner = Owner {
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    guards: &["    if n > 100 { return None; }"],
    old_tail: "    Some(n * 2)",
    new_tail: "    Some(n * 3)",
};

const RESULT_GUARD: Owner = Owner {
    signature: "pub fn bump(n: i32) -> Result<i32, String> {",
    guards: &["    if n > 100 { return Err(String::from(\"big\")); }"],
    old_tail: "    Ok(n * 2)",
    new_tail: "    Ok(n * 3)",
};

const TWO_GUARDS: Owner = Owner {
    signature: "pub fn bump(n: i32) -> Option<i32> {",
    guards: &[
        "    if n > 100 { return None; }",
        "    if n < -100 {",
        "        return None",
        "    }",
    ],
    old_tail: "    Some(n * 2)",
    new_tail: "    Some(n * 3)",
};

/// The condition adds five to `n` before the tail reads it, so the versions
/// return `Some(10)` and `Some(15)` at zero.
const WRITING_GUARD: Owner = Owner {
    signature: "pub fn bump(mut n: i32) -> Option<i32> {",
    guards: &["    if { n += 5; n > 100 } { return None; }"],
    old_tail: "    Some(n * 2)",
    new_tail: "    Some(n * 3)",
};

/// The class of the return-value finding on the changed tail line.
fn return_value_class(name: &str, owner: &Owner, body: &str) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("guarded_tail_same_value_pin")
        .join(name);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"guarded_tail_subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )
    .map_err(|e| e.to_string())?;
    let Owner {
        signature,
        guards,
        old_tail,
        new_tail,
    } = owner;
    let guard_text: String = guards.iter().map(|line| format!("{line}\n")).collect();
    let source = format!(
        "{signature}\n{guard_text}{new_tail}\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn bump_is_pinned() {{\n{body}\n    }}\n}}\n"
    );
    std::fs::write(root.join("src/lib.rs"), source).map_err(|e| e.to_string())?;
    let context: String = guards.iter().map(|line| format!(" {line}\n")).collect();
    let before = guards.len() + 3;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{before} +1,{before} @@\n {signature}\n{context}-{old_tail}\n+{new_tail}\n }}\n"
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
    let changed_line = guards.len() + 2;
    let mut found = report.findings.iter().filter(|finding| {
        finding.probe.family.as_str() == "return_value"
            && finding.probe.location.line == changed_line
            && finding.probe.expression.trim() == new_tail.trim()
    });
    match (found.next(), found.next()) {
        (Some(finding), None) => Ok(finding.class.as_str().to_string()),
        (None, _) => Err(format!("{name}: no return_value finding on the new tail")),
        _ => Err(format!("{name}: more than one return_value finding")),
    }
}

#[test]
fn a_pin_where_both_versions_agree_below_a_guard_is_not_exposed() -> Result<(), String> {
    let cases = [
        (
            "option_wrapped_zero",
            &OPTION_GUARD,
            "        assert_eq!(bump(0), Some(0));",
        ),
        (
            "option_unwrapped_zero",
            &OPTION_GUARD,
            "        assert_eq!(bump(0).unwrap(), 0);",
        ),
        (
            "result_wrapped_zero",
            &RESULT_GUARD,
            "        assert_eq!(bump(0), Ok(0));",
        ),
        (
            "result_unwrapped_zero",
            &RESULT_GUARD,
            "        assert_eq!(bump(0).unwrap(), 0);",
        ),
        (
            "two_guards_wrapped_zero",
            &TWO_GUARDS,
            "        assert_eq!(bump(0), Some(0));",
        ),
    ];
    for (name, owner, body) in cases {
        let class = return_value_class(name, owner, body)?;
        if class != "weakly_exposed" {
            return Err(format!(
                "{name}: both versions return one value at zero, expected weakly_exposed, got {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_pin_where_the_versions_differ_below_a_guard_keeps_its_credit() -> Result<(), String> {
    let cases = [
        (
            "option_wrapped_two",
            &OPTION_GUARD,
            "        assert_eq!(bump(2), Some(6));",
        ),
        (
            "option_unwrapped_two",
            &OPTION_GUARD,
            "        assert_eq!(bump(2).unwrap(), 6);",
        ),
        (
            "result_wrapped_two",
            &RESULT_GUARD,
            "        assert_eq!(bump(2), Ok(6));",
        ),
        (
            "two_guards_wrapped_two",
            &TWO_GUARDS,
            "        assert_eq!(bump(2), Some(6));",
        ),
    ];
    for (name, owner, body) in cases {
        let class = return_value_class(name, owner, body)?;
        if class != "exposed" {
            return Err(format!(
                "{name}: the versions return different values at two, expected exposed, got {class}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_guard_the_reading_cannot_trust_keeps_the_earlier_reading() -> Result<(), String> {
    let class = return_value_class(
        "writing_guard_zero",
        &WRITING_GUARD,
        "        assert_eq!(bump(0), Some(15));",
    )?;
    if class != "exposed" {
        return Err(format!(
            "writing_guard_zero: the guard changes `n`, so the versions differ at zero; expected exposed, got {class}"
        ));
    }
    Ok(())
}
