#![cfg(feature = "lang-rust")]
//! A method that compares with a named constant is judged like one that
//! compares with a number, and only a call of that method counts (#22672).
//! Each row says what `cargo test` does with the edit: `caught` when the test
//! fails on the changed code. Only a caught row may read `exposed`.

use ripr::app::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// `Limits::over` compares with its constant, 10. `Other` and `Unlike` have a
/// method of the same name.
const LIBRARY: &str = "pub struct Limits { pub n: u32 }
impl Limits {
    pub const LIMIT: u32 = 10;
    pub fn new(n: u32) -> Self {
        Limits { n }
    }
    pub fn over(&self, x: u32) -> bool {
        x > Self::LIMIT
    }
}
pub struct Other { pub m: u32 }
impl Other {
    pub const LIMIT_TOO: u32 = 10;
    pub fn over(&self, x: u32) -> bool {
        x == 11
    }
}
pub struct Free;
impl Free {
    pub fn over(&self, x: u32) -> bool {
        x.max(3) == 11
    }
}
";

/// The classes of every finding for `lib`, whose first ` > ` becomes ` >= `,
/// under one test with `body`.
fn classes(lib: &str, body: &str) -> Result<Vec<String>, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-method-constant-boundary-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let fixture = Fixture(root);
    let (at, old_line) = lib
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(" > "))
        .ok_or("the library must hold one `>` line")?;
    let new_line = old_line.replace(" > ", " >= ");
    let line = at + 1;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},1 +{line},1 @@\n-{old_line}\n+{new_line}\n"
    );
    let changed = lib.replacen(old_line, &new_line, 1);
    let other = ["Other", "Free"]
        .iter()
        .filter(|name| body.contains(**name))
        .map(|name| format!(", {name}"))
        .collect::<String>();
    let test = format!(
        "use k::{{Limits{other}}};\n#[test]\nfn pins() {{\n    let limits = Limits::new(1);\n    {body}\n}}\n"
    );
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"k\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
        ),
        ("src/lib.rs", changed.as_str()),
        ("tests/t.rs", test.as_str()),
        ("diff.patch", diff.as_str()),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let raw = render_check(&output, &OutputFormat::Json)?;
    let report: serde_json::Value =
        serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    if findings.len() != 2 {
        return Err(format!("expected two findings: {raw}"));
    }
    findings
        .iter()
        .map(|finding| {
            finding["classification"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "missing classification".to_string())
        })
        .collect()
}

fn assert_rows(lib: &str, rows: &[(&str, bool)]) -> Result<(), String> {
    for (body, caught) in rows {
        let found = classes(lib, body)?;
        if *caught {
            assert_eq!(found, ["exposed", "exposed"], "{body}");
        } else {
            assert!(!found.contains(&"exposed".to_string()), "{body}: {found:?}");
        }
    }
    Ok(())
}

#[test]
fn a_test_at_a_methods_constant_is_credited() -> Result<(), String> {
    assert_rows(
        LIBRARY,
        &[
            ("assert_eq!(limits.over(10), false);", true),
            ("assert_eq!(limits.over(10u32), false);", true),
            ("assert_eq!(Limits::new(1).over(10), false);", true),
            ("assert!(!limits.over(10));", true),
            (
                "let got = limits.over(10);\n    assert_eq!(got, false);",
                true,
            ),
            ("assert_eq!(limits.over(Limits::LIMIT), false);", true),
            ("assert_eq!(limits.over(9), false);", false),
            ("assert_eq!(limits.over(11), true);", false),
            (
                "let _ = limits.over(10);\n    assert_eq!(limits.over(9), false);",
                false,
            ),
            ("assert_eq!(limits.over(10) && false, false);", false),
            ("assert_eq!(limits.over(10) as u32 * 0, 0);", false),
        ],
    )
}

#[test]
fn the_constant_by_name_is_credited_only_as_the_methods_own_argument() -> Result<(), String> {
    assert_rows(
        LIBRARY,
        &[
            ("assert_eq!(limits.over(Limits::LIMIT - 1), false);", false),
            ("assert_eq!(limits.over(Limits::LIMIT + 1), true);", false),
            (
                "assert_eq!(limits.over(Limits::LIMIT.max(20)), true);",
                false,
            ),
            (
                "assert_eq!(limits.over(Limits::LIMIT) as u32 * 0, 0);",
                false,
            ),
            (
                "assert_eq!(limits.over(Limits::LIMIT) || true, true);",
                false,
            ),
            (
                "let _ = limits.over(Limits::LIMIT);\n    assert_eq!(limits.over(9), false);",
                false,
            ),
            (
                "assert_eq!(limits.over(9), false, \"{}\", limits.over(Limits::LIMIT));",
                false,
            ),
            (
                "const LIMIT: u32 = 3;\n    assert_eq!(limits.over(LIMIT), false);",
                false,
            ),
        ],
    )
}

#[test]
fn a_constant_with_an_offset_or_underscores_is_read_as_its_number() -> Result<(), String> {
    assert_rows(
        &LIBRARY.replace("Self::LIMIT", "Self::LIMIT - 2"),
        &[
            ("assert_eq!(limits.over(8), false);", true),
            ("assert_eq!(limits.over(2), false);", false),
            ("assert_eq!(limits.over(10), true);", false),
        ],
    )?;
    assert_rows(
        &LIBRARY.replace("LIMIT: u32 = 10", "LIMIT: u32 = 1_000"),
        &[
            ("assert_eq!(limits.over(1000), false);", true),
            ("assert_eq!(limits.over(1_000), false);", true),
            ("assert_eq!(limits.over(100), false);", false),
        ],
    )
}

