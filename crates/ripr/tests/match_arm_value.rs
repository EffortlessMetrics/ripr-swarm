//! #21357: the value of a changed one-line `match` arm reads `exposed` when an
//! exact assertion on an input of that arm holds now and fails with the line
//! put back. A test that passes with both versions keeps the value weak.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `pub fn factor(unit: <ty>) -> <ret>` over `arms`.
struct Factor {
    ty: &'static str,
    ret: &'static str,
    /// The arms, one a line. `-` marks a removed line and `+` an added one.
    arms: &'static [&'static str],
}

const ADDED: Factor = Factor {
    ty: "&str",
    ret: "Option<u64>",
    arms: &[
        " \"k\" => Some(1000),",
        "+\"m\" => Some(1000000),",
        " _ => None,",
    ],
};

const CHANGED: Factor = Factor {
    ty: "&str",
    ret: "Option<u64>",
    arms: &["-\"k\" => Some(1),", "+\"k\" => Some(2),", " _ => None,"],
};

/// The classes of the value findings (`return_value` and `error_path`).
fn value_classes(factor: &Factor, body: &str) -> Result<Vec<ExposureClass>, String> {
    let head = format!(
        "/// A unit's factor.\npub fn factor(unit: {}) -> {} {{\n    match unit {{\n",
        factor.ty, factor.ret
    );
    let mut lib = head.clone();
    let mut hunk: String = head.lines().map(|line| format!(" {line}\n")).collect();
    for arm in factor.arms {
        let (sign, text) = arm.split_at(1);
        hunk.push_str(&format!("{sign}        {text}\n"));
        if sign != "-" {
            lib.push_str(&format!("        {text}\n"));
        }
    }
    lib.push_str("    }\n}\n");
    hunk.push_str("     }\n }\n");
    lib.push_str(&tests_module(body));
    classes_of(&lib, &hunk)
}

/// A test module whose one test runs `body`.
fn tests_module(body: &str) -> String {
    format!(
        "\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn factors() {{\n        {body}\n    }}\n}}\n"
    )
}

/// The value findings' classes for the crate `lib` under a one-hunk diff that
/// starts at its first line.
fn classes_of(lib: &str, hunk: &str) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-match-arm-value-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let side = |other: char| hunk.lines().filter(|line| !line.starts_with(other)).count();
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n{hunk}",
        side('+'),
        side('-')
    );
    let write = |path: &str, text: &str| {
        let path = repo.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&repo.0))
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"arm-value\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    write("diff.patch", &patch)?;
    let output = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    Ok(output
        .findings
        .iter()
        .filter(|finding| {
            matches!(
                finding.probe.family,
                ProbeFamily::ReturnValue | ProbeFamily::ErrorPath
            )
        })
        .map(|finding| finding.class.clone())
        .collect())
}

fn assert_noticed(name: &str, factor: &Factor, body: &str) -> Result<(), String> {
    let classes = value_classes(factor, body)?;
    assert!(
        !classes.is_empty() && classes.iter().all(|class| *class == ExposureClass::Exposed),
        "{name}: {classes:?}"
    );
    Ok(())
}

fn assert_not_noticed(name: &str, factor: &Factor, body: &str) -> Result<(), String> {
    let classes = value_classes(factor, body)?;
    assert!(
        !classes.is_empty() && classes.iter().all(|class| *class != ExposureClass::Exposed),
        "{name}: {classes:?}"
    );
    Ok(())
}

#[test]
fn an_exact_test_of_the_arms_input_notices_its_value() -> Result<(), String> {
    assert_noticed(
        "added arm",
        &ADDED,
        "assert_eq!(factor(\"m\"), Some(1_000_000));",
    )?;
    assert_noticed(
        "expected value first, beside a test of another arm",
        &ADDED,
        "assert_eq!(Some(1000), factor(\"k\"));\n        assert_eq!(Some(1000000), factor(\"m\"));",
    )?;
    assert_noticed(
        "changed arm",
        &CHANGED,
        "assert_eq!(factor(\"k\"), Some(2));",
    )?;
    assert_noticed(
        "computed value under alternatives",
        &Factor {
            ty: "&str",
            ret: "Option<u64>",
            arms: &["+\"m\" | \"mb\" => Some(1024 * 1024),", " _ => None,"],
        },
        "assert_eq!(factor(\"mb\"), Some(1048576));",
    )?;
    assert_noticed(
        "error above a computed value",
        &Factor {
            ty: "u32",
            ret: "Result<u32, u8>",
            arms: &[" 1 => Ok(7),", "+0 => Err(3),", " _ => Ok(unit * 2),"],
        },
        "assert_eq!(factor(0), Err(3));",
    )?;
    assert_noticed(
        "owned text",
        &Factor {
            ty: "char",
            ret: "Option<String>",
            arms: &["+'m' => Some(\"mega\".to_string()),", " _ => None,"],
        },
        "assert_eq!(factor('m'), Some(\"mega\".to_string()));",
    )?;
    assert_noticed(
        "a comment after the arm",
        &Factor {
            ty: "&str",
            ret: "Option<u64>",
            arms: &["+\"g\" => Some(1 << 30), // giga => 2^30", " _ => None,"],
        },
        "assert_eq!(factor(\"g\"), Some(1073741824));",
    )?;
    let mut lines: Vec<String> = (0..12)
        .map(|n| format!("assert_eq!(factor(\"{n}\"), None);"))
        .collect();
    lines.push("assert_eq!(factor(\"m\"), Some(1000000));".to_string());
    assert_noticed("after many assertions", &ADDED, &lines.join("\n        "))
}

/// Each of these tests passes, or fails, with both versions of the line.
#[test]
fn a_test_with_one_result_for_both_versions_does_not_notice_the_value() -> Result<(), String> {
    for (name, body) in [
        ("another arm", "assert_eq!(factor(\"k\"), Some(1000));"),
        ("no arm", "assert_eq!(factor(\"z\"), None);"),
        (
            "never runs",
            "if false { assert_eq!(factor(\"m\"), Some(1000000)); }",
        ),
        (
            "another function of the name",
            "let factor = |_: &str| Some(1000000u64);\n        assert_eq!(factor(\"m\"), Some(1000000));",
        ),
        (
            "fails either way",
            "assert_eq!(factor(\"k\"), Some(5));\n        assert_eq!(factor(\"m\"), Some(1000000));",
        ),
        (
            "fails a plain check either way",
            "assert!(factor(\"z\").is_some());\n        assert_eq!(factor(\"m\"), Some(1000000));",
        ),
        (
            "fails a negated check with a message either way",
            "assert!(!factor(\"k\").is_some(), \"k\");\n        assert_eq!(factor(\"m\"), Some(1000000));",
        ),
        (
            "fails an inequality either way",
            "assert_ne!(factor(\"k\"), Some(1000));\n        assert_eq!(factor(\"m\"), Some(1000000));",
        ),
    ] {
        assert_not_noticed(name, &ADDED, body)?;
    }
    Ok(())
}

/// The old function returned the pinned value, or one ripr cannot read.
#[test]
fn a_value_the_old_code_may_have_returned_is_not_noticed() -> Result<(), String> {
    let body = "assert_eq!(factor(\"mm\"), Some(2));";
    for (name, arms) in [
        (
            "the wildcard's value",
            &["+\"mm\" => Some(2),", " _ => Some(2),"][..],
        ),
        (
            "a computed fallback",
            &["+\"mm\" => Some(2),", " _ => Some(unit.len() as u64),"],
        ),
        (
            "an earlier arm takes the input",
            &[" \"mm\" => Some(2),", "+\"mm\" => Some(2),", " _ => None,"],
        ),
        (
            "an earlier guard may take the input",
            &[
                " _ if unit.len() == 2 => Some(2),",
                "+\"mm\" => Some(2),",
                " _ => None,",
            ],
        ),
        (
            "the same value respelled",
            &[
                "-\"mm\" => Some(1 + 1),",
                "+\"mm\" => Some(2),",
                " _ => None,",
            ],
        ),
        (
            "a fallback that may leave early",
            &[
                "+\"mm\" => Some(2),",
                " _ => Some(return Some(unit.len() as u64)),",
            ],
        ),
    ] {
        let factor = Factor {
            ty: "&str",
            ret: "Option<u64>",
            arms,
        };
        assert_not_noticed(name, &factor, body)?;
    }
    Ok(())
}