#[test]
fn another_types_method_of_the_same_name_lends_no_boundary() -> Result<(), String> {
    for lib in [
        LIBRARY.to_string(),
        LIBRARY.replace("x > Self::LIMIT", "x > 10"),
    ] {
        assert_rows(
            &lib,
            &[
                (
                    "let other = Other { m: 1 };\n    assert_eq!(limits.over(9), false);\n    assert_eq!(other.over(10), false);",
                    false,
                ),
                (
                    "assert_eq!(limits.over(9), false);\n    assert_eq!(Other { m: 1 }.over(10), false);",
                    false,
                ),
                (
                    "let other = Other { m: 1 };\n    assert_eq!(limits.over(9), false);\n    assert_eq!(other.over(Limits::LIMIT), false);",
                    false,
                ),
                (
                    "let other = Other { m: 1 };\n    assert_eq!(limits.over(10), false);\n    assert_eq!(other.over(9), false);",
                    true,
                ),
            ],
        )?;
    }
    Ok(())
}

/// Each call in one assertion counts for the type it is made on.
#[test]
fn a_tuple_of_two_types_calls_reads_each_receiver() -> Result<(), String> {
    for lib in [
        LIBRARY.to_string(),
        LIBRARY.replace("x > Self::LIMIT", "x > 10"),
    ] {
        // The comparison is the first finding. The second, the returned
        // value, is left out: it stays weak beside another type's call.
        for (body, caught) in [
            (
                "let other = Other { m: 1 };\n    assert_eq!((other.over(10), limits.over(50)), (false, true));",
                false,
            ),
            (
                "let other = Other { m: 1 };\n    assert_eq!([other.over(10), limits.over(50)], [false, true]);",
                false,
            ),
            (
                "assert_eq!((Other { m: 1 }.over(10), limits.over(50)), (false, true));",
                false,
            ),
            (
                "let other = Other { m: 1 };\n    let pair = (other.over(10), limits.over(50));\n    assert_eq!(pair, (false, true));",
                false,
            ),
            (
                "let other = Other { m: 1 };\n    let first = other.over(10);\n    assert_eq!((first, limits.over(50)), (false, true));",
                false,
            ),
            (
                "let other = Other { m: 1 };\n    assert_eq!(other.over(10) as u32 + limits.over(50) as u32, 1);",
                false,
            ),
            (
                "assert_eq!((Free.over(10), limits.over(50)), (false, true));",
                false,
            ),
            (
                "let free = Free;\n    assert_eq!([free.over(10), limits.over(50)], [false, true]);",
                false,
            ),
            (
                "let free = Free;\n    let first = free.over(10);\n    assert_eq!((first, limits.over(50)), (false, true));",
                false,
            ),
            (
                "let other = &Other { m: 1 };\n    assert_eq!((other.over(10), limits.over(50)), (false, true));",
                false,
            ),
            (
                "let other = Box::new(k::Other { m: 1 });\n    assert_eq!((other.over(10), limits.over(50)), (false, true));",
                false,
            ),
            (
                "let free = &k::Free;\n    assert_eq!(limits.over(50), true);\n    assert_eq!(free.over(10), false);",
                false,
            ),
            (
                "let free = Free;\n    assert_eq!((free.over(10), limits.over(10)), (false, false));",
                true,
            ),
            (
                "assert_eq!((limits.over(10), limits.over(50)), (false, true));",
                true,
            ),
            (
                "let other = Other { m: 1 };\n    assert_eq!((other.over(10), limits.over(10)), (false, false));",
                true,
            ),
            (
                "let other = Other { m: 1 };\n    let pair = (limits.over(10), other.over(50));\n    assert_eq!(pair, (false, false));",
                true,
            ),
            (
                "let other = Other { m: 1 };\n    assert_eq!(limits.over(50), true);\n    let run = |x| limits.over(x);\n    assert_eq!((run(10), other.over(10)), (false, false));",
                true,
            ),
            (
                "let other = Other { m: 1 };\n    assert_eq!(limits.over(50), true);\n    let run = |x| limits.over(x);\n    assert_eq!((run(50), other.over(10)), (true, false));",
                false,
            ),
            (
                "let other = Other { m: 1 };\n    assert_eq!(limits.over(50), true);\n    let run = |x| other.over(x);\n    assert_eq!((run(10), limits.over(50)), (false, true));",
                false,
            ),
            (
                "let got;\n    got = limits.over(10);\n    assert_eq!(got, false);",
                true,
            ),
            (
                "let other = Other { m: 1 };\n    let got;\n    got = other.over(10);\n    assert_eq!((got, limits.over(50)), (false, true));",
                false,
            ),
            (
                "let got;\n    if limits.n == 1 {\n        got = limits.over(50);\n    } else {\n        got = limits.over(10);\n    }\n    assert_eq!(got, true);",
                false,
            ),
        ] {
            let found = classes(&lib, body)?;
            if caught {
                assert_eq!(found[0], "exposed", "{body}");
            } else {
                assert!(!found.contains(&"exposed".to_string()), "{body}: {found:?}");
            }
        }
    }
    Ok(())
}