/// The diff moves lines but the function returned the pinned value all along.
/// Putting only one of the lines back drops the other arm.
#[test]
fn a_value_the_whole_old_function_returned_is_not_noticed() -> Result<(), String> {
    let body = "assert_eq!(factor(\"m\"), Some(2));\n        assert_eq!(factor(\"k\"), Some(1));";
    let swapped = |arms| Factor {
        ty: "&str",
        ret: "Option<u64>",
        arms,
    };
    assert_not_noticed(
        "two arms swapped",
        &swapped(&[
            "-\"k\" => Some(1),",
            "-\"m\" => Some(2),",
            "+\"m\" => Some(2), // most used",
            "+\"k\" => Some(1), // legacy",
            " _ => None,",
        ]),
        body,
    )?;
    assert_not_noticed(
        "the value moves out of the wildcard",
        &swapped(&[
            "-\"k\" => Some(1),",
            "-_ => Some(2),",
            "+\"m\" => Some(2),",
            "+_ => None,",
        ]),
        "assert_eq!(factor(\"m\"), Some(2));",
    )?;
    assert_noticed(
        "two arms change their value",
        &swapped(&[
            "-\"k\" => Some(10),",
            "-\"m\" => Some(20),",
            "+\"k\" => Some(1),",
            "+\"m\" => Some(2),",
            " _ => None,",
        ]),
        body,
    )
}

/// The diff writes the function's signature, so the lines it removes there may
/// be another function's, and the function may have stood elsewhere. So may a
/// removed function of the same name.
#[test]
fn a_function_the_diff_adds_or_moves_is_not_read() -> Result<(), String> {
    let test = tests_module("assert_eq!(factor(\"m\"), Some(2));");
    for (name, hunk) in [
        (
            "two functions swapped",
            "-pub fn factor(unit: &str) -> Option<u64> {
+pub fn cost(unit: &str) -> Option<u64> {
     match unit {
-        \"m\" => Some(1 + 1),
+        \"m\" => Some(9),
         _ => None,
     }
 }
-pub fn cost(unit: &str) -> Option<u64> {
+pub fn factor(unit: &str) -> Option<u64> {
     match unit {
-        \"m\" => Some(9),
+        \"m\" => Some(2),
         _ => None,
     }
 }
",
        ),
        (
            "a function of the name removed below",
            " pub fn factor(unit: &str) -> Option<u64> {
     match unit {
+        \"m\" => Some(2),
         _ => None,
     }
 }
-*/
-pub fn factor(unit: &str) -> Option<u64> { (unit == \"m\").then_some(2) }
",
        ),
        (
            "moved here from another file",
            "-pub use table::*;
+pub fn factor(unit: &str) -> Option<u64> {
+    match unit {
+        \"m\" => Some(2),
+        _ => None,
+    }
+}
",
        ),
    ] {
        let mut lib: String = hunk
            .lines()
            .filter(|line| !line.starts_with('-'))
            .map(|line| format!("{}\n", &line[1..]))
            .collect();
        lib.push_str(&test);
        let classes = classes_of(&lib, hunk)?;
        assert!(
            !classes.is_empty() && classes.iter().all(|class| *class != ExposureClass::Exposed),
            "{name}: {classes:?}"
        );
    }
    Ok(())
}

/// The removed line may have made the test call another function, or have
/// given the value another type.
#[test]
fn a_removed_line_that_may_bind_the_call_leaves_the_value_weak() -> Result<(), String> {
    let arms = "     match unit {\n+        \"m\" => Some(2),\n         _ => None,\n     }\n }\n";
    let function = format!(" pub fn factor(unit: &str) -> Option<u64> {{\n{arms}");
    let check = |hunk: &str| {
        let mut lib: String = hunk
            .lines()
            .filter(|line| !line.starts_with('-'))
            .map(|line| format!("{}\n", &line[1..]))
            .collect();
        lib.push_str(&tests_module("assert_eq!(factor(\"m\"), Some(2));"));
        classes_of(&lib, hunk)
    };
    for removed in [
        "use legacy::other as factor;",
        "use legacy::factor;",
        "use legacy::OTHER as None;",
        "use legacy::None;",
        "use legacy::assert_eq;",
        "    factor,",
        "use legacy::*;",
        "define!(factor);",
        "const factor: fn(&str) -> Option<u64> = other;",
        "#[cfg(unix)]",
        "#[cfg_attr(unix, path = \"unix.rs\")]",
        "cfg_if! {",
        "mod old {",
    ] {
        let classes = check(&format!("{function}-{removed}\n"))?;
        assert!(
            !classes.is_empty() && classes.iter().all(|class| *class != ExposureClass::Exposed),
            "{removed}: {classes:?}"
        );
    }
    for removed in ["let cfg = factor(\"k\");", "// use legacy::factor;"] {
        let classes = check(&format!("{function}-{removed}\n"))?;
        assert!(
            !classes.is_empty() && classes.iter().all(|class| *class == ExposureClass::Exposed),
            "{removed}: {classes:?}"
        );
    }
    let classes = check(&format!(
        " pub fn factor(\n     unit: &str,\n-) -> Option<u8> {{\n+) -> Option<u64> {{\n{arms}"
    ))?;
    assert!(
        !classes.is_empty() && classes.iter().all(|class| *class != ExposureClass::Exposed),
        "return type: {classes:?}"
    );
    Ok(())
}

/// Lines removed beside the function are not the function's.
#[test]
fn a_removal_outside_the_function_does_not_hide_the_value() -> Result<(), String> {
    let hunk = "-let_cfg_be!();
-/// Another unit's factor.
 pub fn factor(unit: &str) -> Option<u64> {
     match unit {
+        \"m\" => Some(2),
         _ => None,
     }
 }
-const UNUSED: u8 = 1;
";
    let mut lib: String = hunk
        .lines()
        .filter(|line| !line.starts_with('-'))
        .map(|line| format!("{}\n", &line[1..]))
        .collect();
    lib.push_str(&tests_module("assert_eq!(factor(\"m\"), Some(2));"));
    let classes = classes_of(&lib, hunk)?;
    assert!(
        !classes.is_empty() && classes.iter().all(|class| *class == ExposureClass::Exposed),
        "{classes:?}"
    );
    Ok(())
}

/// `into()` may make equal values of two texts, and `<<` drops the bits past
/// the type's width.
#[test]
fn a_value_that_depends_on_its_type_is_not_noticed() -> Result<(), String> {
    assert_not_noticed(
        "into",
        &Factor {
            ty: "&str",
            ret: "Option<std::path::PathBuf>",
            arms: &[
                "-\"k\" => Some(\"etc/\".into()),",
                "+\"k\" => Some(\"etc\".into()),",
                " _ => None,",
            ],
        },
        "assert_eq!(factor(\"k\"), Some(\"etc\".into()));",
    )?;
    assert_not_noticed(
        "shift past the width",
        &Factor {
            ty: "&str",
            ret: "Option<u8>",
            arms: &[
                "-\"k\" => Some(128),",
                "+\"k\" => Some(3 << 7),",
                " _ => None,",
            ],
        },
        "assert_eq!(factor(\"k\"), Some(3 << 7));",
    )?;
    assert_not_noticed(
        "shift past the argument's width",
        &Factor {
            ty: "u8",
            ret: "Option<u64>",
            arms: &[" 128 => Some(5),", "-_ => Some(1),", "+_ => Some(5),"],
        },
        "assert_eq!(factor(3 << 7), Some(5));",
    )
}

/// A crate's own `Some` function gives the arm another value than it spells.
/// A method called `format` changes nothing.
#[test]
fn a_rebound_std_name_is_not_read() -> Result<(), String> {
    let test = "assert_eq!(factor(\"m\"), Some(1000000));";
    let nested = |item: &str| {
        format!("{test}\n    }}\n    mod other {{\n        {item}\n    }}\n    fn rest() {{")
    };
    assert_not_noticed("function", &ADDED, &nested("fn r#Some() {}"))?;
    assert_not_noticed("macro", &ADDED, &nested("macro_rules! format { () => {} }"))?;
    assert_not_noticed(
        "import of a name a macro declares",
        &ADDED,
        &nested("use causes::None; mod causes { crate::declare!(None); }"),
    )?;
    assert_noticed(
        "import of the std variant",
        &ADDED,
        &nested("use std::option::Option::{None, Some};"),
    )?;
    assert_not_noticed(
        "import of another name beside std's",
        &ADDED,
        &nested("use {causes::None, std::fmt::Result}; mod causes { crate::declare!(None); }"),
    )?;
    assert_noticed(
        "field whose name starts with `use`",
        &ADDED,
        &nested("fn conf() -> Conf { Conf { user: None } } struct Conf { user: Option<u8> }"),
    )?;
    assert_noticed("method", &ADDED, &nested("fn format() {}"))
}

/// The old key of a renamed arm now takes the fallback. The test fails with
/// the old line, but it does not check the value the finding names.
#[test]
fn a_test_of_a_renamed_arms_old_key_does_not_notice_the_value() -> Result<(), String> {
    assert_not_noticed(
        "old key",
        &Factor {
            ty: "&str",
            ret: "Option<u64>",
            arms: &[
                "-\"mb\" => Some(1000),",
                "+\"mib\" => Some(1048576),",
                " _ => None,",
            ],
        },
        "assert_eq!(factor(\"mb\"), None);",
    )
}
